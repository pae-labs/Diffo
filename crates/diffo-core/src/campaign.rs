//! The campaign runner on `diffo-core`'s typed messages. Given the three
//! workers of a target (original, Lean adapter, generator) it draws batches,
//! observes every input once, writes one JSONL row per input, tallies the
//! summary, and reduces every finding class with the core shrinker.
//!
//! # Design notes
//!
//! - **Generator-enforced budgets.** Target generators enforce their own
//!   declared budgets before emitting samples. Omitted rows remain reachable:
//!   `driver_budget` when the original itself answers `rejected:budget`, and
//!   `invalid_json` for malformed `diffo submit` input. The shrinker's
//!   candidate gate checks the quarantine set; shrinking only lowers
//!   magnitudes, so it does not newly violate a budget.
//!
//! - **Deterministic per-batch seeds via SplitMix64.** One 64-bit seed per
//!   `generate` batch, in batch order, is derived deterministically from
//!   `--seed`.
//!
//! - **Derived optional record fields.** Rather than requiring a static
//!   per-unit field table, the runner visits a record's fields in their wire
//!   order and treats a field as optional when an observed value in the
//!   campaign carried `{"none": null}` there.
//!
//! The findings on disk (`finding.json` and the reproduction files) are
//! described in [`crate::finding`]; the tool writes the document, and the
//! reproduction files stay target-authored.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::fmt;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::Path;
use std::time::{Duration, Instant};

use flate2::Compression;
use flate2::write::GzEncoder;
use num_bigint::BigUint;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::classify::{self, Classification, ClassifyError, Role, Verdict};
use crate::config::Policy;
use crate::message::{
    Answer, Description, GeneratorRequest, Holds, QAnswer, Request, Restriction, RestrictionKind,
};
use crate::process::{Failure, Worker};
use crate::record::{
    Batch, Classified, Incident, IncidentRow, Omission, Omitted, Source, Timings, WorkerAnswer,
    to_pilot_line,
};
use crate::shrink::{Outcome, Shrinker};
use crate::value::Value;

/// Inputs per generate batch, as the pilot draws them.
pub const BATCH_SIZE: u64 = 500;

/// How long a describe/seeds/generate request may take, as the pilot's
/// `BATCH_TIMEOUT`. Single-input requests use the run's input timeout.
pub const BATCH_TIMEOUT: Duration = Duration::from_secs(120);

/// Which campaign inputs to draw: the seeds batch (id `-1`), then generate
/// batches of [`BATCH_SIZE`] until `count` draws were requested. The per
/// batch seeds come from SplitMix64 seeded with the campaign seed — see the
/// [module](self) deviation note.
pub struct BatchPlan {
    remaining: u64,
    started: bool,
    next_id: u64,
    rng: SplitMix64,
}

struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
}

/// One planned batch the runner asks the generator for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BatchRequest {
    /// `-1` for the seeds batch, `0, 1, 2, ...` for generate batches.
    pub id: i64,
    pub source: Source,
    /// A fresh 64-bit seed, for generate batches.
    pub seed: Option<u64>,
    /// How many draws to request, for generate batches.
    pub count: Option<u64>,
}

/// The batch reply as the pilot sees it after json.loads: only its
/// `samples` entry matters, and its raw text stays untouched until the
/// shape check — a `{"samples": {}}` is not a decode failure but the
/// pilot's invalid_sample_batch. A repeated `samples` key is last-wins, as
/// the pilot's dict would be. Whatever else the reply carries is ignored.
///
/// The `seeds` and `generate` replies have this shape; `diffo-fuzz`
/// decodes its `seeds` reply with the same type so a seed sample keeps the
/// record field order the generator sent, one decode failure per sample.
#[derive(Debug)]
pub struct BatchReply {
    samples: Option<Box<serde_json::value::RawValue>>,
}

impl BatchReply {
    /// The reply's samples, split so that each keeps its raw text — `None`
    /// when the reply is not the pilot's shape (`samples` present and a
    /// list), which the pilot names invalid_sample_batch.
    pub fn split_items(&self) -> Option<Vec<Box<serde_json::value::RawValue>>> {
        let items: Option<Vec<_>> = self
            .samples
            .as_ref()
            .filter(|raw| raw.get().trim_start().starts_with('['))
            .and_then(|raw| {
                serde_json::from_str::<Vec<Box<serde_json::value::RawValue>>>(raw.get()).ok()
            });
        items
    }
}

impl<'de> Deserialize<'de> for BatchReply {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::{IgnoredAny, MapAccess, Visitor};

        struct BatchReplyVisitor;

        impl<'de> Visitor<'de> for BatchReplyVisitor {
            type Value = BatchReply;

            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object carrying a samples entry")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<BatchReply, A::Error> {
                let mut samples = None;
                while let Some(key) = map.next_key::<String>()? {
                    if key == "samples" {
                        samples = Some(map.next_value()?);
                    } else {
                        map.next_value::<IgnoredAny>()?;
                    }
                }
                Ok(BatchReply { samples })
            }
        }

        deserializer.deserialize_map(BatchReplyVisitor)
    }
}

/// Plans the campaign's batches: seeds, then generate batches.
pub fn batch_plan(count: u64, seed: u64) -> BatchPlan {
    BatchPlan {
        remaining: count,
        started: false,
        next_id: 0,
        rng: SplitMix64 { state: seed },
    }
}

impl Iterator for BatchPlan {
    type Item = BatchRequest;

    fn next(&mut self) -> Option<BatchRequest> {
        if !self.started {
            self.started = true;
            return Some(BatchRequest {
                id: -1,
                source: Source::Seed,
                seed: None,
                count: None,
            });
        }
        if self.remaining == 0 {
            return None;
        }
        let count = BATCH_SIZE.min(self.remaining);
        self.remaining -= count;
        let request = BatchRequest {
            id: self.next_id as i64,
            source: Source::Random,
            seed: Some(self.rng.next_u64()),
            count: Some(count),
        };
        self.next_id += 1;
        Some(request)
    }
}

/// The pilot's size precedence: total integer magnitude, then the number of
/// integer atoms, then the raw decimal texts over the record's fields in
/// wire order (a non-int atom contributes the empty text). A non-record
/// value falls back to zero magnitude and its encoding.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Rank {
    pub magnitude: BigUint,
    pub ints: usize,
    pub atoms: Vec<String>,
}

/// Ranks a value the way the pilot's `size()` does.
pub fn size_rank(value: &Value) -> Rank {
    match value {
        Value::Record(fields) => {
            let mut magnitude = BigUint::default();
            let mut ints = 0;
            let mut atoms = Vec::with_capacity(fields.len());
            for (_, atom) in fields.iter() {
                match atom {
                    Value::Int(n) => {
                        magnitude += n.magnitude();
                        ints += 1;
                        atoms.push(n.to_string());
                    }
                    _ => atoms.push(String::new()),
                }
            }
            Rank {
                magnitude,
                ints,
                atoms,
            }
        }
        other => Rank {
            magnitude: BigUint::default(),
            ints: 0,
            atoms: vec![other.to_json()],
        },
    }
}

/// The pilot's quarantine fingerprint: SHA-256 over the value's canonical
/// JSON — compact, with every object's keys sorted. Record *keys* in the
/// message format are ASCII, so the difference from the pilot's
/// `json.dumps(..., sort_keys=True)` ASCII escaping cannot split a
/// fingerprint within one run.
pub fn fingerprint(value: &Value) -> [u8; 32] {
    let json = serde_json::to_value(value).expect("a value serializes");
    let text = serde_json::to_string(&json).expect("a value has no non-string keys");
    Sha256::digest(text.as_bytes()).into()
}

/// A row's identity: its number in the campaign, where it came from, and
/// which batch drew it. Every row shape opens with these three fields.
#[derive(Clone, Copy, Debug)]
struct RowHeader {
    id: u64,
    source: Source,
    batch: Batch,
}

/// What the tool did with one input. Serializes as the row it carries —
/// never as a tagged choice between them.
#[derive(Clone, Debug)]
pub enum Row {
    Classified(Classified),
    Omitted(Omitted),
    Incident(IncidentRow),
}

impl Serialize for Row {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Row::Classified(row) => row.serialize(serializer),
            Row::Omitted(row) => row.serialize(serializer),
            Row::Incident(row) => row.serialize(serializer),
        }
    }
}

/// One source cohort of the summary: the pilot's `by_source` entry.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct Cohort {
    pub inputs: u64,
    pub accepted: u64,
    /// Only the cells that occurred, like the pilot's `Counter`.
    pub cells: BTreeMap<String, u64>,
    pub q_rows: BTreeMap<String, u64>,
}

/// Per request side: how many calls, and their total nanoseconds.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
pub struct SideTiming {
    pub calls: u64,
    pub total: u64,
}

/// One finding class in the summary: the pilot's `findings` entry.
#[derive(Clone, Debug, Default)]
pub struct FindingEntry {
    pub count: u64,
    /// The smallest row carrying the class, and its rank.
    pub smallest: Option<(Rank, Classified)>,
    /// Set by the runner once the reduction is decided.
    pub smallest_observed_id: Option<u64>,
    /// The reduction status object, once decided.
    pub reduction: Option<serde_json::Value>,
}

/// Additional evidence for a duration-limited fuzz campaign, excluding its seed phase.
#[derive(Clone, Debug, Serialize)]
pub struct TimedMutations {
    pub duration_secs: std::num::NonZeroU64,
    pub mutation_elapsed_ns: u64,
    pub mutation_requests: u64,
    pub mutation_refusals: u64,
    pub mutation_rows: u64,
    pub stop_reason: &'static str,
}

/// The campaign summary, in the pilot's schema. [`Summary::to_json`] emits
/// the pilot's keys for count-based runs; timed runs record their mutation
/// budget and measurements instead of `random_requested`.
#[derive(Clone, Debug)]
pub struct Summary {
    pub unit: String,
    pub theorem: String,
    pub generator: String,
    /// The pilot's word for random mode.
    pub mode: &'static str,
    pub pinned_commits: BTreeMap<String, String>,
    pub random_requested: u64,
    pub timed_mutations: Option<TimedMutations>,
    pub seed: u64,
    pub batch_size: u64,
    pub input_timeout_s: f64,
    pub inputs: u64,
    pub classified: u64,
    pub accepted: u64,
    pub covered: u64,
    /// The four acceptance cells, all present, zero included.
    pub cells: BTreeMap<String, u64>,
    /// The five part 2 rows, all present, zero included.
    pub q_rows: BTreeMap<String, u64>,
    pub lean_rejections: BTreeMap<String, u64>,
    pub verdicts: BTreeMap<String, u64>,
    pub mismatch_q: BTreeMap<String, u64>,
    pub comparison_rules: BTreeMap<String, u64>,
    /// Only the sources that occurred.
    pub by_source: BTreeMap<String, Cohort>,
    pub omitted: BTreeMap<String, u64>,
    pub incidents: BTreeMap<String, u64>,
    pub generator_incidents: Vec<serde_json::Value>,
    pub batches: Vec<serde_json::Value>,
    pub timing_ns: BTreeMap<String, SideTiming>,
    pub findings: BTreeMap<String, FindingEntry>,
    /// Set when the generator answered `describe`.
    pub restrictions: Option<Vec<serde_json::Value>>,
    /// Set when the generator answered `describe`.
    pub generator_description: Option<serde_json::Value>,
    /// Set when the generator answered `describe`.
    pub policy: Option<serde_json::Value>,
    pub elapsed_ns: u64,
    pub raw_file: String,
}

impl Summary {
    /// The pilot's `empty_summary`.
    // The pilot's constructor takes the same eight facts.
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        unit: &str,
        theorem: &str,
        generator: &str,
        count: u64,
        seed: u64,
        input_timeout_s: f64,
        original_commit: &str,
        lean_commit: &str,
    ) -> Summary {
        let zero = |name: &str| (name.to_string(), 0u64);
        Summary {
            unit: unit.to_string(),
            theorem: theorem.to_string(),
            generator: generator.to_string(),
            mode: "generated",
            pinned_commits: BTreeMap::from([
                ("original".to_string(), original_commit.to_string()),
                ("lean".to_string(), lean_commit.to_string()),
            ]),
            random_requested: count,
            timed_mutations: None,
            seed,
            batch_size: BATCH_SIZE,
            input_timeout_s,
            inputs: 0,
            classified: 0,
            accepted: 0,
            covered: 0,
            cells: BTreeMap::from([
                zero("accepted_covered"),
                zero("accepted_excluded"),
                zero("rejected_covered"),
                zero("rejected_excluded"),
            ]),
            q_rows: BTreeMap::from([
                zero("holds"),
                zero("fails"),
                zero("unchecked"),
                zero("excluded"),
                zero("no_original_output"),
            ]),
            lean_rejections: BTreeMap::from([zero("type"), zero("precondition")]),
            verdicts: BTreeMap::new(),
            mismatch_q: BTreeMap::new(),
            comparison_rules: BTreeMap::new(),
            by_source: BTreeMap::new(),
            omitted: BTreeMap::new(),
            incidents: BTreeMap::new(),
            generator_incidents: Vec::new(),
            batches: Vec::new(),
            timing_ns: BTreeMap::new(),
            findings: BTreeMap::new(),
            restrictions: None,
            generator_description: None,
            policy: None,
            elapsed_ns: 0,
            raw_file: format!("{unit}.jsonl.gz"),
        }
    }

    /// What the runner records when the generator answered `describe`: the
    /// restrictions that apply to the unit, the generator's own metadata,
    /// and the comparison policy.
    pub fn describe_succeeded(
        &mut self,
        restrictions: Vec<serde_json::Value>,
        generator_description: serde_json::Value,
        policy: serde_json::Value,
    ) {
        self.restrictions = Some(restrictions);
        self.generator_description = Some(generator_description);
        self.policy = Some(policy);
    }

    /// How many finding classes the campaign observed.
    pub fn distinct_classes(&self) -> usize {
        self.findings.len()
    }

    /// The pilot's `tally`, one row at a time.
    pub fn tally(&mut self, row: &Row) {
        // Tally one serialized row into the summary counters and cohorts.
        let json = serde_json::to_value(row).expect("a row serializes");
        self.inputs += 1;
        let source = json["source"].as_str().expect("a row names its source");
        let cohort = self.by_source.entry(source.to_string()).or_default();
        cohort.inputs += 1;
        for (label, nanoseconds) in json["timing_ns"].as_object().expect("a row times itself") {
            let side = self.timing_ns.entry(label.clone()).or_default();
            side.calls += 1;
            side.total += nanoseconds.as_u64().expect("nanoseconds");
        }
        if let Some(incident) = json.get("incident") {
            let key = format!(
                "{}:{}",
                incident["role"].as_str().expect("a role"),
                incident["reason"].as_str().expect("a reason"),
            );
            *self.incidents.entry(key).or_default() += 1;
            return;
        }
        if let Some(omitted) = json.get("omitted").and_then(|o| o.as_str()) {
            *self.omitted.entry(omitted.to_string()).or_default() += 1;
            return;
        }
        self.classified += 1;
        let cell = json["cell"].as_str().expect("a classified row has a cell");
        let q_row = json["q_row"]
            .as_str()
            .expect("a classified row has a q_row");
        *self
            .cells
            .get_mut(cell)
            .expect("a cell the classifier names") += 1;
        *self
            .q_rows
            .get_mut(q_row)
            .expect("a q_row the classifier names") += 1;
        *cohort.cells.entry(cell.to_string()).or_default() += 1;
        *cohort.q_rows.entry(q_row.to_string()).or_default() += 1;
        let lean = json["lean"]
            .as_object()
            .expect("a classified row has a lean answer");
        let original = json["original"]
            .as_object()
            .expect("a classified row has an original answer");
        if let Some(reason) = lean.get("rejected").and_then(|r| r.as_str()) {
            *self
                .lean_rejections
                .get_mut(reason)
                .expect("a lean rejection the classifier names") += 1;
        } else {
            self.covered += 1;
        }
        if !original.contains_key("rejected") {
            self.accepted += 1;
            cohort.accepted += 1;
        }
        let verdict = json["verdict"].as_str().expect("a verdict");
        *self.verdicts.entry(verdict.to_string()).or_default() += 1;
        if let Some(rule) = json.get("comparison_rule").and_then(|r| r.as_str()) {
            *self.comparison_rules.entry(rule.to_string()).or_default() += 1;
        }
        if verdict == "value_mismatch" {
            *self.mismatch_q.entry(q_row.to_string()).or_default() += 1;
        }
        if let Some(class) = json.get("finding_class").and_then(|c| c.as_str()) {
            let Row::Classified(classified) = row else {
                unreachable!("only a classified row carries a finding_class")
            };
            let entry = self.findings.entry(class.to_string()).or_default();
            entry.count += 1;
            let rank = size_rank(&classified.value);
            if entry.smallest.as_ref().is_none_or(|(best, _)| rank < *best) {
                entry.smallest = Some((rank, classified.clone()));
            }
        }
    }

    /// The summary as the pilot dumps it: an object whose keys sort, with
    /// the generator's three keys only when its describe was answered.
    pub fn to_json(&self) -> serde_json::Value {
        let mut root = serde_json::Map::new();
        let insert = |root: &mut serde_json::Map<String, serde_json::Value>,
                      key: &str,
                      value: serde_json::Value| {
            root.insert(key.to_string(), value);
        };
        insert(&mut root, "schema", serde_json::json!(1));
        insert(&mut root, "unit", serde_json::json!(self.unit));
        insert(&mut root, "theorem", serde_json::json!(self.theorem));
        insert(&mut root, "generator", serde_json::json!(self.generator));
        insert(&mut root, "mode", serde_json::json!(self.mode));
        insert(
            &mut root,
            "pinned_commits",
            serde_json::json!(self.pinned_commits),
        );
        if let Some(timed) = &self.timed_mutations {
            let serde_json::Value::Object(fields) = serde_json::json!(timed) else {
                unreachable!("TimedMutations serializes as an object")
            };
            root.extend(fields);
        } else {
            insert(
                &mut root,
                "random_requested",
                serde_json::json!(self.random_requested),
            );
        }
        insert(&mut root, "seed", serde_json::json!(self.seed));
        insert(&mut root, "batch_size", serde_json::json!(self.batch_size));
        insert(
            &mut root,
            "input_timeout_s",
            serde_json::json!(self.input_timeout_s),
        );
        insert(&mut root, "inputs", serde_json::json!(self.inputs));
        insert(&mut root, "classified", serde_json::json!(self.classified));
        insert(&mut root, "accepted", serde_json::json!(self.accepted));
        insert(&mut root, "covered", serde_json::json!(self.covered));
        insert(&mut root, "cells", serde_json::json!(self.cells));
        insert(&mut root, "q_rows", serde_json::json!(self.q_rows));
        insert(
            &mut root,
            "lean_rejections",
            serde_json::json!(self.lean_rejections),
        );
        insert(&mut root, "verdicts", serde_json::json!(self.verdicts));
        insert(&mut root, "mismatch_q", serde_json::json!(self.mismatch_q));
        insert(
            &mut root,
            "comparison_rules",
            serde_json::json!(self.comparison_rules),
        );
        insert(&mut root, "by_source", serde_json::json!(self.by_source));
        insert(&mut root, "omitted", serde_json::json!(self.omitted));
        insert(&mut root, "incidents", serde_json::json!(self.incidents));
        insert(
            &mut root,
            "generator_incidents",
            serde_json::json!(self.generator_incidents),
        );
        insert(&mut root, "batches", serde_json::json!(self.batches));
        let timing: serde_json::Map<String, serde_json::Value> = self
            .timing_ns
            .iter()
            .map(|(side, t)| {
                (
                    side.clone(),
                    serde_json::json!({
                        "calls": t.calls,
                        "total": t.total,
                        "mean": t.total as f64 / t.calls as f64,
                    }),
                )
            })
            .collect();
        insert(&mut root, "timing_ns", serde_json::Value::Object(timing));
        let findings: serde_json::Map<String, serde_json::Value> = self
            .findings
            .iter()
            .map(|(class, entry)| {
                let mut finding = serde_json::Map::new();
                finding.insert("count".into(), serde_json::json!(entry.count));
                if let Some(id) = entry.smallest_observed_id {
                    finding.insert("smallest_observed_id".into(), serde_json::json!(id));
                }
                if let Some(reduction) = &entry.reduction {
                    finding.insert("reduction".into(), reduction.clone());
                }
                (class.clone(), serde_json::Value::Object(finding))
            })
            .collect();
        insert(&mut root, "findings", serde_json::Value::Object(findings));
        insert(
            &mut root,
            "distinct_classes",
            serde_json::json!(self.distinct_classes()),
        );
        insert(&mut root, "elapsed_ns", serde_json::json!(self.elapsed_ns));
        insert(&mut root, "raw_file", serde_json::json!(self.raw_file));
        if let Some(restrictions) = &self.restrictions {
            insert(&mut root, "restrictions", serde_json::json!(restrictions));
        }
        if let Some(description) = &self.generator_description {
            insert(&mut root, "generator_description", description.clone());
        }
        if let Some(policy) = &self.policy {
            insert(&mut root, "policy", policy.clone());
        }
        serde_json::Value::Object(root)
    }
}

/// Writes the summary the way the pilot dumps it: sorted keys, 2-space
/// indent, one trailing newline, exclusive create.
pub fn write_summary(path: &Path, summary: &Summary) -> std::io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    let text = serde_json::to_string_pretty(&summary.to_json()).expect("a summary serializes");
    writeln!(file, "{text}")
}

/// The gzip JSONL evidence log, one compact row per line. Exclusive create,
/// the pilot's `compresslevel=1`.
pub struct JsonlLog<W: Write> {
    encoder: GzEncoder<W>,
    first_finding: Option<fn(u64, &str) -> std::io::Result<()>>,
}

impl JsonlLog<std::fs::File> {
    /// Opens `<unit>.jsonl.gz` for a new run.
    pub fn create(path: &Path) -> std::io::Result<JsonlLog<std::fs::File>> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        Ok(JsonlLog {
            encoder: GzEncoder::new(file, Compression::new(1)),
            first_finding: None,
        })
    }
}

impl<W: Write> JsonlLog<W> {
    /// Report the first classified finding's id and exact JSONL evidence as soon as it is logged.
    pub fn on_first_finding(&mut self, report: fn(u64, &str) -> std::io::Result<()>) {
        self.first_finding = Some(report);
    }

    /// Write one row in observation order, then notify a waiting first-finding reporter.
    pub fn write_row(&mut self, row: &Row) -> std::io::Result<()> {
        let line = to_pilot_line(row);
        self.encoder.write_all(line.as_bytes())?;
        self.encoder.write_all(b"\n")?;
        if let Row::Classified(classified) = row
            && classified.classification.finding_class.is_some()
            && let Some(report) = self.first_finding.take()
        {
            report(classified.id, &line)?;
        }
        Ok(())
    }

    /// Finishes the gzip stream. Dropping without finishing loses the tail.
    pub fn finish(self) -> std::io::Result<W> {
        self.encoder.finish()
    }
}

/// Why a campaign stops. A worker that cannot start is a configuration
/// error and must stop the run — counting inputs as tested with no worker
/// running would lie — and an unwritable log is an environment error.
/// Everything the workers themselves do wrong is an incident, recorded per
/// input or per batch, never a campaign error.
#[derive(Debug)]
pub enum CampaignError {
    Spawn {
        role: String,
        source: std::io::Error,
    },
    Io(std::io::Error),
}

impl fmt::Display for CampaignError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            CampaignError::Spawn { role, source } => {
                write!(f, "could not start the {role} worker: {source}")
            }
            CampaignError::Io(error) => write!(f, "the evidence log failed: {error}"),
        }
    }
}

impl std::error::Error for CampaignError {}

/// The fixed facts a campaign runs under.
pub struct RunParams<'a> {
    /// The unit's short name, as generators and the policy name it.
    pub unit: &'a str,
    /// The full theorem name the sides are asked about.
    pub theorem: &'a str,
    /// The generator's name, as `diffo.toml` names it.
    pub generator: &'a str,
    /// Random draws in addition to the boundary seeds.
    pub count: u64,
    pub seed: u64,
    /// Total time per input across all its requests.
    pub input_timeout: Duration,
    pub original_commit: &'a str,
    pub lean_commit: &'a str,
    pub policy: &'a Policy,
}

/// What one observation call came back with. A worker that cannot start is
/// fatal; anything else is an [`Incident`] the pilot would have recorded.
enum CallFailure {
    Spawn(std::io::Error),
    Incident(Incident),
}

/// One timed request to one worker, the pilot's `call()`: the label is
/// always recorded, the remaining input timeout is honored before the
/// request is sent, and a timed-out side is stopped like the pilot closes
/// its endpoint.
///
/// A request that starts a worker with a startup timeout of its own is not
/// charged to the input: `deadline` moves back by what that request took.
fn call<A: DeserializeOwned>(
    worker: &mut Worker,
    request: impl serde::Serialize,
    label: &str,
    role: &str,
    answer_kind: WorkerAnswer,
    deadline: &mut Instant,
    timings: &mut Vec<(String, u64)>,
) -> Result<A, CallFailure> {
    let start = Instant::now();
    let uncharged = worker.starts_on_its_own_time();
    let outcome =
        (|| {
            let now = Instant::now();
            if now >= *deadline {
                worker.stop();
                return Err(CallFailure::Incident(Incident::failure(
                    role,
                    "input_timeout",
                )));
            }
            match worker.request(&request, *deadline - now) {
                Ok(answer) => Ok(answer),
                Err(Failure::Spawn(error)) => Err(CallFailure::Spawn(error)),
                Err(Failure::Incident(incident)) => Err(CallFailure::Incident(
                    Incident::from_worker(role, &incident, answer_kind),
                )),
            }
        })();
    let elapsed = start.elapsed();
    if uncharged {
        *deadline += elapsed;
    }
    timings.push((label.to_string(), elapsed.as_nanos() as u64));
    outcome
}

/// The observation part of a row: what the runner observed, without the
/// row's own id, source and batch. This is the pilot's `witness` shape.
#[derive(Clone, Debug, Serialize)]
pub struct Observation {
    pub(crate) value: Value,
    pub(crate) original: Answer,
    pub(crate) lean: Answer,
    pub(crate) q: Option<QAnswer>,
    pub(crate) timing_ns: Timings,
    #[serde(flatten)]
    pub(crate) classification: Classification,
}

impl Observation {
    fn to_value(&self) -> serde_json::Value {
        serde_json::to_value(self).expect("an observation serializes")
    }

    /// Adds the row's own identity, as `run` and `submit` write it.
    pub(crate) fn into_classified(self, id: u64, source: Source, batch: Batch) -> Classified {
        Classified {
            id,
            source,
            batch,
            value: self.value,
            original: self.original,
            lean: self.lean,
            q: self.q,
            timing_ns: self.timing_ns,
            classification: self.classification,
        }
    }
}

/// What one observation came to, shared verbatim by the campaign's
/// `observe`, the shrink predicate, `submit`, and `diffo-fuzz`: the
/// same calls in the same order, with the same incidents and the same
/// stopping of a side that sent an answer the classifier refuses.
pub enum Observed {
    /// A full four-case observation.
    Classified(Observation),
    /// The original refused the input at a limit that is not compared: a
    /// budget we chose, or a documented precondition its driver checks.
    /// `omission` is the row's reason.
    DriverOmitted {
        original: Answer,
        omission: &'static str,
        timing_ns: Timings,
    },
    /// A worker failed, or sent an answer the classifier refuses; the side
    /// that failed is already stopped. This is the pilot's incident shape.
    Incident {
        incident: Incident,
        timing_ns: Timings,
    },
    /// A worker could not start: a configuration error, which stops the
    /// caller — counting inputs as tested with no worker running would lie.
    Spawn {
        role: &'static str,
        source: std::io::Error,
    },
}

/// Runs the original, runs the adapter, checks Q where the table wants it,
/// and classifies. Never retries; the caller decides what a failed input
/// means for its own bookkeeping (the campaign quarantines by fingerprint).
pub(crate) fn observe_input(
    theorem: &str,
    unit: &str,
    policy: &Policy,
    input_timeout: Duration,
    original: &mut Worker,
    lean: &mut Worker,
    value: &Value,
) -> Observed {
    let mut deadline = Instant::now() + input_timeout;
    let mut timings = Vec::new();
    let run = Request::Run { theorem, value };
    let original_answer: Answer = match call(
        original,
        run,
        "driver",
        "driver",
        WorkerAnswer::Run,
        &mut deadline,
        &mut timings,
    ) {
        Ok(answer) => answer,
        Err(CallFailure::Spawn(source)) => {
            return Observed::Spawn {
                role: "driver",
                source,
            };
        }
        Err(CallFailure::Incident(incident)) => {
            return Observed::Incident {
                incident,
                timing_ns: timings_into(timings),
            };
        }
    };
    if let Err(error) = classify::outcome(&Role::Driver, &original_answer, unit, policy) {
        original.stop();
        return classification_incident("driver", error, timings);
    }
    if let Some(omission) = Omission::of_driver(&original_answer) {
        // Not compared, so the Lean side is not asked.
        return Observed::DriverOmitted {
            original: original_answer,
            omission,
            timing_ns: timings_into(timings),
        };
    }
    let lean_answer: Answer = match call(
        lean,
        run,
        "lean",
        "lean",
        WorkerAnswer::Run,
        &mut deadline,
        &mut timings,
    ) {
        Ok(answer) => answer,
        Err(CallFailure::Spawn(source)) => {
            return Observed::Spawn {
                role: "lean",
                source,
            };
        }
        Err(CallFailure::Incident(incident)) => {
            return Observed::Incident {
                incident,
                timing_ns: timings_into(timings),
            };
        }
    };
    if let Err(error) = classify::outcome(&Role::Lean, &lean_answer, unit, policy) {
        lean.stop();
        return classification_incident("lean", error, timings);
    }
    let q: Option<QAnswer> = if !matches!(original_answer, Answer::Rejected(_))
        && !matches!(lean_answer, Answer::Rejected(_))
    {
        let check = Request::CheckQ {
            theorem,
            value,
            output: &original_answer,
        };
        match call(
            lean,
            check,
            "check_q",
            "lean",
            WorkerAnswer::Q,
            &mut deadline,
            &mut timings,
        ) {
            Ok(q) => Some(q),
            Err(CallFailure::Spawn(source)) => {
                return Observed::Spawn {
                    role: "lean",
                    source,
                };
            }
            Err(CallFailure::Incident(incident)) => {
                return Observed::Incident {
                    incident,
                    timing_ns: timings_into(timings),
                };
            }
        }
    } else {
        None
    };
    match classify::classify(&original_answer, &lean_answer, q.as_ref(), policy, unit) {
        Ok(classification) => Observed::Classified(Observation {
            value: value.clone(),
            original: original_answer,
            lean: lean_answer,
            q,
            timing_ns: timings_into(timings),
            classification,
        }),
        Err(error) => {
            // A classification failure names the side that sent the answer;
            // the pilot closes that endpoint (the next request starts a
            // fresh process).
            match error.role() {
                Some(Role::Driver) => {
                    original.stop();
                    classification_incident("driver", error, timings)
                }
                Some(Role::Lean) => {
                    lean.stop();
                    classification_incident("lean", error, timings)
                }
                // Caller errors: the runner never classifies a budget
                // answer, and never hands Q a cell it does not belong to.
                None => unreachable!("a caller error is not an incident: {error}"),
            }
        }
    }
}

/// The pilot's incident for an answer the classifier refuses.
fn classification_incident(
    role: &'static str,
    error: ClassifyError,
    timings: Vec<(String, u64)>,
) -> Observed {
    Observed::Incident {
        incident: Incident::from_error(role, &error),
        timing_ns: timings_into(timings),
    }
}

/// What the shrink predicate decided about one candidate.
enum Predicate {
    /// Kept: the candidate reproduces the finding's signature, and here is
    /// its observation row for the witness.
    Keep(Observation),
    /// Not kept, nothing happened.
    Reject,
    /// A worker or classification failure: the whole shrink aborts.
    Incident(serde_json::Value),
    /// The worker could not start: the campaign stops.
    Fatal(CampaignError),
}

/// The observation path shared by the campaign runner, the shrink predicate,
/// `submit`, and `diffo-fuzz`: the quarantine set of
/// fingerprinted inputs, the shared observe path, and the JSONL row
/// shapes. Public so the fuzzer runs the same observe without the
/// campaign's batches and reductions — the classification is never
/// duplicated.
///
/// A value that failed once is quarantined by fingerprint and never
/// retried; its later sightings come back as [`Omission::QUARANTINED`]
/// omissions with nothing on the row.
pub struct Observer<'a> {
    theorem: &'a str,
    unit: &'a str,
    policy: &'a Policy,
    input_timeout: Duration,
    original: &'a mut Worker,
    lean: &'a mut Worker,
    quarantine: HashSet<[u8; 32]>,
}

impl<'a> Observer<'a> {
    /// The fixed facts one observation path runs under: the theorem and
    /// unit the sides are asked about, the comparison policy, and the
    /// per-input timeout across all of an input's requests.
    pub fn new(
        theorem: &'a str,
        unit: &'a str,
        policy: &'a Policy,
        input_timeout: Duration,
        original: &'a mut Worker,
        lean: &'a mut Worker,
    ) -> Observer<'a> {
        Observer {
            theorem,
            unit,
            policy,
            input_timeout,
            original,
            lean,
            quarantine: HashSet::new(),
        }
    }

    /// Whether a value is quarantined: it failed once, and the pilot never
    /// retries a failed input.
    pub fn is_quarantined(&self, value: &Value) -> bool {
        self.quarantine.contains(&fingerprint(value))
    }

    /// Quarantines a value by its fingerprint.
    pub fn quarantine(&mut self, value: &Value) {
        self.quarantine.insert(fingerprint(value));
    }

    /// The raw shared path: run the original, run the adapter, check Q
    /// where the table wants it, classify. The shrink predicate uses this
    /// form; [`Observer::observe`] adds the row shapes.
    pub fn observe_value(&mut self, value: &Value) -> Observed {
        observe_input(
            self.theorem,
            self.unit,
            self.policy,
            self.input_timeout,
            self.original,
            self.lean,
            value,
        )
    }

    /// The pilot's `Runner.observe`, minus the input gate: run the original,
    /// run the adapter, check Q where the table wants it, classify. Never
    /// retries an input; a failed input is quarantined by fingerprint.
    pub fn observe(
        &mut self,
        id: u64,
        source: Source,
        batch: Batch,
        value: &Value,
    ) -> Result<Row, CampaignError> {
        // The pilot checks the quarantine set before any request: an input
        // that failed once is never retried, and carries nothing on the row.
        if self.is_quarantined(value) {
            return Ok(Row::Omitted(Omitted {
                id,
                source,
                batch,
                value: None,
                original: None,
                omitted: Omission::from(Omission::QUARANTINED),
                timing_ns: Timings::new(),
            }));
        }
        match self.observe_value(value) {
            Observed::Classified(observation) => Ok(Row::Classified(
                observation.into_classified(id, source, batch),
            )),
            Observed::DriverOmitted {
                original,
                omission,
                timing_ns,
            } => Ok(Row::Omitted(Omitted {
                id,
                source,
                batch,
                value: Some(value.clone()),
                original: Some(original),
                omitted: Omission::from(omission),
                timing_ns,
            })),
            Observed::Incident {
                incident,
                timing_ns,
            } => {
                // A worker failed on this input: quarantine it, record the
                // incident.
                self.quarantine(value);
                Ok(Row::Incident(IncidentRow {
                    id,
                    source,
                    batch,
                    incident,
                    timing_ns,
                }))
            }
            Observed::Spawn { role, source } => Err(CampaignError::Spawn {
                role: role.to_string(),
                source,
            }),
        }
    }
}

/// The campaign state: the three workers, the summary under construction,
/// and the shared observation path with its quarantine set.
struct Campaign<'a> {
    params: &'a RunParams<'a>,
    summary: Summary,
    observer: Observer<'a>,
    /// Record fields seen carrying `none` anywhere in the campaign — the
    /// derived optional set, per the module deviation note.
    none_fields: BTreeSet<String>,
    generator: &'a mut Worker,
}

impl<'a> Campaign<'a> {
    /// The campaign's observation, through the shared [`Observer`]: the
    /// quarantine set and the row shapes live there so `diffo-fuzz`
    /// runs the same path.
    fn observe(&mut self, header: RowHeader, value: &Value) -> Result<Row, CampaignError> {
        self.observer
            .observe(header.id, header.source, header.batch, value)
    }

    /// The pilot's `describe`: the generator's restrictions and metadata,
    /// or one generator incident and no inputs at all.
    fn describe(&mut self) -> Result<(), CampaignError> {
        describe_generator(self.params, self.generator, &mut self.summary)
    }

    /// The pilot's `campaign_batches`: ask for one batch at a time, record
    /// the batch, and on a generator incident record it and move on with no
    /// inputs — never regenerated, never counted.
    ///
    /// Each sample is decoded straight from the reply's raw text into the
    /// message format, so a record's fields keep the wire order the
    /// generator sent (and a repeated field is refused); routing them
    /// through `serde_json::Value` would sort record keys instead. Every
    /// sample yields its row in place: a sample outside the value format
    /// becomes the pilot's invalid_input omission at its sequence position
    /// (the one place that row is produced — see the module note).
    fn run_batches(&mut self, log: &mut JsonlLog<impl Write>) -> Result<(), CampaignError> {
        let params = self.params;
        let mut number: u64 = 0;
        for batch in batch_plan(params.count, params.seed) {
            let request = match batch.source {
                Source::Seed => GeneratorRequest::Seeds { unit: params.unit },
                Source::Random => GeneratorRequest::Generate {
                    unit: params.unit,
                    seed: batch.seed.expect("a generate batch has a seed"),
                    count: batch.count.expect("a generate batch has a count") as usize,
                },
                Source::Submitted => unreachable!("submitted inputs do not draw campaign batches"),
                Source::Fuzz => unreachable!("fuzz inputs do not draw campaign batches"),
            };
            let start = Instant::now();
            // The reply is decoded one level: the refusal and framing checks
            // every worker answer gets, then the raw `samples` array — the
            // view the pilot's json.loads would give.
            let reply: BatchReply = match self.generator.request(&request, BATCH_TIMEOUT) {
                Ok(reply) => reply,
                Err(Failure::Spawn(error)) => {
                    return Err(CampaignError::Spawn {
                        role: params.generator.to_string(),
                        source: error,
                    });
                }
                Err(Failure::Incident(incident)) => {
                    // A transport incident: one entry with its own reason,
                    // the batch does not exist, and the generator is stopped
                    // like the pilot closes its endpoint.
                    self.generator.stop();
                    let reason =
                        Incident::from_worker(params.generator, &incident, WorkerAnswer::Run)
                            .reason()
                            .to_string();
                    self.sample_batch_incident(&batch, &reason);
                    self.push_batch_entry(&batch, 0, start.elapsed());
                    continue;
                }
            };
            // The pilot's shape check runs on the raw text: `samples` must
            // be present and a list (its text starts with `[`), and a
            // generate batch must be of the requested length. Anything else
            // is invalid_sample_batch; none of the batch exists. Each item
            // is split so that it keeps its raw text.
            let items = reply.split_items().filter(|items: &Vec<_>| {
                batch
                    .count
                    .is_none_or(|count| items.len() == count as usize)
            });
            let Some(items) = items else {
                self.generator.stop();
                self.sample_batch_incident(&batch, "invalid_sample_batch");
                self.push_batch_entry(&batch, 0, start.elapsed());
                continue;
            };
            self.push_batch_entry(&batch, items.len(), start.elapsed());
            let row_batch = match batch.source {
                Source::Seed => Batch::Seed,
                Source::Random => Batch::Number(batch.id as u64),
                Source::Submitted => unreachable!("submitted inputs do not draw campaign batches"),
                Source::Fuzz => unreachable!("fuzz inputs do not draw campaign batches"),
            };
            for raw_sample in items {
                let header = {
                    number += 1;
                    RowHeader {
                        id: number,
                        source: batch.source,
                        batch: row_batch,
                    }
                };
                let row = match serde_json::from_str::<Value>(raw_sample.get()) {
                    Ok(value) => {
                        if let Value::Record(fields) = &value {
                            for (name, atom) in fields.iter() {
                                if matches!(atom, Value::None) {
                                    self.none_fields.insert(name.to_string());
                                }
                            }
                        }
                        self.observe(header, &value)?
                    }
                    Err(_) => Row::Omitted(Omitted {
                        id: header.id,
                        source: header.source,
                        batch: header.batch,
                        value: None,
                        original: None,
                        omitted: Omission::from(Omission::INVALID_INPUT),
                        timing_ns: Timings::new(),
                    }),
                };
                log.write_row(&row).map_err(CampaignError::Io)?;
                self.summary.tally(&row);
            }
        }
        Ok(())
    }

    /// The pilot's batch-level generator incident: the generator is stopped,
    /// the incident recorded with the batch's request arguments, and none of
    /// the batch is regenerated or counted.
    fn sample_batch_incident(&mut self, batch: &BatchRequest, reason: &str) {
        let mut entry = serde_json::json!({
            "source": source_name(batch.source),
            "batch": batch.id,
            "reason": reason,
        });
        if let Some(seed) = batch.seed {
            entry["seed"] = serde_json::json!(seed);
        }
        if let Some(count) = batch.count {
            entry["count"] = serde_json::json!(count);
        }
        self.summary.generator_incidents.push(entry);
    }

    /// The pilot's one batch record: its id and source, the request
    /// arguments, how many samples it yielded, and how long the request took.
    fn push_batch_entry(&mut self, batch: &BatchRequest, returned: usize, elapsed: Duration) {
        let mut entry = serde_json::json!({
            "id": batch.id,
            "source": source_name(batch.source),
            "returned": returned,
            "generator_ns": elapsed.as_nanos() as u64,
        });
        if let Some(seed) = batch.seed {
            entry["seed"] = serde_json::json!(seed);
        }
        if let Some(count) = batch.count {
            entry["count"] = serde_json::json!(count);
        }
        self.summary.batches.push(entry);
    }

    /// The pilot's reduction pass: for every finding class, the smallest
    /// row decides. `covered_setup_rejection` has no public output to
    /// reduce; everything else shrinks through the real workers.
    fn reduce_all(&mut self) -> Result<(), CampaignError> {
        let mut findings = std::mem::take(&mut self.summary.findings);
        for (class, entry) in findings.iter_mut() {
            self.reduce_one(class, entry)?;
        }
        self.summary.findings = findings;
        Ok(())
    }

    fn reduce_one(&mut self, _class: &str, entry: &mut FindingEntry) -> Result<(), CampaignError> {
        let Some((_, row)) = &entry.smallest else {
            return Ok(());
        };
        let id = row.id;
        let value = row.value.clone();
        let signature = (row.classification.finding_class.clone(), row.q.clone());
        let is_setup_rejection = row.classification.verdict == Verdict::CoveredSetupRejection;
        let setup_witness =
            is_setup_rejection.then(|| serde_json::to_value(row).expect("a row serializes"));
        entry.smallest_observed_id = Some(id);
        if let Some(witness) = setup_witness {
            // The original refused the input at setup: no public output
            // exists whose reduction could mean anything.
            entry.reduction = Some(serde_json::json!({
                "status": "not_a_public_output",
                "witness": witness,
            }));
            return Ok(());
        }
        if self.observer.is_quarantined(&value) {
            entry.reduction = Some(serde_json::json!({
                "status": "quarantined",
                "attempts": 0,
            }));
            return Ok(());
        }
        let params = self.params;
        let restrictions = self.recorded_restrictions();
        let ids: BTreeSet<String> = restrictions.iter().map(|(id, _)| id.clone()).collect();
        // The pilot's holds(): a check naming the wrong restrictions is the
        // generator's incident, quarantining the original.
        let check = GeneratorRequest::Check {
            unit: params.unit,
            value: &value,
        };
        let bits: Holds = match self.generator.request(&check, params.input_timeout) {
            Ok(holds) => holds,
            Err(Failure::Spawn(error)) => {
                return Err(CampaignError::Spawn {
                    role: params.generator.to_string(),
                    source: error,
                });
            }
            Err(Failure::Incident(incident)) => {
                let incident =
                    Incident::from_worker(params.generator, &incident, WorkerAnswer::Run);
                return {
                    self.infrastructure_reduction(entry, &value, incident);
                    Ok(())
                };
            }
        };
        let named: BTreeSet<String> = bits.holds.keys().cloned().collect();
        if named != ids {
            let incident = Incident::failure(params.generator, "invalid_restriction_check");
            return {
                self.infrastructure_reduction(entry, &value, incident);
                Ok(())
            };
        }
        let original_bits = bits.holds.clone();
        for (id, kind) in &restrictions {
            if matches!(kind, RestrictionKind::Documented | RestrictionKind::Budget)
                && !original_bits.get(id).copied().unwrap_or(false)
            {
                entry.reduction = Some(serde_json::json!({
                    "status": "outside_restrictions",
                    "attempts": 0,
                    "restrictions": original_bits,
                }));
                return Ok(());
            }
        }
        let field_names: Vec<String> = match &value {
            Value::Record(record_fields) => record_fields
                .iter()
                .map(|(name, _)| name.to_string())
                .collect(),
            _ => Vec::new(),
        };
        let fields: Vec<&str> = field_names.iter().map(String::as_str).collect();
        let optional: Vec<&str> = field_names
            .iter()
            .filter(|name| self.none_fields.contains(*name))
            .map(String::as_str)
            .collect();
        let mut shrinker =
            Shrinker::new(value, &fields, &optional).expect("the fields are the record's own");
        let mut incidents = Vec::new();
        let mut accepted: Option<(Value, Observation)> = None;
        // The pilot counts an attempt only from the point its workers see a
        // candidate (its try_atom returns before `attempts += 1` for a
        // gated candidate), so the reported count is kept here; the
        // shrinker's own count stays internal.
        let mut attempts = 0u64;
        loop {
            let Some(candidate) = shrinker.next_candidate() else {
                break;
            };
            // The input-gate half of the pilot's candidate gate is not
            // ported; the quarantine half stays (module note).
            if self.observer.is_quarantined(candidate) {
                shrinker.reject();
                continue;
            }
            attempts += 1;
            match self.predicate(candidate, &signature, &ids, &original_bits) {
                Predicate::Keep(observation) => {
                    accepted = Some((candidate.clone(), observation));
                    shrinker.accept();
                }
                Predicate::Reject => shrinker.reject(),
                Predicate::Incident(incident) => {
                    self.observer.quarantine(candidate);
                    incidents.push(incident);
                    shrinker.incident();
                }
                Predicate::Fatal(error) => return Err(error),
            }
        }
        let (status, witness) = match shrinker.outcome() {
            Some(Outcome::Reduced { witness, .. }) => ("reduced", witness),
            Some(Outcome::Interrupted { witness_so_far, .. }) => ("interrupted", witness_so_far),
            None => unreachable!("the shrink loop ended without an outcome"),
        };
        // The witness is the last kept candidate, or the original. A kept
        // candidate's observation has none of the row's own metadata, while
        // the pilot's `best` starts as the original row and is returned
        // untouched when nothing is kept — id, source and batch included.
        let witness_json = match accepted {
            Some((accepted_value, observation)) => {
                debug_assert_eq!(accepted_value, witness);
                observation.to_value()
            }
            None => serde_json::to_value(row).expect("a row serializes"),
        };
        entry.reduction = Some(serde_json::json!({
            "status": status,
            "attempts": attempts,
            "witness": witness_json,
            "restrictions": original_bits,
            "incidents": incidents,
        }));
        Ok(())
    }

    /// The unit-applicable restrictions as recorded from `describe`.
    fn recorded_restrictions(&self) -> Vec<(String, RestrictionKind)> {
        let recorded = self.summary.restrictions.as_deref().unwrap_or(&[]);
        recorded
            .iter()
            .filter_map(|r| {
                let id = r.get("id")?.as_str()?.to_string();
                let kind = match r.get("kind")?.as_str()? {
                    "checked" => RestrictionKind::Checked,
                    "documented" => RestrictionKind::Documented,
                    "budget" => RestrictionKind::Budget,
                    _ => return None,
                };
                Some((id, kind))
            })
            .collect()
    }

    /// A generator failure on the original's check: the pilot's
    /// `infrastructure` status, with the original quarantined and the
    /// generator stopped.
    fn infrastructure_reduction(
        &mut self,
        entry: &mut FindingEntry,
        value: &Value,
        incident: Incident,
    ) {
        self.observer.quarantine(value);
        self.generator.stop();
        entry.reduction = Some(serde_json::json!({
            "status": "infrastructure",
            "attempts": 0,
            "incidents": [incident_value(incident)],
        }));
    }

    /// The pilot's `try_atom`, in its order: the generator's `check` with an
    /// exact key set and equal bits, then both sides, then `check_q` where
    /// neither rejected, then `classify`. Kept only when the finding class
    /// and the q answer are unchanged.
    fn predicate(
        &mut self,
        value: &Value,
        signature: &(Option<String>, Option<QAnswer>),
        ids: &BTreeSet<String>,
        original_bits: &BTreeMap<String, bool>,
    ) -> Predicate {
        let params = self.params;
        // The pilot's holds() takes the input timeout fresh, and its
        // observe() starts a new deadline afterwards; the generator's check
        // is never timed, so it gets scratch timings here.
        let scratch = &mut Vec::new();
        let check = GeneratorRequest::Check {
            unit: params.unit,
            value,
        };
        let holds: Holds = match call(
            self.generator,
            check,
            "check",
            params.generator,
            WorkerAnswer::Run,
            &mut (Instant::now() + params.input_timeout),
            scratch,
        ) {
            Ok(holds) => holds,
            Err(CallFailure::Spawn(error)) => {
                return Predicate::Fatal(CampaignError::Spawn {
                    role: params.generator.to_string(),
                    source: error,
                });
            }
            Err(CallFailure::Incident(incident)) => {
                return Predicate::Incident(incident_value(incident));
            }
        };
        let named: BTreeSet<String> = holds.holds.keys().cloned().collect();
        if &named != ids {
            // Not an answer but the pilot's incident: the endpoint closes
            // (the next request starts a fresh process) and the whole
            // shrink aborts.
            self.generator.stop();
            return Predicate::Incident(serde_json::json!({
                "role": params.generator,
                "reason": "invalid_restriction_check",
            }));
        }
        if &holds.holds != original_bits {
            return Predicate::Reject;
        }
        // The observation itself is the shared one; only what its outcome
        // means for the candidate differs from the runner's row: a budget
        // or precondition rejection omits the row and carries no finding
        // class, so the candidate is simply not kept.
        match self.observer.observe_value(value) {
            Observed::Classified(observation) => {
                if observation.classification.finding_class == signature.0
                    && observation.q == signature.1
                {
                    Predicate::Keep(observation)
                } else {
                    Predicate::Reject
                }
            }
            Observed::DriverOmitted { .. } => Predicate::Reject,
            Observed::Incident { incident, .. } => Predicate::Incident(incident_value(incident)),
            Observed::Spawn { role, source } => Predicate::Fatal(CampaignError::Spawn {
                role: role.to_string(),
                source,
            }),
        }
    }
}

/// Queries the generator's `describe` op for restrictions and metadata, or
/// records one generator incident and runs no inputs. Extracted from the
/// campaign so `diffo-fuzz` records the same summary facts before it runs.
pub fn describe_generator(
    params: &RunParams,
    generator: &mut Worker,
    summary: &mut Summary,
) -> Result<(), CampaignError> {
    let request = GeneratorRequest::Describe { unit: params.unit };
    let scratch = &mut Vec::new();
    let raw: serde_json::Value = match call(
        generator,
        request,
        "describe",
        params.generator,
        WorkerAnswer::Run,
        &mut (Instant::now() + BATCH_TIMEOUT),
        scratch,
    ) {
        Ok(raw) => raw,
        Err(CallFailure::Spawn(error)) => {
            return Err(CampaignError::Spawn {
                role: params.generator.to_string(),
                source: error,
            });
        }
        Err(CallFailure::Incident(incident)) => {
            summary.generator_incidents.push(serde_json::json!({
                "op": "describe",
                "reason": incident.reason(),
            }));
            return Ok(());
        }
    };
    let described: Description = match Description::decode(&raw) {
        Ok(described) => described,
        // A shape the pilot's dict would tolerate but our strict
        // decode refuses is still one invalid description.
        Err(_) => {
            summary.generator_incidents.push(serde_json::json!({
                "op": "describe",
                "reason": "invalid_description",
            }));
            return Ok(());
        }
    };
    let unit = params.unit;
    let applicable: Vec<&Restriction> = described
        .restrictions
        .iter()
        .filter(|r| r.applies_to(unit))
        .collect();
    let restrictions = applicable.iter().map(|r| restriction_json(r)).collect();
    summary.describe_succeeded(
        restrictions,
        serde_json::to_value(&described.other).expect("metadata serializes"),
        serde_json::to_value(params.policy).expect("a policy serializes"),
    );
    Ok(())
}

/// Runs one campaign and returns its summary. Writes one pilot-shaped JSONL
/// row per input through `log` as they are observed.
pub fn run_campaign(
    params: &RunParams,
    original: &mut Worker,
    lean: &mut Worker,
    generator: &mut Worker,
    log: &mut JsonlLog<impl Write>,
) -> Result<Summary, CampaignError> {
    let summary = Summary::new(
        params.unit,
        params.theorem,
        params.generator,
        params.count,
        params.seed,
        params.input_timeout.as_secs_f64(),
        params.original_commit,
        params.lean_commit,
    );
    let mut campaign = Campaign {
        params,
        summary,
        observer: Observer::new(
            params.theorem,
            params.unit,
            params.policy,
            params.input_timeout,
            original,
            lean,
        ),
        none_fields: BTreeSet::new(),
        generator,
    };
    let start = Instant::now();
    campaign.describe()?;
    if campaign.summary.restrictions.is_some() {
        campaign.run_batches(log)?;
        campaign.reduce_all()?;
    }
    campaign.summary.elapsed_ns = start.elapsed().as_nanos() as u64;
    Ok(campaign.summary)
}

fn timings_into(timings: Vec<(String, u64)>) -> Timings {
    timings
        .into_iter()
        .fold(Timings::new(), |t, (label, ns)| t.record(&label, ns))
}

fn source_name(source: Source) -> &'static str {
    match source {
        Source::Seed => "seed",
        Source::Random => "random",
        Source::Submitted => "submitted",
        Source::Fuzz => "fuzz",
    }
}

/// A restriction as the generator sent it: the pilot keeps the generator's
/// own objects in the summary.
fn restriction_json(restriction: &Restriction) -> serde_json::Value {
    let mut object = serde_json::Map::new();
    object.insert("id".into(), serde_json::json!(restriction.id));
    object.insert(
        "kind".into(),
        serde_json::json!(match restriction.kind {
            RestrictionKind::Checked => "checked",
            RestrictionKind::Documented => "documented",
            RestrictionKind::Budget => "budget",
        }),
    );
    object.insert("source".into(), serde_json::json!(restriction.source));
    if let Some(quote) = &restriction.quote {
        object.insert("quote".into(), serde_json::json!(quote));
    }
    if let Some(units) = &restriction.units {
        object.insert("units".into(), serde_json::json!(units));
    }
    serde_json::Value::Object(object)
}

/// The pilot names an incident by role and reason in every structure that
/// carries one.
fn incident_value(incident: Incident) -> serde_json::Value {
    serde_json::to_value(incident).expect("an incident serializes")
}

impl ClassifyError {
    /// The side the error names, when it names one.
    fn role(&self) -> Option<Role> {
        match self {
            ClassifyError::UnexpectedAnswer { role, .. } => Some(*role),
            ClassifyError::UnexpectedQReply => Some(Role::Lean),
            ClassifyError::Omitted | ClassifyError::QOutsideAcceptedCell => None,
        }
    }
}
