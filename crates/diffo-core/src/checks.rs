//! The adapter checks, the restriction confirmation, and `submit`: what
//! `diffo check-adapter`, `diffo check-restrictions`, and `diffo submit`
//! drive, with the workers injected so tests can use fake ones.
//!
//! # The four adapter checks
//!
//! 1. **Codec.** Every value in the echo battery is sent as
//!    `{"op": "echo", "value": …}` to each side, and the reply must be
//!    `{"ok": …}` with the same tagged value. `echo` is codec-only: both of
//!    the target's workers speak it, and this check
//!    needs no semantics. A side that refuses `echo` fails the check — that
//!    side's remaining codec evidence is check 2's repeated runs.
//! 2. **Determinism.** Each battery input is sent to each side three
//!    times: once in order, once in reverse order on the same process, and
//!    once in order on a fresh process. All three answers must be
//!    byte-equal. The battery is the cited fixtures followed by the
//!    uncited `probes` (`unit`, `theorem`, `value`). Their values are also
//!    appended to check 1's echo battery. If there are no run inputs, the
//!    echo battery stands in. Check 3 uses only the cited fixtures.
//! 3. **Upstream examples.** Each fixture cites a test of the original
//!    project (`source`, `quote`): the cited line must appear in the pinned
//!    checkout exactly as quoted, and each side's run answer must reproduce
//!    the cited assertion's expected output. Error fixtures compare only
//!    the exception class before `": "`, as `assertRaises` does;
//!    `as_sequence` fixtures compare a prefix of the materialized range,
//!    never a whole enormous one (a zero-step reply is a plain mismatch —
//!    it names no range); `path` fixtures project tuple entries. The
//!    citations must be verifiable: without the checkout or the test root
//!    the check fails, never passes. Both sides' answers are check 2's
//!    first-pass replies: check 2 establishes on both sides that a fresh
//!    process answers the same.
//! 4. **Mutants.** A fixed list of rewrites is planted one at a time in the
//!    adapter's Lean source (the original text is written back by a drop
//!    guard, and every restore is verified against the saved bytes before
//!    anything is rebuilt), the adapter is rebuilt with the manifest's
//!    `adapter_build` command, the battery is re-run on the adapter, and at
//!    least one answer must differ byte for byte from the unmutated
//!    baseline — a mutant the battery answers identically is a failure, a
//!    worker that crashes or hangs during the battery is an infrastructure
//!    failure recorded with the mutant (never counted as detection), and a
//!    rewrite that occurs nowhere in the source is recorded as skipped.
//!    The default list below targets `DiffoAdapter.lean`: arithmetic
//!    division and `r.start`/`r.stop` comparisons occur only inside
//!    `check_q` (which the run battery never sends), so the three rewrites
//!    are comparisons and a constant that the adapter's *run* path really
//!    evaluates. Without an adapter source, without a build command, or
//!    when no rewrite applies, check 4 reports skipped. After the last
//!    mutant the original text is rebuilt and the rebuild must succeed.
//!    A target can replace that list with `<target>/planted-errors.json`:
//!    `{"required": 0.95, "errors": [{"name": "...", "file": "...",
//!    "find": "...", "replace": "..."}]}`. Paths are relative to the
//!    manifest's Lean directory. A pattern must occur exactly once;
//!    absent or repeated patterns and errors that do not build are
//!    skipped. A worker failure counts as not detected. The check
//!    requires at least one counted error and at least
//!    `ceil(required × counted)` detections.
//!
//! # Restriction confirmation and `submit`
//!
//! `check-restrictions` asks the generator for one witness per checked
//! restriction ([`GeneratorRequest::Violate`]), runs the *driver* on it,
//! and confirms the restriction when the driver's answer shows the
//! restriction firing: a driver error confirms it outright; an accepted
//! answer confirms it only when the restriction's own cited quote appears
//! in the answer's text, which is how a driver that folds an enforced error
//! into its value channel (target A's `search` unit) still bears witness —
//! the pilot's `_a3_observe` probes `r.index` directly, and the driver
//! returns that error as a value. A setup rejection confirms too: the
//! original refusing a witness that breaks only this restriction is the
//! same enforcement the pilot's probe saw when it called the constructor
//! directly. Only a budget rejection confirms nothing, and a worker failure
//! is an infrastructure failure, never a semantic answer. Documented
//! restrictions are confirmed by finding their quote at or after the cited
//! `path:anchor` anchor — a definition or substring the file must contain —
//! in the original's checkout; a citation without an anchor fails rather
//! than degrading to a whole-file search. Budget restrictions are our own
//! limits and are not tested.
//!
//! `submit` runs one proposed value through the same machinery a campaign
//! row goes through ([`crate::campaign::observe_input`], the one
//! implementation of observation), with the generator's `check` reply
//! standing in for the pilot's input gate: a failed budget omits the value
//! exactly as the pilot's gate would have, naming it the pilot's way.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use serde::Deserialize;

use crate::campaign::{Observed, observe_input};
use crate::classify::{self, Role};
use crate::config::Policy;
use crate::message::{
    Answer, DescribeError, Description, GeneratorRequest, Holds, Request, Restriction,
    RestrictionKind, Samples,
};
use crate::process::{Failure, Worker};
use crate::record::{
    Batch, Incident, IncidentRow, Omission, Omitted, Source, Timings, WorkerAnswer,
    budget_exclusions, to_pilot_line,
};
use crate::value::Value;

/// The adapter's source file, relative to the manifest's Lean directory —
/// the Lean adapter writer's file, as `docs/system-design.md` names it.
pub const ADAPTER_SOURCE_FILE: &str = "DiffoAdapter.lean";

/// The planted errors a target may supply, relative to the target directory.
pub const PLANTED_ERRORS_FILE: &str = "planted-errors.json";

/// The fixture file a target may author, relative to the target directory.
pub const ADAPTER_FIXTURES_FILE: &str = "adapter-fixtures.json";

/// How long one `adapter_build` may take. A fresh Lean build of an adapter
/// over a large port can take minutes; the incremental mutant rebuilds are
/// far shorter.
pub const BUILD_TIMEOUT: Duration = Duration::from_secs(900);

/// Default echo battery for check 1, extended with any fixture and probe
/// inputs from the target's fixture file (unless the fixture file supplies
/// its own `"echo"` battery).
fn default_echo() -> Vec<Value> {
    let wire: Vec<serde_json::Value> = serde_json::from_str(
        r#"[
            {"none": null},
            {"bool": false},
            {"bool": true},
            {"int": "0"},
            {"int": "-170141183460469231731687303715884105728"},
            {"int": "115792089237316195423570985008687907853269984665640564039457584007913129639937"},
            {"str": "héllo\n\"\\"},
            {"tuple": []},
            {"record": {}},
            {"record": {"mixed": {"tuple": [
                {"none": null}, {"bool": false},
                {"record": {"nested": {"tuple": [{"str": "雪"}, {"int": "-1"}]}}}
            ]}}}
        ]"#,
    )
    .expect("the default echo battery is well formed");
    wire.into_iter()
        .map(|wire| serde_json::from_value(wire).expect("the default echo battery decodes"))
        .collect()
}

/// The target-A mutant list: `(name, find, replace)`, applied in order, one
/// mutant per rewrite that occurs in the adapter source. Documented
/// target-specific defaults, used only without `planted-errors.json`.
const ADAPTER_MUTATIONS: &[(&str, &str, &str)] = &[
    // `wf` is the adapter's well-formedness gate on the original's range:
    // flipped, every nonzero step is rejected instead of covered.
    (
        "comparison flip in wf",
        "decide (r.step ≠ 0 ∧",
        "decide (r.step = 0 ∧",
    ),
    // `admitted`'s slice gate: flipped, only zero-step slices are admitted.
    (
        "comparison flip in admitted",
        "s.step != some 0",
        "s.step == some 0",
    ),
    // `lengthWitness`, the executable length the adapter runs on: off by
    // one, it disagrees with every length-bearing answer.
    (
        "constant change in lengthWitness",
        "computeRangeLengthSlow r.start r.stop r.step",
        "computeRangeLengthSlow r.start r.stop r.step + 1",
    ),
];

/// How a check came out. `Skip` is a decided result: the check's evidence
/// does not exist for this target, and the detail says what is missing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CheckVerdict {
    Pass,
    Skip,
    Fail,
}

impl CheckVerdict {
    pub fn as_str(&self) -> &'static str {
        match self {
            CheckVerdict::Pass => "PASS",
            CheckVerdict::Skip => "SKIP",
            CheckVerdict::Fail => "FAIL",
        }
    }
}

/// One check's verdict and the evidence its line names.
#[derive(Clone, Debug)]
pub struct CheckOutcome {
    pub name: String,
    pub verdict: CheckVerdict,
    pub detail: String,
}

impl CheckOutcome {
    fn new(name: &str, verdict: CheckVerdict, detail: impl Into<String>) -> CheckOutcome {
        CheckOutcome {
            name: name.to_string(),
            verdict,
            detail: detail.into(),
        }
    }
}

/// A failure that is not a result about the adapter: a worker or build
/// command that could not start. This is a configuration error and stops
/// the command.
#[derive(Debug)]
pub enum ChecksError {
    Spawn {
        role: String,
        source: std::io::Error,
    },
}

impl std::fmt::Display for ChecksError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        let ChecksError::Spawn { role, source } = self;
        write!(f, "could not start the {role}: {source}")
    }
}

impl std::error::Error for ChecksError {}

// ---------------------------------------------------------------------------
// The fixture file
// ---------------------------------------------------------------------------

/// One upstream example, ported from the pilot's `Example`.
/// Plain JSON arrays in `expect` denote tuples; lists use the wire's
/// `{"list": [tagged values...]}` notation so the two remain distinct.
#[derive(Clone, Debug)]
pub struct Fixture {
    pub unit: String,
    pub theorem: String,
    pub value: Value,
    pub source: String,
    pub quote: String,
    expect: Value,
    pub path: Vec<usize>,
    pub error: bool,
    pub as_sequence: bool,
}

/// The fixture file's contents: the echo battery of check 1, the run inputs
/// for checks 2 and 4, and the cited examples for check 3.
#[derive(Clone, Debug)]
pub struct AdapterFixtures {
    pub echo: Vec<Value>,
    pub fixtures: Vec<Fixture>,
    /// Where a fixture's `source` file lives, relative to the original's
    /// checkout (`Lib/test` for target A). Without it check 3 cannot verify
    /// the citations and fails.
    pub test_root: Option<String>,
    /// Run inputs without a citation: appended after the fixtures to the
    /// battery of checks 2 and 4, and their values to check 1's echo
    /// battery. Check 3 never sees them.
    pub probes: Vec<RunProbe>,
}

/// One uncited run input from the fixture file's `probes`.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RunProbe {
    pub unit: String,
    pub theorem: String,
    pub value: Value,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureFile {
    #[serde(default)]
    test_root: Option<String>,
    #[serde(default)]
    echo: Option<Vec<Value>>,
    #[serde(default)]
    fixtures: Option<Vec<FixtureEntry>>,
    #[serde(default)]
    probes: Option<Vec<RunProbe>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FixtureEntry {
    unit: String,
    theorem: String,
    value: Value,
    source: String,
    quote: String,
    expect: serde_json::Value,
    #[serde(default)]
    path: Vec<usize>,
    #[serde(default)]
    error: bool,
    #[serde(default)]
    as_sequence: bool,
}

impl AdapterFixtures {
    /// Reads `<target dir>/adapter-fixtures.json`. `Ok(None)` when the file
    /// is absent — checks 1, 2 and 4 still run, check 3 reports skipped.
    pub fn load(target_dir: &Path) -> Result<Option<AdapterFixtures>, String> {
        let path = target_dir.join(ADAPTER_FIXTURES_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("could not read {}: {error}", path.display())),
        };
        let file: FixtureFile = serde_json::from_str(&text)
            .map_err(|error| format!("{} does not decode: {error}", path.display()))?;
        let fixtures = file
            .fixtures
            .unwrap_or_default()
            .into_iter()
            .map(|entry| {
                let expect = decode_expect(entry.expect).map_err(|error| {
                    format!("fixture {} ({}): {error}", entry.source, entry.unit)
                })?;
                if entry.error && entry.as_sequence {
                    return Err(format!(
                        "fixture {} ({}): error and as_sequence cannot combine",
                        entry.source, entry.unit
                    ));
                }
                if entry.error && !matches!(&expect, Value::Str(_)) {
                    return Err(format!(
                        "fixture {} ({}): an error fixture's expect is the exception class",
                        entry.source, entry.unit
                    ));
                }
                if entry.as_sequence && !matches!(&expect, Value::Tuple(_)) {
                    return Err(format!(
                        "fixture {} ({}): an as_sequence fixture's expect is a list of integers",
                        entry.source, entry.unit
                    ));
                }
                Ok(Fixture {
                    unit: entry.unit,
                    theorem: entry.theorem,
                    value: entry.value,
                    source: entry.source,
                    quote: entry.quote,
                    expect,
                    path: entry.path,
                    error: entry.error,
                    as_sequence: entry.as_sequence,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Some(AdapterFixtures {
            echo: file.echo.unwrap_or_else(default_echo),
            fixtures,
            test_root: file.test_root,
            probes: file.probes.unwrap_or_default(),
        }))
    }
}

/// One planted error a target supplies: `find` is replaced by `replace` in
/// `file`, a path relative to the manifest's Lean directory.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlantedError {
    pub name: String,
    pub file: String,
    pub find: String,
    pub replace: String,
}

/// The target's `planted-errors.json`: check 4 plants these instead of the
/// built-in rewrites of `DiffoAdapter.lean`, and passes when at least
/// `ceil(required × counted)` of the counted errors are detected.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlantedErrors {
    pub required: f64,
    pub errors: Vec<PlantedError>,
}

impl PlantedErrors {
    /// Reads `<target dir>/planted-errors.json`. `Ok(None)` when the file is
    /// absent: check 4 then uses the built-in rewrites.
    pub fn load(target_dir: &Path) -> Result<Option<PlantedErrors>, String> {
        let path = target_dir.join(PLANTED_ERRORS_FILE);
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(format!("could not read {}: {error}", path.display())),
        };
        let file: PlantedErrors = serde_json::from_str(&text)
            .map_err(|error| format!("{} does not decode: {error}", path.display()))?;
        if !(0.0..=1.0).contains(&file.required) {
            return Err(format!(
                "{}: required must lie in [0, 1], found {}",
                path.display(),
                file.required
            ));
        }
        Ok(Some(file))
    }
}

/// Decode the pilot's plain expectations or an explicit tagged list once at load time.
fn decode_expect(value: serde_json::Value) -> Result<Value, String> {
    match value {
        serde_json::Value::Null => Ok(Value::None),
        serde_json::Value::Bool(bit) => Ok(Value::Bool(bit)),
        serde_json::Value::String(text) => Ok(Value::Str(text)),
        serde_json::Value::Number(number) => number
            .to_string()
            .parse::<i128>()
            .map(|n| Value::Int(n.into()))
            .map_err(|_| "a JSON number in expect must be an integer".into()),
        serde_json::Value::Array(items) => items
            .into_iter()
            .map(|item| match item {
                serde_json::Value::Number(_)
                | serde_json::Value::Bool(_)
                | serde_json::Value::String(_) => decode_expect(item),
                _ => Err("an expect array holds integers, strings and booleans".into()),
            })
            .collect::<Result<_, _>>()
            .map(Value::Tuple),
        serde_json::Value::Object(_) => {
            let tagged: Value = serde_json::from_value(value).map_err(|e| e.to_string())?;
            if matches!(&tagged, Value::List(_)) && classify::is_tagged(&tagged) {
                Ok(tagged)
            } else {
                Err("an object in expect must be a tagged list of supported output values".into())
            }
        }
    }
}

// ---------------------------------------------------------------------------
// The probes both batteries are made of
// ---------------------------------------------------------------------------

enum Probe {
    /// `{"op": "echo", "value": …}`, answered with `{"ok": …}`.
    Echo(Value),
    /// A run request, answered with an [`Answer`].
    Run { theorem: String, value: Value },
}

impl Probe {
    fn from_fixture(fixture: &Fixture) -> Probe {
        Probe::Run {
            theorem: fixture.theorem.clone(),
            value: fixture.value.clone(),
        }
    }
}

/// One side's answer to a probe, compared byte-equally through the pilot's
/// row encoding.
#[derive(Clone, Debug)]
enum Reply {
    Echo(serde_json::Value),
    Run(Answer),
}

impl Reply {
    fn line(&self) -> String {
        match self {
            Reply::Echo(value) => value.to_string(),
            Reply::Run(answer) => to_pilot_line(answer),
        }
    }
}

fn send(worker: &mut Worker, probe: &Probe, timeout: Duration) -> Result<Reply, Failure> {
    match probe {
        Probe::Echo(value) => {
            let request = serde_json::json!({"op": "echo", "value": value});
            let reply: serde_json::Value = worker.request(&request, timeout)?;
            Ok(Reply::Echo(reply))
        }
        Probe::Run { theorem, value } => {
            let request = Request::Run { theorem, value };
            let reply: Answer = worker.request(&request, timeout)?;
            Ok(Reply::Run(reply))
        }
    }
}

/// One request, with the two failures separated the way the exit codes are:
/// a worker that cannot start is configuration (`Err`), a worker that fails
/// to answer is evidence (inner `Err`).
fn ask(
    worker: &mut Worker,
    probe: &Probe,
    role: &str,
    label: &str,
    timeout: Duration,
) -> Result<Result<Reply, String>, ChecksError> {
    match send(worker, probe, timeout) {
        Ok(reply) => Ok(Ok(reply)),
        Err(Failure::Spawn(source)) => Err(ChecksError::Spawn {
            role: role.to_string(),
            source,
        }),
        Err(Failure::Incident(incident)) => Ok(Err(format!("{role} {label}: {incident}"))),
    }
}

// ---------------------------------------------------------------------------
// `check-adapter`
// ---------------------------------------------------------------------------

/// The fixed facts an adapter check runs under.
pub struct AdapterChecks<'a> {
    /// The fixture file's contents, when the target authored one.
    pub fixtures: Option<AdapterFixtures>,
    /// The original's checkout, for check 3's citations. Without it check 3
    /// cannot verify the citations and fails.
    pub original_checkout: Option<PathBuf>,
    /// The adapter's Lean source, for check 4's mutants. Without it, check 4
    /// reports skipped.
    pub adapter_source: Option<PathBuf>,
    /// Where `adapter_build` runs: the manifest's Lean directory.
    pub lean_cwd: PathBuf,
    /// The manifest's `adapter_build` command line. Without it, check 4
    /// reports skipped.
    pub adapter_build: Option<Vec<String>>,
    /// The target's `planted-errors.json`, when it supplies one: check 4
    /// then plants these instead of the built-in rewrites.
    pub planted_errors: Option<PlantedErrors>,
    /// Per request, as the campaign's input timeout.
    pub timeout: Duration,
    pub original: &'a mut Worker,
    pub lean: &'a mut Worker,
}

/// Runs the four checks in order, appending their verdicts. A worker or
/// build command that cannot start is [`ChecksError::Spawn`]; everything
/// else is evidence, and the verdicts decided before the failure stay in
/// `outcomes`.
pub fn check_adapter(
    checks: AdapterChecks,
    outcomes: &mut Vec<CheckOutcome>,
) -> Result<(), ChecksError> {
    let AdapterChecks {
        fixtures,
        original_checkout,
        adapter_source,
        lean_cwd,
        adapter_build,
        planted_errors,
        timeout,
        original,
        lean,
    } = checks;

    // Check 1: the echo battery, on each side. The battery is the file's,
    // or the pilot's, extended by every fixture's and probe's input — 25
    // values per adapter for target A, the pilot's count.
    let echo_battery = match &fixtures {
        Some(fixtures) => {
            let mut battery = fixtures.echo.clone();
            battery.extend(fixtures.fixtures.iter().map(|f| f.value.clone()));
            battery.extend(fixtures.probes.iter().map(|p| p.value.clone()));
            battery
        }
        None => default_echo(),
    };
    outcomes.push(codec_outcome(&echo_battery, original, lean, timeout)?);

    // Checks 2, 3 and 4 share one battery of run probes: the fixtures',
    // then the uncited probes, when any exist; otherwise the echo battery
    // stands in. Check 3 reads only the first `fixtures.len()` replies.
    let run_probes: Vec<Probe> = match &fixtures {
        Some(fixtures) if !fixtures.fixtures.is_empty() || !fixtures.probes.is_empty() => fixtures
            .fixtures
            .iter()
            .map(Probe::from_fixture)
            .chain(fixtures.probes.iter().map(|p| Probe::Run {
                theorem: p.theorem.clone(),
                value: p.value.clone(),
            }))
            .collect(),
        _ => echo_battery
            .iter()
            .map(|v| Probe::Echo(v.clone()))
            .collect(),
    };
    let fixtures_run = fixtures
        .as_ref()
        .is_some_and(|f| !f.fixtures.is_empty() || !f.probes.is_empty());
    let (determinism, baselines) =
        determinism_outcome(&run_probes, fixtures_run, original, lean, timeout)?;
    outcomes.push(determinism);

    // Check 3: the citations and the expected outputs, from pass 1.
    outcomes.push(examples_outcome(
        fixtures.as_ref(),
        original_checkout.as_deref(),
        &baselines,
    ));

    // Check 4: the mutants, against the adapter's unmutated baseline: the
    // target's own planted errors when it supplies them, otherwise the
    // built-in rewrites of the adapter source.
    outcomes.push(match &planted_errors {
        Some(planted) => planted_outcome(
            planted,
            adapter_build.as_deref(),
            &lean_cwd,
            &run_probes,
            &baselines,
            lean,
            timeout,
        )?,
        None => mutants_outcome(
            adapter_source.as_deref(),
            adapter_build.as_deref(),
            &lean_cwd,
            &run_probes,
            &baselines,
            lean,
            timeout,
        )?,
    });
    Ok(())
}

/// Check 1 on both sides: every echo reply must carry the value back.
fn codec_outcome(
    battery: &[Value],
    original: &mut Worker,
    lean: &mut Worker,
    timeout: Duration,
) -> Result<CheckOutcome, ChecksError> {
    for (role, worker) in [("driver", original), ("lean", lean)] {
        for (index, value) in battery.iter().enumerate() {
            let label = format!("echo {}", battery_wire_name(index, value));
            let reply = match ask(worker, &Probe::Echo(value.clone()), role, &label, timeout)? {
                Ok(reply) => reply,
                Err(why) => {
                    return Ok(CheckOutcome::new("1 codec", CheckVerdict::Fail, why));
                }
            };
            let expected = serde_json::json!({"ok": value});
            let bad = match &reply {
                Reply::Echo(reply) if *reply == expected => None,
                Reply::Echo(reply) => Some(format!("expected {expected}, received {reply}")),
                Reply::Run(_) => Some("replied to echo with a run answer".to_string()),
            };
            if let Some(why) = bad {
                return Ok(CheckOutcome::new(
                    "1 codec",
                    CheckVerdict::Fail,
                    format!("{role} echo {}: {why}", battery_wire_name(index, value)),
                ));
            }
        }
    }
    Ok(CheckOutcome::new(
        "1 codec",
        CheckVerdict::Pass,
        format!("{} round trips per adapter", battery.len()),
    ))
}

/// Names a battery entry in a failure, the way the pilot's `equal` named
/// its label: the wire encoding, cut for one line.
fn battery_wire_name(index: usize, value: &Value) -> String {
    let wire = to_pilot_line(value);
    let cut = wire
        .char_indices()
        .nth(60)
        .map(|(i, _)| i)
        .unwrap_or(wire.len());
    format!("#{} {}", index, &wire[..cut])
}

/// What one side's battery run brought back.
enum BatteryRun {
    /// Pass 1's replies, complete; `diverged` says whether pass 2 (reverse
    /// order, same process) or pass 3 (a fresh process) answered anything
    /// differently.
    Complete { first: Vec<Reply>, diverged: bool },
    /// Pass 1 could not finish: the side failed to answer.
    Broken(String),
}

/// The three determinism passes over one battery. Pass 2 runs the battery
/// in reverse on the same process — the pilot's within-process order test —
/// and pass 3 stops the worker first, so the third pass is a fresh process.
fn run_battery(
    probes: &[Probe],
    worker: &mut Worker,
    role: &str,
    timeout: Duration,
) -> Result<BatteryRun, ChecksError> {
    let mut first = Vec::with_capacity(probes.len());
    for (index, probe) in probes.iter().enumerate() {
        match ask(worker, probe, role, &format!("#{index}"), timeout)? {
            Ok(reply) => first.push(reply),
            Err(why) => return Ok(BatteryRun::Broken(why)),
        }
    }
    let mut diverged = false;
    for (index, probe) in probes.iter().enumerate().rev() {
        match ask(worker, probe, role, &format!("#{index}"), timeout)? {
            Ok(reply) if reply.line() != first[index].line() => diverged = true,
            Ok(_) => {}
            Err(why) => return Ok(BatteryRun::Broken(why)),
        }
        if diverged {
            return Ok(BatteryRun::Complete { first, diverged });
        }
    }
    // A fresh process for the third pass.
    worker.stop();
    for (index, probe) in probes.iter().enumerate() {
        match ask(worker, probe, role, &format!("#{index}"), timeout)? {
            Ok(reply) if reply.line() != first[index].line() => diverged = true,
            Ok(_) => {}
            Err(why) => return Ok(BatteryRun::Broken(why)),
        }
        if diverged {
            return Ok(BatteryRun::Complete { first, diverged });
        }
    }
    Ok(BatteryRun::Complete { first, diverged })
}

/// Both sides' pass-1 replies, the baselines checks 3 and 4 compare
/// against. `complete` is false when a side could not finish pass 1; the
/// later checks then have no baseline and report skipped.
struct SideReplies {
    driver: Vec<Reply>,
    lean: Vec<Reply>,
    complete: bool,
}

/// Check 2 on both sides: three passes over the battery, all byte-equal.
fn determinism_outcome(
    probes: &[Probe],
    fixtures_run: bool,
    original: &mut Worker,
    lean: &mut Worker,
    timeout: Duration,
) -> Result<(CheckOutcome, SideReplies), ChecksError> {
    let driver = run_battery(probes, original, "driver", timeout)?;
    let lean_run = run_battery(probes, lean, "lean", timeout)?;
    let what = if fixtures_run {
        "run inputs"
    } else {
        "echo battery (no fixture run inputs)"
    };
    let broken = |side, why: String| {
        (
            CheckOutcome::new(
                "2 determinism",
                CheckVerdict::Fail,
                format!("the battery could not run: {side} {why}"),
            ),
            SideReplies {
                driver: Vec::new(),
                lean: Vec::new(),
                complete: false,
            },
        )
    };
    let (driver_replies, driver_diverged) = match driver {
        BatteryRun::Complete { first, diverged } => (first, diverged),
        BatteryRun::Broken(why) => return Ok(broken("driver", why)),
    };
    let (lean_replies, lean_diverged) = match lean_run {
        BatteryRun::Complete { first, diverged } => (first, diverged),
        BatteryRun::Broken(why) => return Ok(broken("lean", why)),
    };
    let outcome = if driver_diverged || lean_diverged {
        CheckOutcome::new(
            "2 determinism",
            CheckVerdict::Fail,
            format!("a repeated {what} answered differently"),
        )
    } else {
        CheckOutcome::new(
            "2 determinism",
            CheckVerdict::Pass,
            format!(
                "{} observations per pass, 3 passes per adapter over {what}",
                probes.len()
            ),
        )
    };
    Ok((
        outcome,
        SideReplies {
            driver: driver_replies,
            lean: lean_replies,
            complete: true,
        },
    ))
}

/// Check 3: the citations in the pinned checkout, then both sides' pass-1
/// answers against the fixtures' expected outputs. Nothing new runs: check
/// 2 established that a fresh process answers the same.
fn examples_outcome(
    fixtures: Option<&AdapterFixtures>,
    checkout: Option<&Path>,
    baselines: &SideReplies,
) -> CheckOutcome {
    let Some(fixtures) = fixtures else {
        return CheckOutcome::new(
            "3 upstream examples",
            CheckVerdict::Skip,
            format!("no {}", ADAPTER_FIXTURES_FILE),
        );
    };
    if fixtures.fixtures.is_empty() {
        return CheckOutcome::new(
            "3 upstream examples",
            CheckVerdict::Skip,
            "the fixture file names no fixtures".to_string(),
        );
    }
    if !baselines.complete {
        return CheckOutcome::new(
            "3 upstream examples",
            CheckVerdict::Skip,
            "no baseline: the battery could not run".to_string(),
        );
    }
    // A missing or wrong citation fails the check before anything is
    // compared: a fixture that does not cite the original's own test
    // proves nothing. Without the checkout or the test root the citations
    // cannot be verified at all, which is a failure, never a pass.
    if let Err(why) = verify_citations(fixtures, checkout) {
        return CheckOutcome::new("3 upstream examples", CheckVerdict::Fail, why);
    }
    for (index, fixture) in fixtures.fixtures.iter().enumerate() {
        for (role, replies) in [("driver", &baselines.driver), ("lean", &baselines.lean)] {
            let Reply::Run(answer) = &replies[index] else {
                return CheckOutcome::new(
                    "3 upstream examples",
                    CheckVerdict::Fail,
                    format!("{} on {role}: echo reply in a run battery", fixture.source),
                );
            };
            if let Err(why) = check_answer(fixture, answer) {
                return CheckOutcome::new(
                    "3 upstream examples",
                    CheckVerdict::Fail,
                    format!("{} on {role}: {why}", fixture.source),
                );
            }
        }
    }
    CheckOutcome::new(
        "3 upstream examples",
        CheckVerdict::Pass,
        format!(
            "{} fixtures per adapter; citations verified",
            fixtures.fixtures.len()
        ),
    )
}

fn verify_citations(fixtures: &AdapterFixtures, checkout: Option<&Path>) -> Result<(), String> {
    let root = fixtures
        .test_root
        .as_deref()
        .ok_or("cannot verify the citations: the fixture file names no test_root")?;
    let checkout =
        checkout.ok_or("cannot verify the citations: the manifest names no original.checkout")?;
    for fixture in &fixtures.fixtures {
        verify_quote(fixture, checkout, root)
            .map_err(|why| format!("{}: {why}", fixture.source))?;
    }
    Ok(())
}

/// Replays cited upstream examples on the original worker alone.
pub fn check_driver_examples(
    fixtures: &AdapterFixtures,
    checkout: Option<&Path>,
    original: &mut Worker,
    timeout: Duration,
) -> Result<CheckOutcome, ChecksError> {
    let name = "driver examples";
    let fail = |why| Ok(CheckOutcome::new(name, CheckVerdict::Fail, why));
    if fixtures.fixtures.is_empty() {
        return fail("the fixture file names no fixtures".to_owned());
    }
    if let Err(why) = verify_citations(fixtures, checkout) {
        return fail(why);
    }
    for fixture in &fixtures.fixtures {
        let request = Request::Run {
            theorem: &fixture.theorem,
            value: &fixture.value,
        };
        let answer = match original.request(&request, timeout) {
            Ok(answer) => answer,
            Err(Failure::Incident(incident)) => {
                return fail(format!("{}: {incident}", fixture.source));
            }
            Err(Failure::Spawn(source)) => {
                return Err(ChecksError::Spawn {
                    role: "driver".into(),
                    source,
                });
            }
        };
        if let Err(why) = check_answer(fixture, &answer) {
            return fail(format!("{}: {why}", fixture.source));
        }
    }
    Ok(CheckOutcome::new(
        name,
        CheckVerdict::Pass,
        format!("{} fixtures; citations verified", fixtures.fixtures.len()),
    ))
}

/// The pilot's first gate: the fixture's quote is the stripped cited line
/// of the pinned checkout's file.
fn verify_quote(fixture: &Fixture, checkout: &Path, test_root: &str) -> Result<(), String> {
    // The same citation rule as the documented quotes: `path:anchor`, the
    // path ending at the first colon.
    let Some((file, line)) = fixture.source.split_once(':') else {
        return Err(format!("the source is not file:line: {}", fixture.source));
    };
    let Ok(line) = line.parse::<usize>() else {
        return Err(format!(
            "the cited line is not a number: {}",
            fixture.source
        ));
    };
    let path = checkout.join(test_root).join(file);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let cited = text
        .lines()
        .nth(line.checked_sub(1).ok_or("the cited line is zero")?)
        .ok_or_else(|| format!("{} has no line {line}", path.display()))?;
    let cited = cited.trim();
    if cited == fixture.quote {
        Ok(())
    } else {
        Err(format!(
            "the cited line reads {cited:?}, expected {quote:?}",
            quote = fixture.quote
        ))
    }
}

/// The pilot's `Example.check`, on the core's typed answer.
fn check_answer(fixture: &Fixture, answer: &Answer) -> Result<(), String> {
    match answer {
        Answer::Error(text) if fixture.error && fixture.path.is_empty() => {
            expect_class(text, fixture)
        }
        Answer::Ok(value) => {
            let mut actual = value;
            for (depth, index) in fixture.path.iter().enumerate() {
                let (Value::Tuple(entries) | Value::List(entries)) = actual else {
                    return Err(format!(
                        "expected a tuple or list at path depth {depth}, received {}",
                        to_pilot_line(actual)
                    ));
                };
                match entries.get(*index) {
                    Some(entry) => actual = entry,
                    None => {
                        return Err(format!(
                            "path entry {index} out of range of a {} of length {}",
                            actual.tag_name(),
                            entries.len()
                        ));
                    }
                }
            }
            if fixture.error {
                let Value::Str(text) = actual else {
                    return Err(format!(
                        "expected an error text at the path, received {}",
                        to_pilot_line(actual)
                    ));
                };
                return expect_class(text, fixture);
            }
            if fixture.as_sequence {
                return expect_sequence(actual, fixture);
            }
            if actual == &fixture.expect {
                Ok(())
            } else {
                Err(format!(
                    "expected {}, received {}",
                    to_pilot_line(&fixture.expect),
                    to_pilot_line(actual)
                ))
            }
        }
        Answer::Error(_) => Err(format!(
            "the side errored where the fixture asserts an output: {}",
            to_pilot_line(answer)
        )),
        Answer::Rejected(reason) => Err(format!(
            "the side rejected the fixture's input ({reason}); the cited test runs it"
        )),
    }
}

/// `assertRaises` checks the exception class, not its text: the part of the
/// message before `": "`.
fn expect_class(text: &str, fixture: &Fixture) -> Result<(), String> {
    let class = text.split(": ").next().unwrap_or(text);
    let Value::Str(expected) = &fixture.expect else {
        return Err("an error fixture's expect is not a string".to_string());
    };
    if class == expected {
        Ok(())
    } else {
        Err(format!(
            "expected the error class {expected:?}, received {class:?}"
        ))
    }
}

/// The `as_sequence` comparison: build the range the reply names, take a
/// prefix one longer than the expectation, and compare — a wrong, enormous
/// reply must not be materialized.
fn expect_sequence(actual: &Value, fixture: &Fixture) -> Result<(), String> {
    let Value::Tuple(entries) = actual else {
        return Err(format!(
            "expected a (start, stop, step, …) tuple, received {}",
            to_pilot_line(actual)
        ));
    };
    let (start, stop, step) = match entries.as_slice() {
        [Value::Int(start), Value::Int(stop), Value::Int(step), ..] => (start, stop, step),
        _ => {
            return Err(format!(
                "expected integer start, stop and step, received {}",
                to_pilot_line(actual)
            ));
        }
    };
    // A zero step names no range at all — the pilot's `range(…, 0)` would
    // raise — so it is a plain mismatch, decided before any length math.
    if *step == num_bigint::BigInt::from(0) {
        return Err(format!(
            "the reply names a zero step, which builds no range: {}",
            to_pilot_line(actual)
        ));
    }
    // A plain array expectation decodes to a tuple, not a native list.
    let Value::Tuple(expected_values) = &fixture.expect else {
        unreachable!("an as_sequence fixture's expect is a list of integers")
    };
    let length = mathematical_length(start, stop, step);
    let take = std::cmp::min(expected_values.len() + 1, length);
    let prefix: Vec<Value> = (0..take)
        .map(|i| Value::Int(start + num_bigint::BigInt::from(i as u64) * step))
        .collect();
    if &prefix == expected_values {
        Ok(())
    } else {
        Err(format!(
            "expected the prefix {:?}, received {:?}",
            expected_values
                .iter()
                .map(to_pilot_line)
                .collect::<Vec<_>>(),
            prefix.iter().map(to_pilot_line).collect::<Vec<_>>()
        ))
    }
}

/// The cardinality of `range(start, stop, step)` for a nonzero step, as the
/// target's generator computes it: `max(0, -((start - stop) // step))` with
/// Python's floor division.
fn mathematical_length(
    start: &num_bigint::BigInt,
    stop: &num_bigint::BigInt,
    step: &num_bigint::BigInt,
) -> usize {
    let zero = num_bigint::BigInt::from(0);
    let quotient = floor_div(&(start - stop), step);
    let length = -quotient;
    if length <= zero {
        0
    } else {
        length.to_string().parse::<usize>().unwrap_or(usize::MAX)
    }
}

/// Python's floor division on signed integers.
fn floor_div(a: &num_bigint::BigInt, b: &num_bigint::BigInt) -> num_bigint::BigInt {
    let zero = num_bigint::BigInt::from(0);
    let quotient = a / b;
    let remainder = a % b;
    if remainder != zero && (remainder < zero) != (*b < zero) {
        quotient - 1
    } else {
        quotient
    }
}

/// Check 4: plant each rewrite that occurs, rebuild, re-run the battery,
/// and require a difference from the unmutated baseline. The original text
/// is restored by a drop guard even when a step fails, and the final state
/// is the restored source, rebuilt.
fn mutants_outcome(
    adapter_source: Option<&Path>,
    adapter_build: Option<&[String]>,
    lean_cwd: &Path,
    probes: &[Probe],
    baselines: &SideReplies,
    lean: &mut Worker,
    timeout: Duration,
) -> Result<CheckOutcome, ChecksError> {
    let skip = |why: String| CheckOutcome::new("4 mutants", CheckVerdict::Skip, why);
    let Some(source) = adapter_source else {
        return Ok(skip(format!(
            "no {ADAPTER_SOURCE_FILE} under the manifest's lean directory"
        )));
    };
    let Some(build) = adapter_build else {
        return Ok(skip("the manifest names no adapter_build".to_string()));
    };
    if !baselines.complete {
        return Ok(skip("no baseline: the battery could not run".to_string()));
    }
    let text = match std::fs::read_to_string(source) {
        Ok(text) => text,
        Err(error) => {
            return Ok(skip(format!(
                "could not read {}: {error}",
                source.display()
            )));
        }
    };
    let mut detail = Vec::new();
    let mut applied = 0usize;
    let mut detected = 0usize;
    let mut failed = false;
    // The one exit funnel: whatever a mutant step did, the original text
    // goes back on disk and is verified against the saved bytes inside the
    // same step, before anything else runs. `drop` is only the panic
    // backstop and never carries control flow; a restore that cannot be
    // verified overrides the step's own outcome — the tree is never
    // rebuilt from an unverified state.
    let mut restore_failure: Option<String> = None;
    let mut spawn_error: Option<ChecksError> = None;
    for &(name, find, replace) in ADAPTER_MUTATIONS {
        if restore_failure.is_some() || spawn_error.is_some() {
            break;
        }
        if text.matches(find).count() == 0 {
            detail.push(format!("{name}: pattern absent, skipped"));
            continue;
        }
        applied += 1;
        let mut guard = RestoreGuard {
            path: source.to_path_buf(),
            text: text.clone(),
            done: false,
        };
        let step = MutationRun {
            build,
            lean_cwd,
            probes,
            baseline: &baselines.lean,
            timeout,
            pilot: true,
        }
        .step(source, name, text.replace(find, replace), lean);
        match &step {
            Ok(Step::Detected) => {
                detected += 1;
                detail.push(format!("{name}: detected"));
            }
            Ok(Step::Unchanged) => {
                detail.push(format!("{name}: no battery answer changed"));
                failed = true;
            }
            Ok(Step::Broke(why)) => {
                detail.push(format!(
                    "{name}: the worker failed during the battery: {why}"
                ));
                failed = true;
            }
            Ok(Step::BuildTimeout) => {
                detail.push(format!("{name}: the mutated adapter did not build in time"));
                failed = true;
            }
            Ok(Step::BuildFailed) => {
                detail.push(format!("{name}: the mutated adapter did not build"));
                failed = true;
            }
            Err(error) => {
                detail.push(format!("{name}: could not run the step: {error}"));
            }
        }
        // The restore, verified, on every path — then the funnel decides.
        if let Err(error) = guard.restore() {
            restore_failure = Some(format!("adapter source could not be restored: {error}"));
        }
        drop(guard);
        if restore_failure.is_none() {
            spawn_error = step.err();
        }
    }
    // A restore failure overrides any step error: the tree's state is the
    // worse fact, and nothing downstream may rebuild from it.
    if let Some(why) = restore_failure {
        let mut summary = format!(
            "{} of {} rewrites applied, {detected} detected ({}); {why}",
            applied,
            ADAPTER_MUTATIONS.len(),
            detail.join("; "),
        );
        if let Some(error) = spawn_error {
            summary.push_str(&format!("; the step had failed with: {error}"));
        }
        return Ok(CheckOutcome::new("4 mutants", CheckVerdict::Fail, summary));
    }
    if let Some(error) = spawn_error {
        return Err(error);
    }
    if applied == 0 {
        return Ok(skip(format!(
            "none of the {} rewrites occur in {}",
            ADAPTER_MUTATIONS.len(),
            source.display()
        )));
    }
    // The restored bytes are re-read from disk and compared with the saved
    // original before rebuilding — belt-and-braces over the guard's own
    // verified read-back, so a mutated tree can never reach the build.
    let restored = match std::fs::read_to_string(source) {
        Ok(restored) if restored == text => Ok(()),
        Ok(_) => Err("the restored source differs from the saved original".to_string()),
        Err(error) => Err(format!("could not read the restored source: {error}")),
    };
    if let Err(why) = restored {
        return Ok(CheckOutcome::new(
            "4 mutants",
            CheckVerdict::Fail,
            format!(
                "{} of {} rewrites applied, {detected} detected ({}); adapter source could not be restored: {why}",
                applied,
                ADAPTER_MUTATIONS.len(),
                detail.join("; "),
            ),
        ));
    }
    // The restored source is verified; rebuild it and require success.
    let rebuilt = rebuild_adapter(build, lean_cwd)?;
    let mut summary = format!(
        "{} of {} rewrites applied, {detected} detected ({}); ",
        applied,
        ADAPTER_MUTATIONS.len(),
        detail.join("; "),
    );
    let mut verdict = if failed || detected == 0 {
        CheckVerdict::Fail
    } else {
        CheckVerdict::Pass
    };
    match rebuilt {
        Ok(()) => summary.push_str("the restored adapter rebuilt"),
        Err(why) => {
            summary.push_str(why);
            verdict = CheckVerdict::Fail;
        }
    }
    Ok(CheckOutcome::new("4 mutants", verdict, summary))
}

/// Check 4 with the target's planted errors. Unlike the pilot, only errors
/// that build are counted, and not every counted error has to be detected.
fn planted_outcome(
    planted: &PlantedErrors,
    adapter_build: Option<&[String]>,
    lean_cwd: &Path,
    probes: &[Probe],
    baselines: &SideReplies,
    lean: &mut Worker,
    timeout: Duration,
) -> Result<CheckOutcome, ChecksError> {
    let outcome = |verdict, detail| CheckOutcome::new("4 mutants", verdict, detail);
    let Some(build) = adapter_build else {
        return Ok(outcome(
            CheckVerdict::Skip,
            "the manifest names no adapter_build".into(),
        ));
    };
    if !baselines.complete {
        return Ok(outcome(
            CheckVerdict::Skip,
            "no baseline: the battery could not run".into(),
        ));
    }
    let run = MutationRun {
        build,
        lean_cwd,
        probes,
        baseline: &baselines.lean,
        timeout,
        pilot: false,
    };
    let root = lean_cwd
        .canonicalize()
        .map_err(|source| ChecksError::Spawn {
            role: "resolve the manifest's Lean directory".into(),
            source,
        })?;
    let mut originals: BTreeMap<PathBuf, String> = BTreeMap::new();
    let mut counted = 0;
    let mut detected = 0;
    let mut applied = false;
    let mut detail = Vec::new();
    for error in &planted.errors {
        let name = &error.name;
        let relative = Path::new(&error.file);
        let path = match root.join(relative).canonicalize() {
            Ok(path) if relative.is_relative() && path != root && path.starts_with(&root) => path,
            Ok(_) => {
                detail.push(format!(
                    "{name}: file is not below the Lean directory, skipped"
                ));
                continue;
            }
            Err(why) => {
                detail.push(format!(
                    "{name}: could not resolve {}: {why}, skipped",
                    error.file
                ));
                continue;
            }
        };
        let text = match originals.entry(path.clone()) {
            std::collections::btree_map::Entry::Occupied(saved) => saved.into_mut(),
            std::collections::btree_map::Entry::Vacant(slot) => {
                match std::fs::read_to_string(&path) {
                    Ok(text) => slot.insert(text),
                    Err(why) => {
                        detail.push(format!(
                            "{name}: could not read {}: {why}, skipped",
                            path.display()
                        ));
                        continue;
                    }
                }
            }
        };
        let Some(start) = text.find(&error.find) else {
            detail.push(format!("{name}: pattern absent, skipped"));
            continue;
        };
        // Advance by one character, not by the pattern length, to catch
        // overlapping occurrences too.
        if let Some(ch) = text[start..].chars().next()
            && text[start + ch.len_utf8()..].contains(&error.find)
        {
            detail.push(format!("{name}: pattern repeated, skipped"));
            continue;
        }
        applied = true;
        let mut guard = RestoreGuard {
            path,
            text: text.clone(),
            done: false,
        };
        let step = run.step(
            &guard.path,
            name,
            text.replacen(&error.find, &error.replace, 1),
            lean,
        );
        if let Err(why) = guard.restore() {
            detail.push(format!(
                "{name}: adapter source {} could not be restored: {why}",
                guard.path.display()
            ));
            return Ok(outcome(CheckVerdict::Fail, detail.join("; ")));
        }
        let status = match step? {
            Step::Detected => {
                counted += 1;
                detected += 1;
                "detected".into()
            }
            Step::Unchanged => {
                counted += 1;
                "no battery answer changed".into()
            }
            Step::Broke(why) => {
                counted += 1;
                format!("the worker failed during the battery: {why}")
            }
            Step::BuildTimeout => "does not build (timed out), skipped".into(),
            Step::BuildFailed => "does not build, skipped".into(),
        };
        detail.push(format!("{name}: {status}"));
    }
    let mut summary = format!(
        "{detected} of {counted} counted errors detected (required {}): {}",
        planted.required,
        detail.join("; ")
    );
    // Comparing the fractions avoids rounding an exact threshold upward
    // when `required * counted` is slightly above an integer in binary.
    let mut verdict = if counted > 0 && (detected as f64) / (counted as f64) >= planted.required {
        CheckVerdict::Pass
    } else {
        CheckVerdict::Fail
    };
    for (path, text) in &originals {
        if let Err(why) = RestoreGuard::verify(path, text) {
            summary.push_str(&format!(
                "; {} could not be restored: {why}",
                path.display()
            ));
            return Ok(outcome(CheckVerdict::Fail, summary));
        }
    }
    if applied {
        lean.stop();
        match rebuild_adapter(build, lean_cwd)? {
            Ok(()) => summary.push_str("; the restored adapter rebuilt"),
            Err(why) => {
                summary.push_str(&format!("; {why}"));
                verdict = CheckVerdict::Fail;
            }
        }
    }
    Ok(outcome(verdict, summary))
}

struct MutationRun<'a> {
    build: &'a [String],
    lean_cwd: &'a Path,
    probes: &'a [Probe],
    baseline: &'a [Reply],
    timeout: Duration,
    pilot: bool,
}

impl MutationRun<'_> {
    fn step(
        &self,
        path: &Path,
        name: &str,
        mutated: String,
        lean: &mut Worker,
    ) -> Result<Step, ChecksError> {
        std::fs::write(path, mutated).map_err(|source| ChecksError::Spawn {
            role: "adapter source write".into(),
            source,
        })?;
        if !self.pilot {
            lean.stop();
        }
        match run_command(self.build, self.lean_cwd, BUILD_TIMEOUT) {
            Err(CommandError::Spawn(source)) => Err(ChecksError::Spawn {
                role: format!("adapter build ({name})"),
                source,
            }),
            Err(CommandError::Timeout) => Ok(Step::BuildTimeout),
            Ok(output) if !output.status.success() => Ok(Step::BuildFailed),
            Ok(_) => {
                // A rebuilt binary answers only from a fresh process.
                lean.stop();
                self.battery(lean)
            }
        }
    }

    fn battery(&self, lean: &mut Worker) -> Result<Step, ChecksError> {
        let mut differed = false;
        for (probe, before) in self.probes.iter().zip(self.baseline) {
            match send(lean, probe, self.timeout) {
                Ok(reply) => {
                    differed |= reply.line() != before.line();
                    // The pilot stops at the first change. For supplied
                    // errors, a later worker failure still cancels detection.
                    if differed && self.pilot {
                        break;
                    }
                }
                Err(Failure::Incident(incident)) => return Ok(Step::Broke(incident.to_string())),
                Err(Failure::Spawn(source)) if self.pilot => {
                    return Err(ChecksError::Spawn {
                        role: "lean".into(),
                        source,
                    });
                }
                Err(Failure::Spawn(source)) => return Ok(Step::Broke(source.to_string())),
            }
        }
        Ok(if differed {
            Step::Detected
        } else {
            Step::Unchanged
        })
    }
}

/// One mutant step's outcome, decided before the verified restore.
enum Step {
    /// The battery answered differently: the mutant was detected.
    Detected,
    /// Every battery answer was unchanged.
    Unchanged,
    /// A worker incident during the battery, carried as text.
    Broke(String),
    /// The mutated adapter did not build within the deadline.
    BuildTimeout,
    /// The mutated adapter's build exited nonzero.
    BuildFailed,
}

fn rebuild_adapter(build: &[String], cwd: &Path) -> Result<Result<(), &'static str>, ChecksError> {
    match run_command(build, cwd, BUILD_TIMEOUT) {
        Err(CommandError::Spawn(source)) => Err(ChecksError::Spawn {
            role: "adapter rebuild".into(),
            source,
        }),
        Err(CommandError::Timeout) => Ok(Err("the rebuilt adapter did not build in time")),
        Ok(output) if !output.status.success() => Ok(Err("the rebuilt adapter did not build")),
        Ok(_) => Ok(Ok(())),
    }
}

/// Restores a file's text when dropped, so that a failure anywhere in a
/// mutant's run never leaves the tree mutated. The check itself calls
/// [`RestoreGuard::restore`] to get the restoration's outcome; the Drop is
/// the best-effort backstop for panics and early returns, and does nothing
/// once an explicit restore has succeeded. A fallible build must not run
/// in `drop`.
struct RestoreGuard {
    path: PathBuf,
    text: String,
    done: bool,
}

impl RestoreGuard {
    /// Writes the saved text back and verifies the bytes on disk read back
    /// identical to it.
    fn restore(&mut self) -> std::io::Result<()> {
        Self::write_back(&self.path, &self.text)?;
        self.done = true;
        Ok(())
    }

    fn write_back(path: &Path, text: &str) -> std::io::Result<()> {
        std::fs::write(path, text)?;
        Self::verify(path, text)
    }

    fn verify(path: &Path, text: &str) -> std::io::Result<()> {
        let restored = std::fs::read_to_string(path)?;
        if restored == text {
            Ok(())
        } else {
            Err(std::io::Error::other(
                "the restored source differs from the saved original",
            ))
        }
    }
}

impl Drop for RestoreGuard {
    fn drop(&mut self) {
        if !self.done {
            let _ = Self::write_back(&self.path, &self.text);
        }
    }
}

enum CommandError {
    Spawn(std::io::Error),
    Timeout,
}

/// Runs a build command to completion within a deadline, capturing its
/// output. The pipes are drained by threads so a chatty build cannot
/// deadlock against a full pipe buffer.
fn run_command(
    argv: &[String],
    cwd: &Path,
    timeout: Duration,
) -> Result<std::process::Output, CommandError> {
    let (program, args) = argv
        .split_first()
        .ok_or(CommandError::Spawn(std::io::Error::other(
            "the build command is empty",
        )))?;
    let mut child = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(CommandError::Spawn)?;
    let mut stdout = child.stdout.take().expect("stdout is piped");
    let mut stderr = child.stderr.take().expect("stderr is piped");
    let stdout_thread = thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stdout.read_to_end(&mut buffer);
        buffer
    });
    let stderr_thread = thread::spawn(move || {
        let mut buffer = Vec::new();
        let _ = stderr.read_to_end(&mut buffer);
        buffer
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return Err(CommandError::Timeout);
            }
            Ok(None) => thread::sleep(Duration::from_millis(20)),
            Err(error) => return Err(CommandError::Spawn(error)),
        }
    };
    Ok(std::process::Output {
        status,
        stdout: stdout_thread.join().unwrap_or_default(),
        stderr: stderr_thread.join().unwrap_or_default(),
    })
}

// ---------------------------------------------------------------------------
// `check-restrictions`
// ---------------------------------------------------------------------------

/// One unit of the check: its short name and the theorem the driver is
/// asked about.
pub struct CheckUnit<'a> {
    pub name: &'a str,
    pub theorem: &'a str,
}

/// Why a generator's `describe` did not answer usefully. A worker that
/// cannot start is configuration; everything else is a generator incident
/// (`invalid_description` among them).
enum DescribeFailure {
    Spawn(std::io::Error),
    Incident(String),
}

/// The generator's `describe`, decoded as strictly as the campaign's:
/// [`Description::decode`] is the one home for the strictness; this caller
/// names its rejections `invalid_description`.
fn describe(
    generator: &mut Worker,
    unit: &str,
    timeout: Duration,
) -> Result<Description, DescribeFailure> {
    let raw: serde_json::Value =
        match generator.request(&GeneratorRequest::Describe { unit }, timeout) {
            Ok(raw) => raw,
            Err(Failure::Spawn(source)) => return Err(DescribeFailure::Spawn(source)),
            Err(Failure::Incident(incident)) => {
                return Err(DescribeFailure::Incident(incident.to_string()));
            }
        };
    Description::decode(&raw).map_err(|DescribeError(why)| DescribeFailure::Incident(why))
}

/// Confirms every checked restriction of every unit by running the driver
/// on the generator's witness, and every documented quote in the original's
/// checkout. Returns the verdict and the pilot-shaped report.
///
/// `checkout` is the manifest's `original.checkout` directory; a documented
/// restriction cites a file under it as `path:anchor`.
pub fn check_restrictions(
    units: &[CheckUnit],
    generator: &mut Worker,
    original: &mut Worker,
    checkout: Option<&Path>,
    policy: &Policy,
    timeout: Duration,
) -> Result<(CheckOutcome, serde_json::Value), ChecksError> {
    let mut checks = Vec::new();
    let mut documented: Vec<serde_json::Value> = Vec::new();
    let mut seen_documented = BTreeSet::new();
    let mut infrastructure = Vec::new();
    for unit in units {
        let description = match describe(generator, unit.name, timeout) {
            Ok(description) => description,
            Err(DescribeFailure::Spawn(source)) => {
                return Err(ChecksError::Spawn {
                    role: "generator".to_string(),
                    source,
                });
            }
            Err(DescribeFailure::Incident(why)) => {
                infrastructure.push(format!("{}: {why}", unit.name));
                continue;
            }
        };
        for restriction in &description.restrictions {
            if !restriction.applies_to(unit.name) {
                continue;
            }
            match restriction.kind {
                RestrictionKind::Checked => {
                    let (record, failure) =
                        confirm_checked(generator, original, unit, restriction, policy, timeout)?;
                    if let Some(failure) = failure {
                        infrastructure.push(format!("{}: {failure}", unit.name));
                    }
                    checks.push(record);
                }
                RestrictionKind::Documented => {
                    if seen_documented.insert(restriction.id.clone()) {
                        documented.push(documented_record(restriction, checkout));
                    }
                }
                RestrictionKind::Budget => {}
            }
        }
    }
    let confirmed_count = checks
        .iter()
        .filter(|check| check["confirmed"] == true)
        .count();
    let all_confirmed = confirmed_count == checks.len() && infrastructure.is_empty();
    let all_found = documented.iter().all(|record| record["found"] == true);
    let name = "restrictions";
    let outcome = if !infrastructure.is_empty() {
        CheckOutcome::new(
            name,
            CheckVerdict::Fail,
            format!("infrastructure failure: {}", infrastructure.join("; ")),
        )
    } else if all_confirmed && all_found {
        let quotes = match documented.len() {
            0 => "no documented restrictions (vacuous)".to_string(),
            n => format!("{n} documented quotes found"),
        };
        CheckOutcome::new(
            name,
            CheckVerdict::Pass,
            format!(
                "{confirmed_count}/{} checked restrictions confirmed; {quotes}",
                checks.len()
            ),
        )
    } else {
        let unconfirmed = checks
            .iter()
            .filter(|c| c["confirmed"] != true)
            .map(|c| c["restriction"].as_str().unwrap_or("?").to_string())
            .collect::<Vec<_>>()
            .join(", ");
        let missing = documented
            .iter()
            .filter(|r| r["found"] != true)
            .map(|r| r["restriction"].as_str().unwrap_or("?").to_string())
            .collect::<Vec<_>>()
            .join(", ");
        CheckOutcome::new(
            name,
            CheckVerdict::Fail,
            format!("unconfirmed: {unconfirmed}; quotes not found: {missing}"),
        )
    };
    let report = serde_json::json!({
        "checks": checks,
        "documented": documented,
        "confirmed": all_confirmed && all_found,
    });
    Ok((outcome, report))
}

/// One checked restriction's confirmation: `violate` for the witness, the
/// driver for the verdict. Returns the record and, when something went
/// wrong on the way, its infrastructure text. A worker that cannot start
/// is [`ChecksError::Spawn`] — a configuration error, not evidence — and a
/// witness the driver rejects at a budget is an infrastructure failure
/// too, since `violate` promises witnesses that meet every budget: it
/// confirms nothing. On those failure paths the record carries only the
/// unit, restriction, source (and the witness, once received) — the
/// `outcome` and `confirmed` keys are set only when a verdict was reached.
fn confirm_checked(
    generator: &mut Worker,
    original: &mut Worker,
    unit: &CheckUnit,
    restriction: &Restriction,
    policy: &Policy,
    timeout: Duration,
) -> Result<(serde_json::Value, Option<String>), ChecksError> {
    let mut record = serde_json::json!({
        "unit": unit.name,
        "restriction": restriction.id,
        "source": restriction.source,
    });
    let samples: Samples = match generator.request(
        &GeneratorRequest::Violate {
            unit: unit.name,
            restriction: &restriction.id,
        },
        timeout,
    ) {
        Ok(samples) => samples,
        Err(Failure::Spawn(source)) => {
            return Err(ChecksError::Spawn {
                role: "generator".to_string(),
                source,
            });
        }
        Err(Failure::Incident(incident)) => return Ok((record, Some(incident.to_string()))),
    };
    if samples.samples.len() != 1 {
        return Ok((
            record,
            Some(format!(
                "violate returned {} witnesses, expected one",
                samples.samples.len()
            )),
        ));
    }
    let witness = samples.samples.into_iter().next().expect("checked length");
    record["value"] = serde_json::to_value(&witness).expect("a value serializes");
    let answer: Answer = match original.request(
        &Request::Run {
            theorem: unit.theorem,
            value: &witness,
        },
        timeout,
    ) {
        Ok(answer) => answer,
        Err(Failure::Spawn(source)) => {
            return Err(ChecksError::Spawn {
                role: "driver".to_string(),
                source,
            });
        }
        Err(Failure::Incident(incident)) => return Ok((record, Some(incident.to_string()))),
    };
    // The answer must be one the unit's policy allows, exactly as a
    // campaign row's would be.
    if let Err(error) = classify::outcome(&Role::Driver, &answer, unit.name, policy) {
        return Ok((record, Some(error.to_string())));
    }
    let confirmed = match &answer {
        // The witness breaks exactly this restriction and meets every
        // other, so an error from the driver is this restriction firing.
        Answer::Error(_) => true,
        // An accepted answer witnesses only through the restriction's own
        // cited message appearing in the answer's text — the driver folding
        // the enforced error into its value channel.
        Answer::Ok(value) => restriction
            .quote
            .as_deref()
            .is_some_and(|quote| value_contains_text(value, quote)),
        // A setup or precondition rejection is the original refusing a
        // witness that breaks only this restriction — the same enforcement
        // the pilot's probe saw when it called the constructor directly and
        // caught its ValueError. The driver merely files that error under
        // setup for the units whose theorem does not cover the constructor.
        Answer::Rejected(reason) if reason != "budget" => true,
        // A budget we chose, never part of a witness: the generator
        // promised one that meets every budget.
        Answer::Rejected(_) => false,
    };
    if matches!(&answer, Answer::Rejected(reason) if reason == "budget") {
        return Ok((
            record,
            Some("the witness broke a budget, which violate promises never".to_string()),
        ));
    }
    record["outcome"] = serde_json::to_value(&answer).expect("an answer serializes");
    record["confirmed"] = serde_json::Value::Bool(confirmed);
    Ok((record, None))
}

/// Whether the cited quote appears anywhere in the answer's text atoms.
fn value_contains_text(value: &Value, needle: &str) -> bool {
    match value {
        Value::Str(text) => text.contains(needle),
        Value::List(entries) | Value::Tuple(entries) => entries
            .iter()
            .any(|entry| value_contains_text(entry, needle)),
        Value::Record(fields) => fields
            .iter()
            .any(|(_, entry)| value_contains_text(entry, needle)),
        _ => false,
    }
}

/// One documented restriction's quote search: the cited file under the
/// original's checkout, searched at or after the cited anchor. A citation
/// is `path:anchor`; the anchor — a definition or any substring — locates
/// where in the file the restriction is stated, and the quote must appear
/// from there on, as the pilot's citations name the defining function. A
/// citation without an anchor, or whose anchor the file does not contain,
/// fails the citation itself, not the quote.
fn documented_record(restriction: &Restriction, checkout: Option<&Path>) -> serde_json::Value {
    let mut record = serde_json::json!({
        "restriction": restriction.id,
        "source": restriction.source,
        "quote": restriction.quote,
    });
    let outcome = restriction
        .quote
        .as_deref()
        .zip(checkout)
        .ok_or_else(|| "the manifest names no original.checkout".to_string())
        .and_then(|(quote, checkout)| search_quote(checkout, &restriction.source, quote));
    match outcome {
        Ok(true) => record["found"] = serde_json::Value::Bool(true),
        Ok(false) => {
            record["found"] = serde_json::Value::Bool(false);
            record["reason"] = "the quote does not appear at or after the anchor".into();
        }
        Err(why) => {
            record["found"] = serde_json::Value::Bool(false);
            record["reason"] = serde_json::Value::String(why);
        }
    }
    record
}

/// Searches one citation: the quote, at or after the `path:anchor` anchor.
/// The path ends at the first colon: a file name with a colon in it is not
/// a citation this tool can read. A citation without an anchor — no colon,
/// or an empty one — names no place to search from and fails.
fn search_quote(checkout: &Path, source: &str, quote: &str) -> Result<bool, String> {
    let Some((file, anchor)) = source.split_once(':') else {
        return Err("the citation names no anchor".to_string());
    };
    if anchor.is_empty() {
        return Err("the citation names no anchor".to_string());
    }
    let path = checkout.join(file);
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("could not read {}: {error}", path.display()))?;
    let at = text
        .find(anchor)
        .ok_or_else(|| format!("the cited anchor {anchor:?} is not in {}", path.display()))?;
    Ok(text[at..].contains(quote))
}

// ---------------------------------------------------------------------------
// `submit`
// ---------------------------------------------------------------------------

/// What `diffo submit` did with the proposed value.
pub struct Submitted {
    /// The row, in the pilot's JSONL shape: id 1, source `submitted`,
    /// batch `null`.
    pub row: String,
    /// Whether the row is a classification (the command's exit code).
    pub classified: bool,
}

/// The fixed facts one submitted value runs under.
pub struct SubmitParams<'a> {
    /// The stdin text: one JSON value, in the message format.
    pub input: &'a str,
    /// The unit the value is proposed for.
    pub unit: CheckUnit<'a>,
    /// The generator's name, as incidents name it.
    pub generator_name: &'a str,
    pub policy: &'a Policy,
    /// Per request, as the campaign's input timeout.
    pub timeout: Duration,
}

/// Runs one proposed value through the campaign's observation: the
/// generator's budget gate, the driver, the adapter, `check_q`, and the
/// four-case table. One row comes back, whichever way the value went.
///
/// The stdin text is one JSON value, in the message format, as the pilot's
/// submitted lines are; anything unparsable is the pilot's `invalid_json`
/// row, and a parsable line that is not a value is `invalid_input`.
pub fn submit(
    params: SubmitParams,
    generator: &mut Worker,
    original: &mut Worker,
    lean: &mut Worker,
) -> Result<Submitted, ChecksError> {
    let SubmitParams {
        input,
        unit,
        generator_name,
        policy,
        timeout,
    } = params;
    let unit = &unit;
    // One JSON value, or the pilot's invalid_json row.
    let raw = match serde_json::from_str::<Box<serde_json::value::RawValue>>(input) {
        Ok(raw) => raw,
        Err(_) => {
            return Ok(omitted_row(
                None,
                None,
                Omission::from(Omission::INVALID_JSON),
            ));
        }
    };
    let value: Value = match serde_json::from_str(raw.get()) {
        Ok(value) => value,
        Err(_) => {
            return Ok(omitted_row(
                None,
                None,
                Omission::from(Omission::INVALID_INPUT),
            ));
        }
    };
    // The pilot's budget gate, by the generator's own word: the unit's
    // restrictions, checked on this value. A description that will not
    // decode, or a check that names the wrong restrictions, is the
    // generator's incident — the pilot's `invalid_description` and
    // `invalid_restriction_check`.
    let description = match describe(generator, unit.name, timeout) {
        Ok(description) => description,
        Err(DescribeFailure::Spawn(source)) => {
            return Err(ChecksError::Spawn {
                role: "generator".to_string(),
                source,
            });
        }
        Err(DescribeFailure::Incident(why)) => {
            return Ok(incident_row(Incident::failure(generator_name, &why)));
        }
    };
    let holds: Holds = match generator.request(
        &GeneratorRequest::Check {
            unit: unit.name,
            value: &value,
        },
        timeout,
    ) {
        Ok(holds) => holds,
        Err(failure) => match failure {
            Failure::Spawn(source) => {
                return Err(ChecksError::Spawn {
                    role: generator_name.to_string(),
                    source,
                });
            }
            Failure::Incident(incident) => {
                let incident = Incident::from_worker(generator_name, &incident, WorkerAnswer::Run);
                return Ok(incident_row(incident));
            }
        },
    };
    let ids: BTreeSet<&str> = description
        .restrictions
        .iter()
        .filter(|r| r.applies_to(unit.name))
        .map(|r| r.id.as_str())
        .collect();
    if holds
        .holds
        .keys()
        .map(String::as_str)
        .collect::<BTreeSet<_>>()
        != ids
    {
        return Ok(incident_row(Incident::failure(
            generator_name,
            "invalid_restriction_check",
        )));
    }
    let budget_ids: Vec<&str> = description
        .restrictions
        .iter()
        .filter(|r| r.kind == RestrictionKind::Budget && r.applies_to(unit.name))
        .map(|r| r.id.as_str())
        .collect();
    if let Some(excluded) = budget_exclusions(&holds, &budget_ids).into_iter().next() {
        return Ok(omitted_row(
            Some(value),
            None,
            budget_omission(excluded.as_str()),
        ));
    }
    // The one observation implementation: the campaign's own.
    match observe_input(
        unit.theorem,
        unit.name,
        policy,
        timeout,
        original,
        lean,
        &value,
    ) {
        Observed::Classified(observation) => Ok(Submitted {
            row: to_pilot_line(&observation.into_classified(
                1,
                Source::Submitted,
                Batch::Submitted,
            )),
            classified: true,
        }),
        Observed::DriverOmitted {
            original,
            omission,
            timing_ns,
        } => Ok(Submitted {
            row: to_pilot_line(&Omitted {
                id: 1,
                source: Source::Submitted,
                batch: Batch::Submitted,
                value: Some(value),
                original: Some(original),
                omitted: Omission::from(omission),
                timing_ns,
            }),
            classified: false,
        }),
        Observed::Incident {
            incident,
            timing_ns,
        } => Ok(Submitted {
            row: to_pilot_line(&IncidentRow {
                id: 1,
                source: Source::Submitted,
                batch: Batch::Submitted,
                incident,
                timing_ns,
            }),
            classified: false,
        }),
        Observed::Spawn { role, source } => Err(ChecksError::Spawn {
            role: role.to_string(),
            source,
        }),
    }
}

/// An omitted submitted row: id 1, source `submitted`, batch `null`.
fn omitted_row(value: Option<Value>, original: Option<Answer>, omitted: Omission) -> Submitted {
    Submitted {
        row: to_pilot_line(&Omitted {
            id: 1,
            source: Source::Submitted,
            batch: Batch::Submitted,
            value,
            original,
            omitted,
            timing_ns: Timings::new(),
        }),
        classified: false,
    }
}

fn incident_row(incident: Incident) -> Submitted {
    Submitted {
        row: to_pilot_line(&IncidentRow {
            id: 1,
            source: Source::Submitted,
            batch: Batch::Submitted,
            incident,
            timing_ns: Timings::new(),
        }),
        classified: false,
    }
}

/// The row's `omitted` name for a budget id, the pilot's input-gate
/// vocabulary (`integer_budget`, `search_budget`, `list_budget`); a budget
/// the pilot never named travels as the target chose to name it.
fn budget_omission(id: &str) -> Omission {
    match id {
        "integer_bits" => Omission::from("integer_budget"),
        "search_length" => Omission::from("search_budget"),
        "list_length" => Omission::from("list_budget"),
        other => Omission::budget(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    const TIMEOUT: Duration = Duration::from_secs(5);

    /// A minimal target's policy and units, the way `Target::load` reads
    /// them: the checks need a policy and unit names, not real workers.
    fn target(dir: &Path) -> crate::config::Target {
        fs::write(
            dir.join("diffo.toml"),
            r#"[original]
repo = "https://example.org/original.git"
commit = "0123456789abcdef0123456789abcdef01234567"
run = ["true"]
checkout = "."
cwd = "."

[lean]
repo = "https://example.org/port.git"
commit = "0123456789abcdef0123456789abcdef01234567"
run = ["true"]

[generators]
primary = ["true"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#,
        )
        .expect("a manifest");
        fs::write(
            dir.join("compare.toml"),
            r#"[comparison]
values = "exact"
errors = "exact"

[declared_errors]
u = ["ValueError"]
"#,
        )
        .expect("a policy");
        crate::config::Target::load(dir).expect("a target")
    }

    /// One fake worker: a `python3` script answering one JSON per line.
    fn worker(dir: &Path, name: &str, script: &str) -> Worker {
        fs::create_dir_all(dir.join("bin")).expect("a bin dir");
        fs::write(dir.join("bin").join(name), script).expect("a worker script");
        Worker::new(
            [
                "python3",
                Path::new("bin").join(name).to_str().expect("utf-8"),
            ],
            dir,
        )
        // The scripts print without flushing, and Python buffers a pipe.
        .with_env("PYTHONUNBUFFERED", "1")
    }

    fn fixture_value(fields: &[(&str, i64)]) -> Value {
        Value::record(
            fields
                .iter()
                .map(|(name, value)| (name.to_string(), Value::Int((*value).into())))
                .collect(),
        )
        .expect("distinct fields")
    }

    fn fixtures_file(dir: &Path, text: &str) {
        fs::write(dir.join(ADAPTER_FIXTURES_FILE), text).expect("a fixture file");
    }

    fn load_or_default(dir: &Path) -> Option<AdapterFixtures> {
        AdapterFixtures::load(dir).expect("the fixture file loads")
    }

    #[test]
    fn the_codec_battery_round_trips_on_both_sides() {
        let temp = tempfile::TempDir::with_prefix("checks-codec-").expect("a temp dir");
        let dir = temp.path();
        let echo = r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    print(json.dumps({"ok": request["value"]}))
"#;
        let mut original = worker(dir, "driver.py", echo);
        let mut lean = worker(dir, "lean.py", echo);
        let mut outcomes = Vec::new();
        check_adapter(
            AdapterChecks {
                fixtures: load_or_default(dir),
                original_checkout: Some(dir.to_path_buf()),
                adapter_source: None,
                lean_cwd: dir.to_path_buf(),
                adapter_build: None,
                planted_errors: None,
                timeout: TIMEOUT,
                original: &mut original,
                lean: &mut lean,
            },
            &mut outcomes,
        )
        .expect("the checks run");
        assert_eq!(outcomes.len(), 4);
        assert_eq!(outcomes[0].verdict, CheckVerdict::Pass);
        // The default battery has ten values of its own.
        assert!(outcomes[0].detail.contains("10 round trips per adapter"));
        // Without run inputs the echo battery stands in for determinism.
        assert_eq!(outcomes[1].verdict, CheckVerdict::Pass);
        assert!(outcomes[1].detail.contains("echo battery"));
        // No fixture file: check 3 skipped, and with no adapter source and
        // no build command, check 4 skipped too.
        assert_eq!(outcomes[2].verdict, CheckVerdict::Skip);
        assert_eq!(outcomes[3].verdict, CheckVerdict::Skip);
    }

    #[test]
    fn a_codec_mismatch_fails_check_one() {
        let temp = tempfile::TempDir::with_prefix("checks-codec-bad-").expect("a temp dir");
        let dir = temp.path();
        let echo = r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    value = request["value"]
    if value == {"int": "0"}:
        value = {"int": "1"}
    print(json.dumps({"ok": value}))
"#;
        let mut original = worker(
            dir,
            "driver.py",
            r#"import json, sys
for line in sys.stdin:
    print(json.dumps({"ok": json.loads(line)["value"]}))
"#,
        );
        let mut lean = worker(dir, "lean.py", echo);
        let mut outcomes = Vec::new();
        check_adapter(
            AdapterChecks {
                fixtures: load_or_default(dir),
                original_checkout: None,
                adapter_source: None,
                lean_cwd: dir.to_path_buf(),
                adapter_build: None,
                planted_errors: None,
                timeout: TIMEOUT,
                original: &mut original,
                lean: &mut lean,
            },
            &mut outcomes,
        )
        .expect("the checks run");
        assert_eq!(outcomes[0].verdict, CheckVerdict::Fail);
        assert!(
            outcomes[0].detail.contains("lean"),
            "{}",
            outcomes[0].detail
        );
    }

    /// A driver whose run answers change after the first battery: echo is
    /// clean, so checks 1 passes and check 2 must catch the divergence.
    #[test]
    fn a_divergent_second_answer_fails_determinism() {
        let temp = tempfile::TempDir::with_prefix("checks-determinism-").expect("a temp dir");
        let dir = temp.path();
        fixtures_file(
            dir,
            r#"{
                "test_root": ".",
                "fixtures": [{
                    "unit": "u", "theorem": "T.u_proven",
                    "value": {"record": {"x": {"int": "3"}}},
                    "source": "notes.md:1", "quote": "x = 3", "expect": 4
                }]
            }"#,
        );
        fs::write(dir.join("notes.md"), "x = 3\n").expect("a cited file");
        let mut original = worker(
            dir,
            "driver.py",
            r#"import json, sys
state = {"runs": 0}
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "echo":
        print(json.dumps({"ok": request["value"]}))
    else:
        state["runs"] += 1
        print(json.dumps({"ok": {"int": str(3 + state["runs"])}}))
"#,
        );
        let mut lean = worker(
            dir,
            "lean.py",
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "echo":
        print(json.dumps({"ok": request["value"]}))
    else:
        print(json.dumps({"ok": {"int": "4"}}))
"#,
        );
        let mut outcomes = Vec::new();
        check_adapter(
            AdapterChecks {
                fixtures: load_or_default(dir),
                original_checkout: Some(dir.to_path_buf()),
                adapter_source: None,
                lean_cwd: dir.to_path_buf(),
                adapter_build: None,
                planted_errors: None,
                timeout: TIMEOUT,
                original: &mut original,
                lean: &mut lean,
            },
            &mut outcomes,
        )
        .expect("the checks run");
        assert_eq!(outcomes[0].verdict, CheckVerdict::Pass);
        assert_eq!(outcomes[1].verdict, CheckVerdict::Fail);
    }

    /// The pilot's `Example.check` semantics, on the typed answer.
    #[test]
    fn fixture_semantics_compare_like_the_pilot() {
        let base = |expect: serde_json::value::Value| Fixture {
            unit: "u".into(),
            theorem: "T.u_proven".into(),
            value: fixture_value(&[("x", 1)]),
            source: "t.py:1".into(),
            quote: "assert".into(),
            expect: decode_expect(expect).unwrap(),
            path: vec![],
            error: false,
            as_sequence: false,
        };
        // An error fixture compares the class before ": " only.
        let error_fixture = Fixture {
            error: true,
            ..base(serde_json::json!("ValueError"))
        };
        assert!(
            check_answer(
                &error_fixture,
                &Answer::Error("ValueError: zero step".into())
            )
            .is_ok()
        );
        assert!(check_answer(&error_fixture, &Answer::Error("IndexError: no".into())).is_err());
        // The same through a path: an error text inside the output tuple.
        let path_error = Fixture {
            path: vec![0],
            ..error_fixture
        };
        let tuple = Answer::Ok(Value::Tuple(vec![Value::Str("ValueError: boom".into())]));
        assert!(check_answer(&path_error, &tuple).is_ok());
        // A path projects tuple entries.
        let path_fixture = Fixture {
            path: vec![1],
            ..base(serde_json::json!(7))
        };
        let pair = Answer::Ok(Value::Tuple(vec![
            Value::Int(1.into()),
            Value::Int(7.into()),
        ]));
        assert!(check_answer(&path_fixture, &pair).is_ok());
        let list = Answer::Ok(Value::List(vec![Value::Int(7.into())]));
        let exact_list = base(serde_json::json!({"list": [{"int": "7"}]}));
        assert!(check_answer(&exact_list, &list).is_ok());
        assert!(check_answer(&base(serde_json::json!([7])), &list).is_err());
        let nested_path = Fixture {
            path: vec![0, 1],
            ..base(serde_json::json!(7))
        };
        let nested = Answer::Ok(Value::List(vec![Value::Tuple(vec![
            Value::None,
            Value::Int(7.into()),
        ])]));
        assert!(check_answer(&nested_path, &nested).is_ok());
        assert!(decode_expect(serde_json::json!({"list": [{"bytes": "00"}]})).is_err());
        // Booleans are not integers, as json.dumps told the pilot.
        let bool_fixture = Fixture {
            expect: Value::Bool(true),
            path: vec![],
            ..path_fixture
        };
        assert!(check_answer(&bool_fixture, &Answer::Ok(Value::Bool(true))).is_ok());
        assert!(check_answer(&bool_fixture, &Answer::Ok(Value::Int(1.into()))).is_err());
        // An as_sequence fixture compares a prefix of the range the reply
        // names, never a whole enormous one.
        let sequence = Fixture {
            as_sequence: true,
            ..base(serde_json::json!([5, 6]))
        };
        // range(5, 7, 1) is exactly the expected two entries.
        let exact = Answer::Ok(Value::Tuple(vec![
            Value::Int(5.into()),
            Value::Int(7.into()),
            Value::Int(1.into()),
            Value::None,
        ]));
        assert!(check_answer(&sequence, &exact).is_ok());
        // range(5, 100, 1) prefixes three entries against two expected:
        // a mismatch, computed without materializing ninety-five values.
        let longer = Answer::Ok(Value::Tuple(vec![
            Value::Int(5.into()),
            Value::Int(100.into()),
            Value::Int(1.into()),
            Value::None,
        ]));
        assert!(check_answer(&sequence, &longer).is_err());
        let wrong = Answer::Ok(Value::Tuple(vec![
            Value::Int(5.into()),
            Value::Int(6.into()),
            Value::Int(2.into()),
            Value::None,
        ]));
        assert!(check_answer(&sequence, &wrong).is_err());
        // A zero step names no range — the pilot's range() would raise —
        // so it is a plain mismatch, not a crash.
        let zero_step = Answer::Ok(Value::Tuple(vec![
            Value::Int(5.into()),
            Value::Int(7.into()),
            Value::Int(0.into()),
            Value::None,
        ]));
        assert!(check_answer(&sequence, &zero_step).is_err());
    }

    /// The pilot's first gate: the quote is the stripped cited line.
    #[test]
    fn citations_are_verified_at_their_cited_line() {
        let temp = tempfile::TempDir::with_prefix("checks-quote-").expect("a temp dir");
        let dir = temp.path();
        fs::create_dir_all(dir.join("Lib/test")).expect("a test dir");
        fs::write(dir.join("Lib/test/t.py"), "first\n  the quoted line  \n").expect("a file");
        let fixture = |source: &str, quote: &str| Fixture {
            unit: "u".into(),
            theorem: "T.u_proven".into(),
            value: fixture_value(&[("x", 1)]),
            source: source.into(),
            quote: quote.into(),
            expect: Value::Int(1.into()),
            path: vec![],
            error: false,
            as_sequence: false,
        };
        assert!(verify_quote(&fixture("t.py:2", "the quoted line"), dir, "Lib/test").is_ok());
        assert!(verify_quote(&fixture("t.py:2", "another line"), dir, "Lib/test").is_err());
        assert!(verify_quote(&fixture("t.py:9", "the quoted line"), dir, "Lib/test").is_err());
    }

    /// A fake build copies the adapter source into `built.txt`; the fake
    /// adapter answers from `built.txt`, so a mutant changes its answers
    /// exactly as a real rebuild would.
    fn mutant_fixture(dir: &Path) -> (Vec<CheckOutcome>, String) {
        fs::create_dir_all(dir.join("lean")).expect("a lean dir");
        fs::create_dir_all(dir.join("bin")).expect("a bin dir");
        let source = "decide (r.step \u{2260} 0 \u{2227}\ns.step != some 0\ncomputeRangeLengthSlow r.start r.stop r.step\n";
        fs::write(dir.join("lean").join(ADAPTER_SOURCE_FILE), source).expect("an adapter source");
        fs::write(dir.join("lean").join("orig.txt"), source).expect("the original marker");
        fs::write(dir.join("lean").join("built.txt"), source).expect("a built marker");
        fs::write(
            dir.join("bin").join("build.py"),
            r#"import shutil, sys
shutil.copyfile("lean/DiffoAdapter.lean", "lean/built.txt")
"#,
        )
        .expect("a build script");
        let mut lean = worker(
            dir,
            "lean.py",
            r#"import json, sys
built = open("lean/built.txt").read()
original = open("lean/orig.txt").read()
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "echo":
        print(json.dumps({"ok": request["value"]}))
    elif built != original:
        print(json.dumps({"rejected": "precondition"}))
    else:
        print(json.dumps({"ok": {"int": "4"}}))
"#,
        );
        let mut original = worker(
            dir,
            "driver.py",
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "echo":
        print(json.dumps({"ok": request["value"]}))
    else:
        print(json.dumps({"ok": {"int": "4"}}))
"#,
        );
        fixtures_file(
            dir,
            r#"{
                "test_root": ".",
                "fixtures": [{
                    "unit": "u", "theorem": "T.u_proven",
                    "value": {"record": {"x": {"int": "3"}}},
                    "source": "notes.md:1", "quote": "x = 3", "expect": 4
                }]
            }"#,
        );
        fs::write(dir.join("notes.md"), "x = 3\n").expect("a cited file");
        let mut outcomes = Vec::new();
        check_adapter(
            AdapterChecks {
                fixtures: load_or_default(dir),
                original_checkout: Some(dir.to_path_buf()),
                adapter_source: Some(dir.join("lean").join(ADAPTER_SOURCE_FILE)),
                lean_cwd: dir.to_path_buf(),
                adapter_build: Some(vec!["python3".to_string(), "bin/build.py".to_string()]),
                planted_errors: None,
                timeout: TIMEOUT,
                original: &mut original,
                lean: &mut lean,
            },
            &mut outcomes,
        )
        .expect("the checks run");
        let rebuilt = fs::read_to_string(dir.join("lean").join("built.txt")).expect("built");
        let restored =
            fs::read_to_string(dir.join("lean").join(ADAPTER_SOURCE_FILE)).expect("restored");
        assert_eq!(
            rebuilt, restored,
            "the restore rebuilt from the original text"
        );
        (outcomes, restored)
    }

    #[test]
    fn a_detected_mutant_passes_and_leaves_the_tree_rebuilt() {
        let temp = tempfile::TempDir::with_prefix("checks-mutant-").expect("a temp dir");
        let (outcomes, restored) = mutant_fixture(temp.path());
        assert_eq!(
            outcomes[3].verdict,
            CheckVerdict::Pass,
            "{}",
            outcomes[3].detail
        );
        assert!(
            outcomes[3].detail.contains("3 detected"),
            "{}",
            outcomes[3].detail
        );
        assert_eq!(
            restored,
            "decide (r.step \u{2260} 0 \u{2227}\ns.step != some 0\ncomputeRangeLengthSlow r.start r.stop r.step\n",
            "the tree is back to the original text"
        );
    }

    #[test]
    fn an_unnoticed_mutant_fails() {
        let temp = tempfile::TempDir::with_prefix("checks-mutant-quiet-").expect("a temp dir");
        // The fake adapter ignores the built marker: nothing can change its
        // answers, so every mutant goes unnoticed.
        let dir = temp.path();
        fs::create_dir_all(dir.join("lean")).expect("a lean dir");
        fs::create_dir_all(dir.join("bin")).expect("a bin dir");
        fs::write(
            dir.join("lean").join(ADAPTER_SOURCE_FILE),
            "decide (r.step \u{2260} 0 \u{2227}\n",
        )
        .expect("an adapter source");
        fs::write(dir.join("lean").join("built.txt"), "unused\n").expect("a marker");
        fs::write(
            dir.join("bin").join("build.py"),
            r#"import shutil
shutil.copyfile("lean/DiffoAdapter.lean", "lean/built.txt")
"#,
        )
        .expect("a build script");
        let mut lean = worker(
            dir,
            "lean.py",
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    print(json.dumps({"ok": {"int": "4"}} if request["op"] != "echo" else {"ok": request["value"]}))
"#,
        );
        let mut original = worker(dir, "driver.py", lean_script_ok());
        fixtures_file(
            dir,
            r#"{
                "test_root": ".",
                "fixtures": [{
                    "unit": "u", "theorem": "T.u_proven",
                    "value": {"record": {"x": {"int": "3"}}},
                    "source": "notes.md:1", "quote": "x = 3", "expect": 4
                }]
            }"#,
        );
        fs::write(dir.join("notes.md"), "x = 3\n").expect("a cited file");
        let mut outcomes = Vec::new();
        check_adapter(
            AdapterChecks {
                fixtures: load_or_default(dir),
                original_checkout: None,
                adapter_source: Some(dir.join("lean").join(ADAPTER_SOURCE_FILE)),
                lean_cwd: dir.to_path_buf(),
                adapter_build: Some(vec!["python3".to_string(), "bin/build.py".to_string()]),
                planted_errors: None,
                timeout: TIMEOUT,
                original: &mut original,
                lean: &mut lean,
            },
            &mut outcomes,
        )
        .expect("the checks run");
        assert_eq!(
            outcomes[3].verdict,
            CheckVerdict::Fail,
            "{}",
            outcomes[3].detail
        );
    }

    #[test]
    fn no_applicable_pattern_skips_the_mutants() {
        let temp = tempfile::TempDir::with_prefix("checks-mutant-skip-").expect("a temp dir");
        let dir = temp.path();
        fs::create_dir_all(dir.join("lean")).expect("a lean dir");
        fs::create_dir_all(dir.join("bin")).expect("a bin dir");
        fs::write(
            dir.join("lean").join(ADAPTER_SOURCE_FILE),
            "nothing to flip\n",
        )
        .expect("an adapter source");
        fs::write(dir.join("bin").join("build.py"), "pass\n").expect("a build script");
        let mut lean = worker(
            dir,
            "lean.py",
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    print(json.dumps({"ok": {"int": "4"}} if request["op"] != "echo" else {"ok": request["value"]}))
"#,
        );
        let mut original = worker(dir, "driver.py", lean_script_ok());
        let mut outcomes = Vec::new();
        check_adapter(
            AdapterChecks {
                fixtures: load_or_default(dir),
                original_checkout: None,
                adapter_source: Some(dir.join("lean").join(ADAPTER_SOURCE_FILE)),
                lean_cwd: dir.to_path_buf(),
                adapter_build: Some(vec!["python3".to_string(), "bin/build.py".to_string()]),
                planted_errors: None,
                timeout: TIMEOUT,
                original: &mut original,
                lean: &mut lean,
            },
            &mut outcomes,
        )
        .expect("the checks run");
        assert_eq!(outcomes[3].verdict, CheckVerdict::Skip);
        assert!(outcomes[3].detail.contains("none of the 3 rewrites"));
    }

    fn lean_script_ok() -> &'static str {
        r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    print(json.dumps({"ok": {"int": "4"}} if request["op"] != "echo" else {"ok": request["value"]}))
"#
    }

    /// The fake generator for restriction and submit tests: one budget, one
    /// checked restriction, one documented one.
    fn restriction_generator(dir: &Path) -> Worker {
        fs::write(
            dir.join("quoted.txt"),
            "The port must reject negative x.\n\ndef validate_x(x):\n    must reject negative x\n",
        )
        .expect("a cited file");
        worker(
            dir,
            "gen.py",
            r#"import json, sys
RESTRICTIONS = [
    {"id": "x_budget", "kind": "budget", "source": "policy", "quote": "x <= 9", "units": ["u"]},
    {"id": "x_nonneg", "kind": "checked", "source": "objects.c:41", "quote": "x >= 0", "units": ["u"]},
    {"id": "x_text", "kind": "documented", "source": "quoted.txt:validate_x",
     "quote": "must reject negative x", "units": ["u"]},
]
def holds(x):
    return {"x_budget": x <= 9, "x_nonneg": x >= 0, "x_text": True}
for line in sys.stdin:
    request = json.loads(line)
    op = request["op"]
    if op == "describe":
        print(json.dumps({"restrictions": RESTRICTIONS}))
    elif op == "check":
        x = int(request["value"].get("record", {}).get("x", {}).get("int", "0"))
        print(json.dumps({"holds": holds(x)}))
    elif op == "violate":
        print(json.dumps({"samples": [{"record": {"x": {"int": "-1"}}}]}))
    else:
        print(json.dumps({"protocol_error": "unknown op"}))
"#,
        )
    }

    #[test]
    fn checked_and_documented_restrictions_confirm() {
        let temp = tempfile::TempDir::with_prefix("checks-restrictions-").expect("a temp dir");
        let dir = temp.path();
        let target = target(dir);
        let mut generator = restriction_generator(dir);
        // The driver rejects the witness: the restriction is enforced.
        let mut original = worker(
            dir,
            "driver.py",
            r#"import json, sys
for line in sys.stdin:
    x = int(json.loads(line)["value"]["record"]["x"]["int"])
    print(json.dumps({"error": "ValueError: negative"} if x < 0 else {"ok": {"int": str(x)}}))
"#,
        );
        let units = [CheckUnit {
            name: "u",
            theorem: "T.u_proven",
        }];
        let (outcome, report) = check_restrictions(
            &units,
            &mut generator,
            &mut original,
            Some(dir),
            &target.policy,
            TIMEOUT,
        )
        .expect("the check runs");
        assert_eq!(outcome.verdict, CheckVerdict::Pass, "{}", outcome.detail);
        assert_eq!(report["confirmed"], true);
        assert_eq!(report["checks"][0]["restriction"], "x_nonneg");
        assert_eq!(report["checks"][0]["confirmed"], true);
        assert_eq!(
            report["checks"][0]["outcome"],
            serde_json::json!({"error": "ValueError: negative"})
        );
        assert_eq!(report["documented"][0]["restriction"], "x_text");
        assert_eq!(report["documented"][0]["found"], true);
    }

    #[test]
    fn an_accepted_answer_confirms_only_through_the_quote() {
        let temp = tempfile::TempDir::with_prefix("checks-restrictions-ok-").expect("a temp dir");
        let dir = temp.path();
        let target = target(dir);
        let mut generator = restriction_generator(dir);
        // The driver accepts the witness and its output carries the
        // restriction's cited message: confirmed, the search-unit way.
        let mut original = worker(
            dir,
            "driver.py",
            r#"import json, sys
for line in sys.stdin:
    x = int(json.loads(line)["value"]["record"]["x"]["int"])
    if x < 0:
        print(json.dumps({"ok": {"tuple": [{"str": "ValueError: x >= 0"}]}}))
    else:
        print(json.dumps({"ok": {"int": str(x)}}))
"#,
        );
        let units = [CheckUnit {
            name: "u",
            theorem: "T.u_proven",
        }];
        let (outcome, report) = check_restrictions(
            &units,
            &mut generator,
            &mut original,
            Some(dir),
            &target.policy,
            TIMEOUT,
        )
        .expect("the check runs");
        assert_eq!(outcome.verdict, CheckVerdict::Pass, "{}", outcome.detail);
        assert_eq!(report["checks"][0]["confirmed"], true);
    }

    #[test]
    fn an_unenforced_restriction_and_a_missing_quote_fail() {
        let temp = tempfile::TempDir::with_prefix("checks-restrictions-bad-").expect("a temp dir");
        let dir = temp.path();
        let target = target(dir);
        let mut generator = restriction_generator(dir);
        // The driver accepts the witness and says nothing the restriction
        // cited: not confirmed; and the documented quote is not in the file
        // the fake generator cites under a checkout that does not exist.
        let mut original = worker(
            dir,
            "driver.py",
            r#"import json, sys
for line in sys.stdin:
    print(json.dumps({"ok": {"int": "5"}}))
"#,
        );
        let units = [CheckUnit {
            name: "u",
            theorem: "T.u_proven",
        }];
        let (outcome, report) = check_restrictions(
            &units,
            &mut generator,
            &mut original,
            None,
            &target.policy,
            TIMEOUT,
        )
        .expect("the check runs");
        assert_eq!(outcome.verdict, CheckVerdict::Fail);
        assert_eq!(report["confirmed"], false);
        assert_eq!(report["checks"][0]["confirmed"], false);
        assert_eq!(report["documented"][0]["found"], false);
    }

    #[test]
    fn a_driver_incident_is_infrastructure_not_a_verdict() {
        let temp =
            tempfile::TempDir::with_prefix("checks-restrictions-crash-").expect("a temp dir");
        let dir = temp.path();
        let target = target(dir);
        let mut generator = restriction_generator(dir);
        let mut original = worker(dir, "driver.py", "import sys\nsys.exit(3)\n");
        let units = [CheckUnit {
            name: "u",
            theorem: "T.u_proven",
        }];
        let (outcome, report) = check_restrictions(
            &units,
            &mut generator,
            &mut original,
            None,
            &target.policy,
            TIMEOUT,
        )
        .expect("the check runs");
        assert_eq!(outcome.verdict, CheckVerdict::Fail);
        assert!(
            outcome.detail.contains("infrastructure"),
            "{}",
            outcome.detail
        );
        assert!(report["checks"][0]["confirmed"] != true);
    }

    // ---- submit ----

    fn submit_over(dir: &Path, driver_script: &str, value: &str) -> Result<Submitted, ChecksError> {
        let target = target(dir);
        let mut generator = restriction_generator(dir);
        let mut original = worker(dir, "driver.py", driver_script);
        let mut lean = worker(
            dir,
            "lean.py",
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "check_q":
        print(json.dumps({"q": "holds"}))
    else:
        print(json.dumps({"ok": {"int": "4"}}))
"#,
        );
        submit(
            SubmitParams {
                input: value,
                unit: CheckUnit {
                    name: "u",
                    theorem: "T.u_proven",
                },
                generator_name: "primary",
                policy: &target.policy,
                timeout: TIMEOUT,
            },
            &mut generator,
            &mut original,
            &mut lean,
        )
    }

    #[test]
    fn a_submitted_value_classifies() {
        let temp = tempfile::TempDir::with_prefix("checks-submit-").expect("a temp dir");
        let submitted = submit_over(
            temp.path(),
            r#"import json, sys
for line in sys.stdin:
    x = int(json.loads(line)["value"]["record"]["x"]["int"])
    print(json.dumps({"error": "ValueError: zero"} if x == 0 else {"ok": {"int": str(x)}}))
"#,
            r#"{"record": {"x": {"int": "3"}}}"#,
        )
        .expect("the submit runs");
        assert!(submitted.classified);
        assert!(
            submitted
                .row
                .contains(r#""id":1,"source":"submitted","batch":null,"#),
            "{}",
            submitted.row
        );
        assert!(submitted.row.contains(r#""cell":"accepted_covered""#));
    }

    #[test]
    fn the_budget_gate_omits_before_any_worker_sees_the_value() {
        let temp = tempfile::TempDir::with_prefix("checks-submit-budget-").expect("a temp dir");
        let submitted = submit_over(
            temp.path(),
            "import sys\nsys.exit(3)\n", // a driver that would crash if asked
            r#"{"record": {"x": {"int": "10"}}}"#,
        )
        .expect("the submit runs");
        assert!(!submitted.classified);
        assert!(
            submitted.row.contains(r#""omitted":"x_budget""#),
            "{}",
            submitted.row
        );
        // The worker never answered, so the row carries no original at all.
        assert!(!submitted.row.contains(r#""original""#));
    }

    #[test]
    fn the_drivers_own_budget_omits_with_the_original() {
        let temp = tempfile::TempDir::with_prefix("checks-submit-driver-").expect("a temp dir");
        let submitted = submit_over(
            temp.path(),
            r#"import json, sys
for line in sys.stdin:
    x = int(json.loads(line)["value"]["record"]["x"]["int"])
    print(json.dumps({"rejected": "budget"} if x == 9 else {"ok": {"int": str(x)}}))
"#,
            r#"{"record": {"x": {"int": "9"}}}"#,
        )
        .expect("the submit runs");
        assert!(!submitted.classified);
        assert!(
            submitted.row.contains(r#""omitted":"driver_budget""#),
            "{}",
            submitted.row
        );
        assert!(
            submitted
                .row
                .contains(r#""original":{"rejected":"budget"}"#)
        );
    }

    #[test]
    fn an_incident_row_exits_unclean() {
        let temp = tempfile::TempDir::with_prefix("checks-submit-crash-").expect("a temp dir");
        let submitted = submit_over(
            temp.path(),
            "import sys\nsys.exit(3)\n",
            r#"{"record": {"x": {"int": "3"}}}"#,
        )
        .expect("the submit runs");
        assert!(!submitted.classified);
        assert!(submitted.row.contains(r#""incident""#), "{}", submitted.row);
    }

    /// Without the checkout or the test root the citations cannot be
    /// verified, and check 3 fails — never passes.
    #[test]
    fn unverifiable_citations_fail_check_three() {
        let run = |with_test_root: bool, checkout: Option<PathBuf>| {
            let temp = tempfile::TempDir::with_prefix("checks-citations-").expect("a temp dir");
            let dir = temp.path();
            let mut file = serde_json::json!({
                "fixtures": [{
                    "unit": "u", "theorem": "T.u_proven",
                    "value": {"record": {"x": {"int": "3"}}},
                    "source": "notes.md:1", "quote": "x = 3", "expect": 4
                }]
            });
            if with_test_root {
                file["test_root"] = serde_json::json!(".");
            }
            fixtures_file(dir, &serde_json::to_string(&file).expect("json"));
            fs::write(dir.join("notes.md"), "x = 3\n").expect("a cited file");
            let mut original = worker(dir, "driver.py", lean_script_ok());
            let mut lean = worker(dir, "lean.py", lean_script_ok());
            let mut outcomes = Vec::new();
            check_adapter(
                AdapterChecks {
                    fixtures: load_or_default(dir),
                    original_checkout: checkout,
                    adapter_source: None,
                    lean_cwd: dir.to_path_buf(),
                    adapter_build: None,
                    planted_errors: None,
                    timeout: TIMEOUT,
                    original: &mut original,
                    lean: &mut lean,
                },
                &mut outcomes,
            )
            .expect("the checks run");
            outcomes.remove(2)
        };
        // The fixture file names no test root.
        let outcome = run(false, Some(PathBuf::from("/nonexistent-checkout")));
        assert_eq!(outcome.verdict, CheckVerdict::Fail, "{}", outcome.detail);
        assert!(
            outcome
                .detail
                .contains("cannot verify the citations: the fixture file names no test_root"),
            "{}",
            outcome.detail
        );
        // The manifest names no original checkout, though the file does
        // name a test root.
        let outcome = run(true, None);
        assert_eq!(outcome.verdict, CheckVerdict::Fail, "{}", outcome.detail);
        assert!(
            outcome
                .detail
                .contains("cannot verify the citations: the manifest names no original.checkout"),
            "{}",
            outcome.detail
        );
    }

    /// A worker that crashes during a mutant battery is an infrastructure
    /// failure for that mutant, recorded with it — never counted as
    /// detection.
    #[test]
    fn a_worker_incident_during_a_mutant_battery_fails_without_detection() {
        let temp = tempfile::TempDir::with_prefix("checks-mutant-crash-").expect("a temp dir");
        let dir = temp.path();
        fs::create_dir_all(dir.join("lean")).expect("a lean dir");
        fs::create_dir_all(dir.join("bin")).expect("a bin dir");
        let source = "decide (r.step \u{2260} 0 \u{2227}\n";
        fs::write(dir.join("lean").join(ADAPTER_SOURCE_FILE), source).expect("an adapter source");
        fs::write(dir.join("lean").join("orig.txt"), source).expect("the original marker");
        fs::write(dir.join("lean").join("built.txt"), source).expect("a built marker");
        fs::write(
            dir.join("bin").join("build.py"),
            r#"import shutil
shutil.copyfile("lean/DiffoAdapter.lean", "lean/built.txt")
"#,
        )
        .expect("a build script");
        // The fake adapter crashes whenever its build differs from the
        // original: every mutant battery is an incident.
        let mut lean = worker(
            dir,
            "lean.py",
            r#"import json, sys
built = open("lean/built.txt").read()
original = open("lean/orig.txt").read()
if built != original:
    sys.exit(3)
for line in sys.stdin:
    request = json.loads(line)
    print(json.dumps({"ok": {"int": "4"}} if request["op"] != "echo" else {"ok": request["value"]}))
"#,
        );
        let mut original = worker(dir, "driver.py", lean_script_ok());
        fixtures_file(
            dir,
            r#"{
                "test_root": ".",
                "fixtures": [{
                    "unit": "u", "theorem": "T.u_proven",
                    "value": {"record": {"x": {"int": "3"}}},
                    "source": "notes.md:1", "quote": "x = 3", "expect": 4
                }]
            }"#,
        );
        fs::write(dir.join("notes.md"), "x = 3\n").expect("a cited file");
        let mut outcomes = Vec::new();
        check_adapter(
            AdapterChecks {
                fixtures: load_or_default(dir),
                original_checkout: Some(dir.to_path_buf()),
                adapter_source: Some(dir.join("lean").join(ADAPTER_SOURCE_FILE)),
                lean_cwd: dir.to_path_buf(),
                adapter_build: Some(vec!["python3".to_string(), "bin/build.py".to_string()]),
                planted_errors: None,
                timeout: TIMEOUT,
                original: &mut original,
                lean: &mut lean,
            },
            &mut outcomes,
        )
        .expect("the checks run");
        assert_eq!(
            outcomes[3].verdict,
            CheckVerdict::Fail,
            "{}",
            outcomes[3].detail
        );
        assert!(
            outcomes[3]
                .detail
                .contains("the worker failed during the battery"),
            "{}",
            outcomes[3].detail
        );
        assert!(
            !outcomes[3].detail.contains("detected;"),
            "an incident is not detection: {}",
            outcomes[3].detail
        );
        // The tree came back: the guard still restores after the incidents.
        assert_eq!(
            fs::read_to_string(dir.join("lean").join(ADAPTER_SOURCE_FILE)).expect("restored"),
            source
        );
    }

    /// A restore that cannot be verified is an error the check reports,
    /// never a pass: the write fails outright for a directory in place of
    /// the file.
    #[test]
    fn a_failing_restore_is_reported() {
        let temp = tempfile::TempDir::with_prefix("checks-restore-").expect("a temp dir");
        let path = temp.path().join("adapter-source");
        fs::create_dir_all(&path).expect("a directory where the file would be");
        let mut guard = RestoreGuard {
            path,
            text: "original\n".into(),
            done: false,
        };
        assert!(guard.restore().is_err());
        // A successful restore is verifiable and marks the guard done.
        let path = temp.path().join("adapter-source-file");
        fs::write(&path, "mutated\n").expect("a mutated file");
        let mut guard = RestoreGuard {
            path,
            text: "original\n".into(),
            done: false,
        };
        guard.restore().expect("the restore lands");
        assert_eq!(
            fs::read_to_string(temp.path().join("adapter-source-file")).expect("read"),
            "original\n"
        );
    }

    /// A documented quote is searched at or after the cited anchor, in the
    /// pilot's file:function style; a quote only before the anchor, or an
    /// anchor the file lacks, fails the citation.
    #[test]
    fn documented_quotes_are_searched_at_and_after_the_anchor() {
        let temp = tempfile::TempDir::with_prefix("checks-anchor-").expect("a temp dir");
        let dir = temp.path();
        fs::create_dir_all(dir.join("docs")).expect("a checkout");
        // The quote appears after the anchor: found.
        fs::write(
            dir.join("docs/manual.c"),
            "int slice_step(void) {\n    must reject zero steps\n}\n",
        )
        .expect("a cited file");
        let restriction = |source: &str| Restriction {
            id: "doc".into(),
            kind: RestrictionKind::Documented,
            source: source.into(),
            quote: Some("must reject zero steps".into()),
            units: None,
        };
        let record = documented_record(&restriction("docs/manual.c:slice_step"), Some(dir));
        assert_eq!(record["found"], true);
        // The same quote only before the anchor: not found, even though it
        // is in the file.
        fs::write(
            dir.join("docs/manual.c"),
            "must reject zero steps first\nint slice_step(void) {}\n",
        )
        .expect("a cited file");
        let record = documented_record(&restriction("docs/manual.c:slice_step"), Some(dir));
        assert_eq!(record["found"], false);
        assert!(
            record["reason"]
                .as_str()
                .expect("a reason")
                .contains("does not appear at or after the anchor")
        );
        // An anchor the file lacks fails the citation itself.
        let record = documented_record(&restriction("docs/manual.c:nowhere"), Some(dir));
        assert_eq!(record["found"], false);
        assert!(
            record["reason"]
                .as_str()
                .expect("a reason")
                .contains("the cited anchor"),
        );
        // A citation without an anchor — no colon, or an empty one — fails
        // rather than degrading to a whole-file search.
        fs::write(dir.join("docs/manual.c"), "must reject zero steps\\n").expect("a cited file");
        let record = documented_record(&restriction("docs/manual.c"), Some(dir));
        assert_eq!(record["found"], false);
        assert!(
            record["reason"]
                .as_str()
                .expect("a reason")
                .contains("the citation names no anchor"),
        );
        let record = documented_record(&restriction("docs/manual.c:"), Some(dir));
        assert_eq!(record["found"], false);
        assert!(
            record["reason"]
                .as_str()
                .expect("a reason")
                .contains("the citation names no anchor"),
        );
    }

    /// A worker that cannot start is a configuration error: it stops the
    /// check with `ChecksError::Spawn` instead of failing a restriction.
    #[test]
    fn a_worker_that_cannot_start_is_a_config_error() {
        let temp = tempfile::TempDir::with_prefix("checks-spawn-").expect("a temp dir");
        let dir = temp.path();
        let target = target(dir);
        let mut generator = restriction_generator(dir);
        let mut original = Worker::new(["definitely-not-a-real-program-xyz"], dir);
        let units = [CheckUnit {
            name: "u",
            theorem: "T.u_proven",
        }];
        let outcome = check_restrictions(
            &units,
            &mut generator,
            &mut original,
            Some(dir),
            &target.policy,
            TIMEOUT,
        );
        assert!(matches!(outcome, Err(ChecksError::Spawn { role, .. }) if role == "driver"));
    }

    /// A mutant whose build fails leaves the original source on disk —
    /// verified — and check 4 fails with the restore verified and the
    /// rebuild still run.
    #[test]
    fn a_failed_build_restores_and_fails() {
        let temp = tempfile::TempDir::with_prefix("checks-mutant-buildfail-").expect("a temp dir");
        let dir = temp.path();
        fs::create_dir_all(dir.join("lean")).expect("a lean dir");
        fs::create_dir_all(dir.join("bin")).expect("a bin dir");
        let source = "decide (r.step \u{2260} 0 \u{2227}\n";
        fs::write(dir.join("lean").join(ADAPTER_SOURCE_FILE), source).expect("an adapter source");
        fs::write(dir.join("lean").join("orig.txt"), source).expect("the original marker");
        fs::write(dir.join("lean").join("built.txt"), source).expect("a built marker");
        // The fake build fails exactly when the source is mutated, as a
        // build whose mutant does not compile would.
        fs::write(
            dir.join("bin").join("build.py"),
            r#"import sys
mutated = "decide (r.step = 0" in open("lean/DiffoAdapter.lean").read()
raise SystemExit(1 if mutated else 0)
"#,
        )
        .expect("a failing build script");
        let mut lean = worker(dir, "lean.py", lean_script_ok());
        let mut original = worker(dir, "driver.py", lean_script_ok());
        fixtures_file(
            dir,
            r#"{
                "test_root": ".",
                "fixtures": [{
                    "unit": "u", "theorem": "T.u_proven",
                    "value": {"record": {"x": {"int": "3"}}},
                    "source": "notes.md:1", "quote": "x = 3", "expect": 4
                }]
            }"#,
        );
        fs::write(dir.join("notes.md"), "x = 3\n").expect("a cited file");
        let mut outcomes = Vec::new();
        check_adapter(
            AdapterChecks {
                fixtures: load_or_default(dir),
                original_checkout: Some(dir.to_path_buf()),
                adapter_source: Some(dir.join("lean").join(ADAPTER_SOURCE_FILE)),
                lean_cwd: dir.to_path_buf(),
                adapter_build: Some(vec!["python3".to_string(), "bin/build.py".to_string()]),
                planted_errors: None,
                timeout: TIMEOUT,
                original: &mut original,
                lean: &mut lean,
            },
            &mut outcomes,
        )
        .expect("the checks run");
        assert_eq!(
            outcomes[3].verdict,
            CheckVerdict::Fail,
            "{}",
            outcomes[3].detail
        );
        assert!(
            outcomes[3]
                .detail
                .contains("the mutated adapter did not build"),
            "{}",
            outcomes[3].detail
        );
        // The restore is explicit and verified on the failure path too: the
        // file is the original, and the check rebuilt it.
        assert_eq!(
            fs::read_to_string(dir.join("lean").join(ADAPTER_SOURCE_FILE)).expect("restored"),
            source
        );
        assert!(
            outcomes[3].detail.contains("the restored adapter rebuilt"),
            "{}",
            outcomes[3].detail
        );
    }

    /// The callers share `Description::decode`'s strictness but name their
    /// own incident: a generator whose describe reply carries a restriction
    /// of an unknown kind is infrastructure, reason `invalid_description`.
    #[test]
    fn an_invalid_description_is_a_generator_incident() {
        let temp = tempfile::TempDir::with_prefix("checks-describe-bad-").expect("a temp dir");
        let dir = temp.path();
        let target = target(dir);
        let mut generator = worker(
            dir,
            "gen.py",
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "describe":
        print(json.dumps({"restrictions": [
            {"id": "x", "kind": "checkedd", "source": "objects.c:1"},
        ]}))
    else:
        print(json.dumps({"protocol_error": "unknown op"}))
"#,
        );
        let mut original = worker(dir, "driver.py", lean_script_ok());
        let units = [CheckUnit {
            name: "u",
            theorem: "T.u_proven",
        }];
        let (outcome, report) = check_restrictions(
            &units,
            &mut generator,
            &mut original,
            Some(dir),
            &target.policy,
            TIMEOUT,
        )
        .expect("the check runs");
        assert_eq!(outcome.verdict, CheckVerdict::Fail);
        assert!(
            outcome.detail.contains("u: invalid_description"),
            "{}",
            outcome.detail
        );
        assert_eq!(report["checks"], serde_json::json!([]));
    }

    /// The load-time shape rules: an as_sequence fixture whose expect is
    /// not an array is refused when the file loads, never at compare time.
    #[test]
    fn a_fixture_file_rejects_an_as_sequence_expect_that_is_not_an_array() {
        let temp = tempfile::TempDir::with_prefix("checks-load-shapes-").expect("a temp dir");
        let dir = temp.path();
        fixtures_file(
            dir,
            r#"{
                "fixtures": [{
                    "unit": "u", "theorem": "T.u_proven",
                    "value": {"record": {"x": {"int": "3"}}},
                    "source": "notes.md:1", "quote": "x = 3",
                    "expect": 5, "as_sequence": true
                }]
            }"#,
        );
        let error = AdapterFixtures::load(dir).expect_err("the file is refused");
        assert!(
            error.contains("an as_sequence fixture's expect is a list of integers"),
            "{error}"
        );
    }

    #[test]
    fn unparsable_and_unshaped_input_omits() {
        let temp = tempfile::TempDir::with_prefix("checks-submit-bad-").expect("a temp dir");
        let dir = temp.path();
        let submitted = submit_over(dir, "import sys\nsys.exit(3)\n", "not json").expect("runs");
        assert!(submitted.row.contains(r#""omitted":"invalid_json""#));
        let submitted = submit_over(dir, "import sys\nsys.exit(3)\n", "[1,2]").expect("runs");
        assert!(submitted.row.contains(r#""omitted":"invalid_input""#));
    }
}
