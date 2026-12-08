//! The LibAFL executor: one input is the fuzzer's raw bytes, and running it
//! sends a `fuzz` request to the generator and the drawn value through the
//! campaign's one observe path — driver, Lean adapter, `check_q`,
//! classification — recording the same rows the campaign records.
//!
//! The worker never becomes a crash in LibAFL's sense: a crash, a timeout,
//! or a refusal-shaped answer is a campaign incident row, exactly as the
//! campaign records one, and `run_target` returns [`ExitKind::Ok`]. A
//! generator refusal (Hypothesis drew nothing from the bytes) produces no
//! row at all and no pair, so nothing enters the corpus and nothing is
//! counted as an execution of the target.
//!
//! The executor is generic over LibAFL's manager, state, and fuzzer types
//! because [`libafl::executors::Executor`] is; everything the observation
//! needs is fixed for one run and borrowed for `'a`.

use std::io::Write;
use std::time::{Duration, Instant};

use libafl::Error;
use libafl::executors::{Executor, ExitKind, HasObservers};
use libafl::prelude::{BytesInput, HasExecutions};
#[cfg(target_os = "linux")]
use libafl::observers::{MapObserver, StdMapObserver};
#[cfg(target_os = "linux")]
use libafl_bolts::ownedref::OwnedMutSlice;
use libafl_bolts::tuples::RefIndexable;

use diffo_core::campaign::{CampaignError, JsonlLog, Observer, Row, Summary};
use diffo_core::message::{GeneratorRequest, Sample};
use diffo_core::process::{Failure, Worker};
use diffo_core::record::WorkerAnswer;
use diffo_core::record::{Batch, IncidentRow, Source, Timings};

use crate::feedback::{SharedPair, outcome_pair};

/// The generator's refusal is not an execution; a run that asked for its
/// budget many times over in refusals alone is misconfigured or stuck, and
/// stops short rather than loop forever. On the pilot's targets a healthy
/// Hypothesis overrun rate sits far below this.
pub const REFUSAL_CAP_RATIO: u64 = 8;

pub(crate) const LEAN_COVERAGE_NAME: &str = "lean-edges";

#[cfg(target_os = "linux")]
pub(crate) type LeanMapObserver<'a> = StdMapObserver<'a, u8, false>;

#[cfg(target_os = "linux")]
pub(crate) fn lean_coverage_observers(map: OwnedMutSlice<'_, u8>) -> (LeanMapObserver<'_>, ()) {
    (StdMapObserver::from_mut_slice(LEAN_COVERAGE_NAME, map), ())
}

pub(crate) trait CoverageObservers {
    const LEAN_EDGES: bool = false;

    fn discard_incomplete(&mut self, _observation: &Result<Row, CampaignError>) -> Result<(), Error> {
        Ok(())
    }
}

impl CoverageObservers for () {}

#[cfg(target_os = "linux")]
impl CoverageObservers for (LeanMapObserver<'_>, ()) {
    const LEAN_EDGES: bool = true;

    fn discard_incomplete(&mut self, observation: &Result<Row, CampaignError>) -> Result<(), Error> {
        // Worker failures stop and reap the child before returning. Clear
        // anything it wrote for an observation that never reached classification.
        if matches!(observation, Ok(Row::Incident(_)) | Err(_)) {
            self.0.reset_map()?;
        }
        Ok(())
    }
}

/// The executor: the campaign's observe path behind LibAFL's run loop.
pub struct FuzzExecutor<'a, W: Write, OT = ()> {
    /// The shared observe path: driver, Lean adapter, `check_q`,
    /// classification, the quarantine set.
    observer: Observer<'a>,
    /// The generator, asked for one value per execution.
    generator: &'a mut Worker,
    /// The unit's short name, as the fuzz request names it.
    unit: &'a str,
    /// Total seconds per input across all its requests.
    input_timeout: Duration,
    /// The pilot's JSONL evidence, one row per observed input.
    log: &'a mut JsonlLog<W>,
    /// The summary under construction: rows tally into it as they land.
    summary: &'a mut Summary,
    /// The cell the feedback reads the last observation's pair from.
    pair: SharedPair,
    /// The next row's id: rows are numbered over seeds and executions, in
    /// order, as the campaign numbers them.
    next_id: u64,
    /// The id the executor started at: the rows it has observed are the
    /// difference, which is the budget loop's counter.
    first_id: u64,
    /// Fuzz requests made so far, refusals included.
    requests: u64,
    /// Requests refused with the generator's defined no-sample refusal.
    refusals: u64,
    /// A worker that could not start: the run must stop, because counting
    /// inputs as tested with no worker running would lie.
    fatal: Option<CampaignError>,
    /// Empty in pair-only mode; otherwise the Lean edge map.
    observers: OT,
}

impl<'a, W: Write, OT> FuzzExecutor<'a, W, OT> {
    /// The fixed parts of one fuzzing run, borrowed for the whole loop.
    /// `next_id` is the first row id this executor may hand out, one past
    /// the seeds'.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        observer: Observer<'a>,
        generator: &'a mut Worker,
        unit: &'a str,
        input_timeout: Duration,
        log: &'a mut JsonlLog<W>,
        summary: &'a mut Summary,
        pair: SharedPair,
        next_id: u64,
        observers: OT,
    ) -> Self {
        FuzzExecutor {
            observer,
            generator,
            unit,
            input_timeout,
            log,
            summary,
            pair,
            next_id,
            first_id: next_id,
            requests: 0,
            refusals: 0,
            fatal: None,
            observers,
        }
    }

    /// Rows observed so far by this executor, refusals excluded: the
    /// budget loop counts these.
    pub fn rows_observed(&self) -> u64 {
        self.next_id - self.first_id
    }

    /// Fuzz requests made so far, refusals included.
    pub fn requests(&self) -> u64 {
        self.requests
    }

    /// Requests the generator refused with its defined no-sample refusal:
    /// the run's guard against a fuzzer that draws nothing at all counts
    /// only these.
    pub fn refusals(&self) -> u64 {
        self.refusals
    }

    pub(crate) fn summary(&self) -> &Summary {
        self.summary
    }

    /// A worker that could not start, if one failed.
    pub fn take_fatal(&mut self) -> Option<CampaignError> {
        self.fatal.take()
    }

    /// One execution: the generator's `fuzz` request, then — when it drew a
    /// value — the shared observe path, one row, its tally, and the pair
    /// the feedback judges. The only caller is `run_target`.
    fn execute_bytes(&mut self, bytes: &[u8]) -> Result<(), Error>
    where
        OT: CoverageObservers,
    {
        let start = Instant::now();
        let request = GeneratorRequest::Fuzz {
            unit: self.unit,
            data: bytes,
        };
        self.requests += 1;
        // The fuzz request takes the input timeout fresh, as the shrink's
        // generator `check` does. Only the generator's defined no-sample
        // refusal (`no sample for <unit> in <N> bytes`, the Hypothesis
        // overrun) comes back as None with the generator up; any other
        // protocol error is the incident it always was, and stops the
        // generator.
        let unit = self.unit;
        let drawn: Option<Sample> =
            match self
                .generator
                .request_refusing(&request, self.input_timeout, |text| {
                    diffo_core::message::is_overrun_refusal(unit, text)
                }) {
                Ok(drawn) => drawn,
                Err(Failure::Spawn(source)) => {
                    self.fatal = Some(CampaignError::Spawn {
                        role: "generator".into(),
                        source,
                    });
                    return Ok(());
                }
                Err(Failure::Incident(incident)) => {
                    // A worker failed to answer: the campaign's incident
                    // shape, with the request's own timing under its label.
                    let timing = Timings::new().record("fuzz", start.elapsed().as_nanos() as u64);
                    let incident = diffo_core::record::Incident::from_worker(
                        "generator",
                        &incident,
                        WorkerAnswer::Run,
                    );
                    self.record_incident(incident, timing);
                    return Ok(());
                }
            };
        let fuzz_ns = start.elapsed().as_nanos() as u64;
        self.add_generator_timing(fuzz_ns);
        let Some(Sample { sample: value }) = drawn else {
            // The generator refused: these bytes draw no value. No row, no
            // execution of the target, no pair — and the generator is up.
            self.refusals += 1;
            return Ok(());
        };
        let id = self.next_id;
        let observation = self.observer.observe(id, Source::Fuzz, Batch::Fuzz, &value);
        self.observers.discard_incomplete(&observation)?;
        match observation {
            Ok(row) => {
                self.pair.borrow_mut().stage(outcome_pair(&row));
                if let Err(error) = self.log.write_row(&row) {
                    // An unwritable log is an environment error; stop the
                    // run rather than lose evidence silently.
                    self.fatal = Some(CampaignError::Io(error));
                    return Ok(());
                }
                self.summary.tally(&row);
                self.next_id += 1;
            }
            // A worker that cannot start stops the run; anything else is a
            // row the caller already saw recorded.
            Err(error) => self.fatal = Some(error),
        }
        Ok(())
    }

    /// The generator's round trip, under the request's own label, in the
    /// summary's timing table — the rows keep the campaign's driver, lean
    /// and `check_q` labels, so the generator's cost travels beside them.
    fn add_generator_timing(&mut self, nanoseconds: u64) {
        let side = self
            .summary
            .timing_ns
            .entry("fuzz".to_string())
            .or_default();
        side.calls += 1;
        side.total += nanoseconds;
    }

    /// One incident row: an input the generator itself failed on, which the
    /// campaign would have quarantined by value — but no value ever came to
    /// be fingerprinted, so only the row is recorded.
    fn record_incident(&mut self, incident: diffo_core::record::Incident, timing_ns: Timings) {
        let row = Row::Incident(IncidentRow {
            id: self.next_id,
            source: Source::Fuzz,
            batch: Batch::Fuzz,
            incident,
            timing_ns,
        });
        self.pair.borrow_mut().stage(outcome_pair(&row));
        if let Err(error) = self.log.write_row(&row) {
            self.fatal = Some(CampaignError::Io(error));
            return;
        }
        self.summary.tally(&row);
        self.next_id += 1;
    }
}

impl<W: Write, OT> HasObservers for FuzzExecutor<'_, W, OT> {
    type Observers = OT;

    fn observers(&self) -> RefIndexable<&Self::Observers, Self::Observers> {
        RefIndexable::from(&self.observers)
    }

    fn observers_mut(&mut self) -> RefIndexable<&mut Self::Observers, Self::Observers> {
        RefIndexable::from(&mut self.observers)
    }
}

impl<EM, S, Z, W: Write, OT> Executor<EM, BytesInput, S, Z> for FuzzExecutor<'_, W, OT>
where
    S: HasExecutions,
    OT: CoverageObservers,
{
    fn run_target(
        &mut self,
        _fuzzer: &mut Z,
        state: &mut S,
        _manager: &mut EM,
        input: &BytesInput,
    ) -> Result<ExitKind, Error> {
        *state.executions_mut() += 1;
        self.execute_bytes(input.as_ref())?;
        // Worker failures are incidents on rows, never crashes: the target
        // runs in other processes, and the observation survived to say so.
        Ok(ExitKind::Ok)
    }
}
