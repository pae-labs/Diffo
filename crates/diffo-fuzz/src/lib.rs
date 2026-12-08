//! Coverage-guided differential fuzzing for Diffo, built on LibAFL.
//! The executor sends the fuzzer's bytes to the generator and the
//! drawn value to both sides through the campaign's one observe path
//! ([`diffo_core::campaign::Observer`]). By default, an input is new when
//! it gives a new pair of outcome kinds (NEZHA feedback).
//!
//! # The shape of the fuzzer
//!
//! LibAFL 0.15.4 (pinned: 0.16 needs rustc 1.93.1, this workspace builds on
//! 1.92), in process, with only its stable core:
//!
//! - [`executor::FuzzExecutor`] — a custom [`Executor`]: one input is the
//!   raw bytes; running it sends `{"op":"fuzz","unit":...,"data":<hex>}` to
//!   the generator, and a drawn value through driver, Lean adapter,
//!   `check_q`, and the four-case table. Rows are the campaign's own rows
//!   (source `fuzz`, batch `null`; the seeds keep source `seed`, batch
//!   `-1`), written to the same gzip JSONL and tallied into the same
//!   summary schema, so `diffo report` works unchanged. The summary's
//!   `mode` is `"fuzz"`. Count-based runs retain `random_requested`; timed
//!   runs record the requested duration and measured mutation phase instead.
//! - [`feedback::OutcomePairFeedback`] — the pair map: `ok|ok`,
//!   `error:ValueError|rejected:precondition`, and the omission and
//!   incident pseudo-kinds. Optional Lean edge feedback is separate.
//! - `StdState` + `QueueScheduler` + `StdScheduledMutator` with havoc
//!   mutations, one mutation per `fuzz_one` call, driven by [`run_fuzz`]'s
//!   own budget loop — so the execution budget is exact, the RNG is
//!   `StdRand::with_seed(--seed)`, and the statistics go to stderr with
//!   stdout kept clean.
//!
//! # The seeds
//!
//! The seeds are the generator's `seeds` op values, executed as values at
//! startup: the fuzzer runs them through the same observe path and records
//! the same rows a random campaign's seeds get. Their corpus entries are
//! the seeds' canonical tagged-JSON encodings, as mutation material only —
//! mutated entries go through the generator's `fuzz` op and Hypothesis
//! decides what, if anything, those bytes draw. A mutated buffer that draws
//! nothing (the common Hypothesis overrun) is a generator refusal: no row,
//! no execution, no pair, and the generator stays up — that refusal is the
//! reason [`diffo_core::process::Worker::request_refusing`] exists.
//!
//! The budget is rows, not generator round trips: `--count` means the same
//! thing in both modes (draws or executions beyond the seeds), so a random
//! run and a fuzz run with the same `--count` reach the same `inputs`.
//! The loop stops early if [`REFUSAL_CAP_RATIO`] times the budget of
//! requests draws nothing at all — a generator that refuses everything is
//! misconfigured, not under-tested.
//! Timed runs use a consecutive-refusal cap instead, and finish an in-flight
//! observation (including its evidence row) before checking the clock again.
//!
//! # Coverage instrumentation
//!
//! On Linux, `LeanCoverageSession` starts an instrumented Lean adapter
//! and holds its coverage map across worker restarts. With
//! `run_fuzz_with_lean_coverage`, a new Lean edge also admits an input to
//! the corpus. The seeds' actual executions initialize that same history.
//! Edges are for corpus selection only; semantic replies and findings stay
//! unchanged.

pub mod executor;
pub mod feedback;

#[cfg(target_os = "linux")]
mod coverage;
#[cfg(target_os = "linux")]
pub use coverage::LeanCoverageSession;

use std::io::{self, Write};
use std::num::NonZeroU64;
use std::time::Instant;

use libafl::HasNamedMetadata as _;
use libafl::corpus::Corpus as _;
use libafl::executors::ExitKind;
use libafl::feedbacks::{Feedback, MapFeedbackMetadata};
use libafl::fuzzer::Fuzzer as _;
use libafl::mutators::scheduled::HavocScheduledMutator;
use libafl::observers::ObserversTuple;
use libafl::prelude::{
    BytesInput, InMemoryCorpus, NopEventManager, QueueScheduler, StdFuzzer, StdMutationalStage,
    StdState, Testcase, havoc_mutations,
};
use libafl::state::HasCorpus as _;
use libafl_bolts::rands::StdRand;
use libafl_bolts::tuples::tuple_list;
use serde::Serialize;
use serde::de::DeserializeOwned;

use diffo_core::campaign::{
    BatchReply, CampaignError, JsonlLog, Observer, Row, RunParams, Summary, TimedMutations,
    describe_generator,
};
use diffo_core::config::Policy;
use diffo_core::message::GeneratorRequest;
use diffo_core::process::{Failure, Worker};
use diffo_core::record::{Batch, Omission, Omitted, Source, Timings};
use diffo_core::value::Value;

use crate::executor::{CoverageObservers, FuzzExecutor, LEAN_COVERAGE_NAME, REFUSAL_CAP_RATIO};
use crate::feedback::{NopObjective, OutcomePairFeedback, SharedPair, outcome_pair};

type FuzzState = StdState<InMemoryCorpus<BytesInput>, BytesInput, StdRand, InMemoryCorpus<BytesInput>>;

/// How often the fuzzer reports its progress on stderr, in rows.
const PROGRESS_EVERY: u64 = 500;

// A duration is not a row budget. Bound a streak of overruns without
// charging healthy long runs for every refusal since startup.
const MAX_CONSECUTIVE_REFUSALS: u64 = 1024;
// Public prepared numeric workers have fixed output shapes. If a broken
// worker instead keeps inventing kinds/classes, stop before its retained
// corpus and smallest witnesses can grow with the duration of the run.
const MAX_TIMED_KINDS: usize = 1024;

/// Why a fuzzing run stops early. The campaign's own errors mean the same
/// thing here; a LibAFL error is a bug in this fuzzer's wiring, not
/// evidence about the target.
#[derive(Debug)]
pub enum FuzzError {
    /// A worker could not start.
    Spawn { role: String, source: io::Error },
    /// The evidence log could not be written.
    Io(io::Error),
    /// LibAFL refused something: a fuzzer bug, not target evidence.
    LibAFL(libafl::Error),
}

impl std::fmt::Display for FuzzError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self {
            FuzzError::Spawn { role, source } => {
                write!(f, "could not start the {role}: {source}")
            }
            FuzzError::Io(error) => write!(f, "{error}"),
            FuzzError::LibAFL(error) => write!(f, "the fuzzer failed: {error}"),
        }
    }
}

impl std::error::Error for FuzzError {}

impl From<CampaignError> for FuzzError {
    fn from(error: CampaignError) -> FuzzError {
        match error {
            CampaignError::Spawn { role, source } => FuzzError::Spawn { role, source },
            CampaignError::Io(error) => FuzzError::Io(error),
        }
    }
}

/// The mutation phase stops after a row count or a monotonic time interval.
#[derive(Clone, Copy, Debug)]
pub enum FuzzBudget {
    Count(u64),
    DurationSecs(NonZeroU64),
}

/// The fixed facts and mutation budget for one fuzzing run.
pub struct FuzzParams<'a> {
    /// The unit's short name, as generators and the policy name it.
    pub unit: &'a str,
    /// The full theorem name the sides are asked about.
    pub theorem: &'a str,
    /// The generator's name, as `diffo.toml` names it.
    pub generator: &'a str,
    pub budget: FuzzBudget,
    /// Seeds LibAFL's RNG (`StdRand::with_seed`), so a run repeats under
    /// the same `--seed` — the mutator's choices, not Hypothesis's draws.
    pub seed: u64,
    /// Total time per input across all its requests.
    pub input_timeout: std::time::Duration,
    pub original_commit: &'a str,
    pub lean_commit: &'a str,
    pub policy: &'a Policy,
}

/// Runs one fuzzing campaign and returns its summary, in the pilot's
/// schema with `mode` `"fuzz"`. Writes one pilot-shaped JSONL row per
/// observed input — the seeds' rows first, then one row per execution that
/// drew a value — through `log` as they are observed.
///
/// A generator that cannot describe the unit yields no seeds and no
/// executions, as a random campaign yields no inputs; the summary still
/// comes back, with the incident recorded.
pub fn run_fuzz<W: Write>(
    params: &FuzzParams,
    original: &mut Worker,
    lean: &mut Worker,
    generator: &mut Worker,
    log: &mut JsonlLog<W>,
) -> Result<Summary, FuzzError> {
    let pair = SharedPair::default();
    let feedback = OutcomePairFeedback::new(pair.clone());
    run_fuzz_inner(params, original, lean, generator, log, pair, (), feedback)
}

/// Runs a fuzz campaign using both outcome-pair novelty and Lean edge novelty.
#[cfg(target_os = "linux")]
pub fn run_fuzz_with_lean_coverage<W: Write>(
    params: &FuzzParams,
    original: &mut Worker,
    session: &mut LeanCoverageSession,
    generator: &mut Worker,
    log: &mut JsonlLog<W>,
) -> Result<Summary, FuzzError> {
    // SAFETY: The observer holds raw storage, not a slice. The seed loop and
    // LibAFL access it only before or after the synchronous worker requests.
    let (lean, map) = unsafe { session.parts() };
    let observers = executor::lean_coverage_observers(map);
    let pair = SharedPair::default();
    let feedback = feedback::lean_coverage_feedback(pair.clone(), &observers.0);
    run_fuzz_inner(params, original, lean, generator, log, pair, observers, feedback)
}

#[allow(clippy::too_many_arguments)]
fn run_fuzz_inner<W, OT, F>(
    params: &FuzzParams,
    original: &mut Worker,
    lean: &mut Worker,
    generator: &mut Worker,
    log: &mut JsonlLog<W>,
    pair: SharedPair,
    mut observers: OT,
    mut feedback: F,
) -> Result<Summary, FuzzError>
where
    W: Write,
    OT: CoverageObservers + ObserversTuple<BytesInput, FuzzState> + Serialize + DeserializeOwned,
    F: Feedback<NopEventManager, BytesInput, OT, FuzzState>,
{
    // The summary starts as the pilot's, then says what it is.
    let requested_count = match params.budget {
        FuzzBudget::Count(count) => count,
        FuzzBudget::DurationSecs(_) => 0, // No rows requested by count.
    };
    let mut summary = Summary::new(
        params.unit,
        params.theorem,
        params.generator,
        requested_count,
        params.seed,
        params.input_timeout.as_secs_f64(),
        params.original_commit,
        params.lean_commit,
    );
    summary.mode = "fuzz";
    if let FuzzBudget::DurationSecs(duration_secs) = params.budget {
        summary.timed_mutations = Some(TimedMutations {
            duration_secs,
            mutation_elapsed_ns: 0,
            mutation_requests: 0,
            mutation_refusals: 0,
            mutation_rows: 0,
            stop_reason: "startup_failed",
        });
    }
    let run_params = RunParams {
        unit: params.unit,
        theorem: params.theorem,
        generator: params.generator,
        count: requested_count,
        seed: params.seed,
        input_timeout: params.input_timeout,
        original_commit: params.original_commit,
        lean_commit: params.lean_commit,
        policy: params.policy,
    };
    let start = Instant::now();
    // The describe facts (restrictions, policy, metadata) travel in the
    // summary as they do in a random campaign.
    describe_generator(&run_params, generator, &mut summary)?;
    if summary.restrictions.is_none() {
        // No description, no seeds, no executions: the campaign's rule.
        summary.elapsed_ns = start.elapsed().as_nanos() as u64;
        return Ok(summary);
    }

    // Initialize LibAFL's feedback history before any actual seed execution.
    let mut objective = NopObjective;
    let mut manager = NopEventManager::new();
    let mut state = StdState::new(
        StdRand::with_seed(params.seed),
        InMemoryCorpus::new(),
        InMemoryCorpus::new(),
        &mut feedback,
        &mut objective,
    )
    .map_err(FuzzError::LibAFL)?;
    let mut observer = Observer::new(
        params.theorem,
        params.unit,
        params.policy,
        params.input_timeout,
        original,
        lean,
    );

    // The boundary seeds, decoded like the campaign decodes a batch: one
    // sample per raw text, its record field order kept, a sample outside
    // the value format becoming invalid_input at its sequence position.
    let (seeds, seeds_ns) = fetch_seeds(params, generator, &mut summary)?;
    // The pilot's batch record for the seeds batch, the campaign's shape
    // and id, on success and (in fetch_seeds) on failure alike.
    summary.batches.push(serde_json::json!({
        "id": -1,
        "source": "seed",
        "returned": seeds.len(),
        "generator_ns": seeds_ns.as_nanos() as u64,
    }));
    let mut next_id: u64 = 0;
    for raw_seed in &seeds {
        next_id += 1;
        let (row, input) = match serde_json::from_str::<Value>(raw_seed.get()) {
            Ok(value) => {
                // The corpus entry is the seed's canonical tagged JSON —
                // mutation material, not a claim about what Hypothesis
                // draws from it.
                let input = BytesInput::new(serde_json::to_vec(&value).expect("a value serializes"));
                observers
                    .pre_exec_all(&mut state, &input)
                    .map_err(FuzzError::LibAFL)?;
                let observation = observer.observe(next_id, Source::Seed, Batch::Seed, &value);
                observers
                    .discard_incomplete(&observation)
                    .map_err(FuzzError::LibAFL)?;
                let row = observation?;
                observers
                    .post_exec_all(&mut state, &input, &ExitKind::Ok)
                    .map_err(FuzzError::LibAFL)?;
                (row, Some(input))
            }
            Err(_) => (
                Row::Omitted(Omitted {
                    id: next_id,
                    source: Source::Seed,
                    batch: Batch::Seed,
                    value: None,
                    original: None,
                    omitted: Omission::from(Omission::INVALID_INPUT),
                    timing_ns: Timings::new(),
                }),
                None,
            ),
        };
        let key = outcome_pair(&row);
        if let Some(input) = input {
            pair.borrow_mut().stage(key);
            add_seed(&mut state, &mut manager, &mut feedback, &observers, input)?;
        } else {
            // Preserve the semantic omission pair without using invalid bytes
            // as mutation material or reusing the previous sample's map.
            pair.borrow_mut().mark(&key);
        }
        log.write_row(&row).map_err(FuzzError::Io)?;
        summary.tally(&row);
    }

    let seed_entries = state.corpus().count();
    let coverage_baseline =
        OT::LEAN_EDGES.then(|| (covered_edges(&state), pair.borrow().distinct_pairs()));
    let progress = |rows: std::fmt::Arguments<'_>, requests: u64, state: &FuzzState| {
        let pair = pair.borrow();
        if let Some((seed_edges, seed_pairs)) = coverage_baseline {
            let mutation_edges = covered_edges(state) - seed_edges;
            // Every new pair beyond the seeds admits exactly one testcase.
            // With no removals or objectives, the rest were admitted by edges alone.
            let coverage_only =
                state.corpus().count() - seed_entries - (pair.distinct_pairs() - seed_pairs);
            eprintln!(
                "diffo-fuzz: {rows} rows, {pair}, {requests} requests, \
                 seed_edges={seed_edges} mutation_edges={mutation_edges} coverage_only={coverage_only}"
            );
        } else {
            eprintln!("diffo-fuzz: {rows} rows, {pair}, {requests} requests");
        }
    };
    if seed_entries == 0 {
        if OT::LEAN_EDGES {
            progress(format_args!("0"), 0, &state);
        }
        // Nothing survived as mutation material: the seeds' rows stand,
        // and there is nothing to schedule. A fuzzer that cannot start
        // cannot promise a budget: with a positive budget and no usable
        // seed, the run's evidence is not clean — the generator incident
        // records the seeds facts and the exit turns unclean, the way a
        // capped run's does. (A seeds request that failed already carries
        // its own incident, and a zero budget promises nothing.)
        if !matches!(params.budget, FuzzBudget::Count(0)) && summary.generator_incidents.is_empty() {
            summary.generator_incidents.push(serde_json::json!({
                "op": "fuzz",
                "reason": "empty_seed_corpus",
                "seeds": seeds.len(),
            }));
        }
        summary.elapsed_ns = start.elapsed().as_nanos() as u64;
        return Ok(summary);
    }
    let mut fuzzer = StdFuzzer::new(QueueScheduler::new(), feedback, objective);
    let mutator = HavocScheduledMutator::new(havoc_mutations());
    let one = std::num::NonZeroUsize::new(1).expect("one is not zero");
    let mut stages = tuple_list!(StdMutationalStage::with_max_iterations(mutator, one));

    let mut executor = FuzzExecutor::new(
        observer,
        generator,
        params.unit,
        params.input_timeout,
        log,
        &mut summary,
        pair.clone(),
        // One past the seeds' last id: rows keep numbering without a gap
        // or a reuse.
        next_id + 1,
        observers,
    );
    let refusal_cap = requested_count.saturating_mul(REFUSAL_CAP_RATIO);
    let mut refusals_at_last_row = 0;
    let mutation_start = Instant::now();
    let stop_reason = loop {
        let rows_before = executor.rows_observed();
        let refusals = executor.refusals();
        match params.budget {
            FuzzBudget::Count(count) => {
                if rows_before >= count {
                    break "count_reached";
                }
                if refusals >= refusal_cap {
                    break "refusal_cap";
                }
            }
            FuzzBudget::DurationSecs(seconds) => {
                if !executor.summary().incidents.is_empty() {
                    break "worker_incident";
                }
                if pair.borrow().distinct_pairs() >= MAX_TIMED_KINDS
                    || executor.summary().distinct_classes() >= MAX_TIMED_KINDS
                {
                    break "retention_limit";
                }
                if refusals - refusals_at_last_row >= MAX_CONSECUTIVE_REFUSALS {
                    break "refusal_cap";
                }
                if mutation_start.elapsed().as_secs() >= seconds.get() {
                    break if rows_before == 0 { "no_mutation_rows" } else { "duration_elapsed" };
                }
            }
        }
        fuzzer
            .fuzz_one(&mut stages, &mut executor, &mut state, &mut manager)
            .map_err(FuzzError::LibAFL)?;
        let rows = executor.rows_observed();
        if let Some(fatal) = executor.take_fatal() {
            return Err(fatal.into());
        }
        if rows != rows_before {
            refusals_at_last_row = executor.refusals();
            if rows.is_multiple_of(PROGRESS_EVERY) {
                progress(format_args!("{rows}"), executor.requests(), &state);
            }
        }
    };
    let mutation_elapsed_ns = mutation_start.elapsed().as_nanos() as u64;
    let requests = executor.requests();
    let refusals = executor.refusals();
    let rows = executor.rows_observed();
    progress(format_args!("{rows}"), requests, &state);
    drop(executor);
    if let Some(timed) = &mut summary.timed_mutations {
        timed.mutation_elapsed_ns = mutation_elapsed_ns;
        timed.mutation_rows = rows;
        timed.mutation_requests = requests;
        timed.mutation_refusals = refusals;
        timed.stop_reason = stop_reason;
    }
    if matches!(stop_reason, "refusal_cap" | "no_mutation_rows") {
        summary.generator_incidents.push(serde_json::json!({
            "op": "fuzz",
            "reason": stop_reason,
            "requests": requests,
            "refusals": refusals,
            "rows": rows,
        }));
    }
    summary.elapsed_ns = start.elapsed().as_nanos() as u64;
    Ok(summary)
}

fn add_seed<OT, F>(
    state: &mut FuzzState,
    manager: &mut NopEventManager,
    feedback: &mut F,
    observers: &OT,
    input: BytesInput,
) -> Result<(), FuzzError>
where
    F: Feedback<NopEventManager, BytesInput, OT, FuzzState>,
{
    // Like corpus admission, judge the observation before appending metadata.
    // Unlike mutations, keep every valid seed even if it is redundant.
    feedback
        .is_interesting(state, manager, &input, observers, &ExitKind::Ok)
        .map_err(FuzzError::LibAFL)?;
    let mut testcase = Testcase::new(input);
    feedback
        .append_metadata(state, manager, observers, &mut testcase)
        .map_err(FuzzError::LibAFL)?;
    state.corpus_mut().add(testcase).map_err(FuzzError::LibAFL)?;
    Ok(())
}

fn covered_edges(state: &FuzzState) -> usize {
    state
        .named_metadata::<MapFeedbackMetadata<u8>>(LEAN_COVERAGE_NAME)
        .expect("the Lean map feedback initialized its history")
        .num_covered_map_indexes
}

/// The generator's `seeds` reply, decoded like the campaign decodes a
/// batch reply: raw text kept per sample, the shape check the pilot makes.
/// A transport incident or a shape failure is a generator incident, and
/// the run continues with no seeds — the campaign's rule for a batch. The
/// request's wall time comes back for the batch record either way.
fn fetch_seeds(
    params: &FuzzParams,
    generator: &mut Worker,
    summary: &mut Summary,
) -> Result<(Vec<Box<serde_json::value::RawValue>>, std::time::Duration), FuzzError> {
    let request = GeneratorRequest::Seeds { unit: params.unit };
    let started = std::time::Instant::now();
    let reply: BatchReply = match generator.request(&request, diffo_core::campaign::BATCH_TIMEOUT) {
        Ok(reply) => reply,
        Err(Failure::Spawn(source)) => {
            return Err(FuzzError::Spawn {
                role: params.generator.to_string(),
                source,
            });
        }
        Err(Failure::Incident(incident)) => {
            generator.stop();
            let reason = diffo_core::record::Incident::from_worker(
                params.generator,
                &incident,
                diffo_core::record::WorkerAnswer::Run,
            )
            .reason()
            .to_string();
            summary.generator_incidents.push(serde_json::json!({
                "op": "seeds",
                "reason": reason,
            }));
            return Ok((Vec::new(), started.elapsed()));
        }
    };
    let Some(items) = reply.split_items() else {
        generator.stop();
        summary.generator_incidents.push(serde_json::json!({
            "op": "seeds",
            "reason": "invalid_sample_batch",
        }));
        return Ok((Vec::new(), started.elapsed()));
    };
    Ok((items, started.elapsed()))
}
