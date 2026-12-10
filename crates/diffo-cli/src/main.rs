//! `prepare` builds a supported local project; `start` runs its fuzz
//! campaign and reports the first semantic inconsistency as it is observed.
//! `run`, `report`, and `replay` are the lower-level evidence commands.
//!
//! `run` executes a differential testing campaign on `diffo-core`'s typed
//! messages, writing exclusive-create JSONL evidence plus a summary JSON file.
//! `--mode random` draws reproducible batches from the generator and shrinks
//! observed discrepancies. `--mode fuzz` runs the coverage-guided LibAFL
//! fuzzer (`diffo-fuzz`): the same rows and the same
//! summary schema, `count` counting executions beyond the seeds in both
//! modes, and no reduction pass — a finding the fuzzer observes is
//! recorded with its smallest row and left for a random campaign (or
//! `diffo replay`) to reduce.

use std::collections::BTreeMap;
use std::io::{self, BufRead, Write};
use std::num::NonZeroU64;
use std::path::{Path, PathBuf};
use std::process::Command as Process;
use std::time::Duration;

use clap::{Args, Parser, Subcommand, ValueEnum};
use clap::builder::TypedValueParser as _;
use diffo_fuzz::FuzzBudget;

use diffo_core::campaign::{self, CampaignError, JsonlLog, RunParams, run_campaign};
use diffo_core::checks::Submitted;
use diffo_core::config::{Manifest, Target};
use diffo_core::finding::{self, Finding, OrderedMap};
use diffo_core::message::Answer;

fn main() {
    std::process::exit(match Cli::parse().command {
        Command::CheckInputTypes { independent, driver } => packet_tool(
            "input_types.py",
            [
                "compare".into(),
                "--independent".into(),
                independent.into_os_string(),
                "--driver".into(),
                driver.into_os_string(),
            ],
        ),
        Command::Prepare { project, output, discover, auto, abi } => {
            let script = if auto {
                "auto_prepare.py"
            } else if discover {
                "discover_pairs.py"
            } else {
                "prepare.py"
            };
            let args = [
                absolute(&project).into_os_string(),
                "--output".into(),
                absolute(&output).into_os_string(),
            ];
            packet_tool(script, args.into_iter().chain(abi.into_iter().flat_map(|value| ["--abi".into(), value.into()])))
        }
        Command::Start(args) => start(args),
        Command::Run(args) => run(args, None),
        Command::Report(args) => report(args),
        Command::Replay(args) => replay(args),
        Command::CheckAdapter(args) => check_adapter(args),
        Command::CheckDriver(DriverCheck::Examples(args)) => check_driver_examples(args),
        Command::CheckRestrictions(args) => check_restrictions(args),
        Command::Submit { args, jsonl } => submit(args, Submission::Values { jsonl }),
        Command::Preflight(args) => submit(args, Submission::Preflight),
    });
}

fn packet_tool(script: &str, args: impl IntoIterator<Item = std::ffi::OsString>) -> i32 {
    // Run a trusted Diffo checkout's script, never Python from the target.
    let path = match agents_script(script) {
        Ok(path) => path,
        Err(message) => return config_error(message),
    };
    let mut command = Process::new("python3");
    command.args(["-E", "-s"]).arg(path).args(args);
    if matches!(script, "prepare.py" | "auto_prepare.py") {
        match std::env::current_exe() {
            Ok(executable) => command.env("DIFFO_CLI", executable),
            Err(error) => return config_error(format!("could not locate diffo for preflight: {error}")),
        };
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        config_error(format!("could not execute {script}: {}", command.exec()))
    }
    #[cfg(not(unix))]
    match command.status() {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => config_error(format!("could not execute {script}: {error}")),
    }
}

/// `agents/<script>` in the Diffo checkout named by `DIFFO_HOME`, else in the
/// checkout this binary was built in. A `diffo` installed from crates.io was
/// built in no checkout, so it needs `DIFFO_HOME`.
fn agents_script(script: &str) -> Result<PathBuf, String> {
    let home = std::env::var_os("DIFFO_HOME").filter(|home| !home.is_empty());
    let root = match &home {
        Some(home) => absolute(Path::new(home)),
        None => Path::new(env!("CARGO_MANIFEST_DIR")).join("../.."),
    };
    let path = root.join("agents").join(script);
    if path.is_file() {
        return Ok(path);
    }
    Err(match home {
        Some(_) => format!(
            "DIFFO_HOME={} is not a Diffo checkout: {} is missing",
            root.display(),
            path.display()
        ),
        None => format!(
            "agents/{script} not found: this diffo was not built in a Diffo checkout. \
             Clone https://github.com/pae-labs/Diffo at tag v{}, run `uv sync --frozen` \
             there, and set DIFFO_HOME to that directory",
            env!("CARGO_PKG_VERSION")
        ),
    })
}

#[derive(Parser)]
#[command(
    name = "diffo",
    version,
    about = "Differential testing of a project against its formal model",
    after_help = "Run `diffo <command> --help` for a command's arguments."
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Report inputs the driver's schema excludes from the independent generator schema.
    CheckInputTypes {
        #[arg(long)]
        independent: PathBuf,
        #[arg(long)]
        driver: PathBuf,
    },
    /// Build a qualified bundle from trusted local sources; choose --auto for recipe-free onboarding.
    #[command(after_help = "Examples:\n  diffo prepare ./project --auto --output ready\n  diffo start ready --output run --seed 17 --count 100\n\nDefault: use a registered revision recipe. --auto and --discover send committed source excerpts to Codex; only use sources you may share. Output must be a new directory. A failed prepare does not publish prepared.json. Runs the scripts of the Diffo checkout in DIFFO_HOME, else of the checkout diffo was built in.")]
    Prepare {
        /// Local Git repository; automatic discovery reads committed sources at HEAD, not working-tree edits.
        project: PathBuf,
        /// New directory for the bundle or discovery report.
        #[arg(long)]
        output: PathBuf,
        /// Send source snippets to Codex for pairing only; no build, execution, or runnable bundle.
        #[arg(long)]
        discover: bool,
        /// Discover a supported source/Lean pair, generate and qualify workers; never fall back to a recipe.
        #[arg(long, conflicts_with = "discover")]
        auto: bool,
        /// Require a supported signature; without this filter, use the highest-ranked supported pair.
        #[arg(long, requires = "auto", value_parser = ["word32", "text-option", "i32-f64", "u64-bezout", "f64-digits-out", "julia-int8-pair", "interval-set-trace", "cyclic-constraint-rows"])]
        abi: Option<String>,
    },
    /// Fuzz a trusted local prepare directory; print the first finding as its row is recorded.
    #[command(after_help = "Exit codes: 0 clean evidence (with or without findings), \
     1 failed campaign or incomplete evidence, 2 bad invocation or configuration.")]
    Start(StartArgs),
    /// Run a campaign: the boundary seeds and then random draws or, with
    /// `--mode fuzz`, coverage-guided executions; one JSONL row and one
    /// summary per unit, in the pilot's formats.
    #[command(after_help = "Exit codes: 0 clean evidence, 1 unclean evidence \
     (an incident, a generator incident or an invalid input; in random \
     mode also an incomplete reduction), 2 bad invocation or \
     configuration.")]
    Run(RunArgs),
    /// Aggregate the summaries under a run directory into tables.
    Report(ReportArgs),
    /// Rerun a finding's reproduction files in fresh processes.
    Replay(ReplayArgs),
    /// The four adapter checks: codec, determinism, the target's own test
    /// examples, and planted mutants.
    #[command(after_help = "Exit codes: 0 every check passed or was \
     skipped for a stated reason, 1 a check failed, 2 bad invocation or \
     configuration.")]
    CheckAdapter(FixtureCheckArgs),
    /// Check the original-side driver independently of the Lean adapter.
    #[command(subcommand)]
    CheckDriver(DriverCheck),
    /// Confirm each checked restriction against the original, and each
    /// documented quote at its cited place.
    #[command(after_help = "Exit codes: 0 all confirmed, 1 unconfirmed or \
     an infrastructure failure, 2 bad invocation or configuration.")]
    CheckRestrictions(CheckRestrictionsArgs),
    /// Run submitted values through the budget gate, both sides, `check_q`
    /// and the table; print each row as JSON.
    #[command(after_help = "Exit codes: 0 all values classified, 1 at least \
     one did not (an omission or an incident), 2 bad invocation or configuration.")]
    Submit {
        #[command(flatten)]
        args: SubmitArgs,
        /// Read one input per stdin line and emit rows in order, reusing workers.
        /// Each row keeps the single-submit id (1); match rows by line number.
        #[arg(long)]
        jsonl: bool,
    },
    /// Check one known-good fixture from stdin against both workers. Supply
    /// {"value": TAGGED_VALUE, "expected": {"ok": TAGGED_VALUE}}.
    #[command(after_help = "Exit codes: 0 both workers returned the expected output \
     and the classifier agreed, 1 the fixture failed, 2 bad fixture or configuration.")]
    Preflight(SubmitArgs),
}

#[derive(Args)]
struct StartArgs {
    /// Directory created by `diffo prepare`; its manifest names executable workers.
    prepared_dir: PathBuf,
    /// New run evidence directory (the prepared bundle is reusable).
    #[arg(long)]
    output: PathBuf,
    /// Seed for the fuzz mutator.
    #[arg(long, default_value_t = 17)]
    seed: u64,
    /// Mutation observations after the boundary seeds (default: 100; zero runs only seeds).
    #[arg(long, conflicts_with = "duration_secs")]
    count: Option<u64>,
    /// Mutate for this many wall-clock seconds after seeding; finish any in-flight observation.
    #[arg(long)]
    duration_secs: Option<NonZeroU64>,
    /// Total seconds per input across all its requests.
    #[arg(long, default_value_t = 5.0)]
    timeout: f64,
}

#[derive(Args)]
struct RunArgs {
    /// The target directory holding `diffo.toml` and `compare.toml`.
    #[arg(long)]
    target: PathBuf,
    /// The unit's short name, as a `[[unit]]` names it.
    #[arg(long)]
    unit: String,
    /// The generator's name, as `[generators]` names it.
    #[arg(long, default_value = "primary")]
    generator: String,
    /// What draws the inputs beyond the seeds.
    #[arg(long, value_enum, default_value_t = Mode::Random)]
    mode: Mode,
    /// Retain inputs that hit new Lean edges as well as new outcome pairs (Linux fuzz mode).
    #[arg(long)]
    lean_coverage: bool,
    /// Random draws, or with `--mode fuzz` executions, in addition to the
    /// boundary seeds: the same budget in both modes.
    #[arg(long = "count", value_name = "COUNT", default_value = "100000",
          value_parser = clap::value_parser!(u64).map(FuzzBudget::Count))]
    budget: FuzzBudget,
    /// Seeds the per-batch draws in random mode (SplitMix64) and the
    /// mutator's RNG in fuzz mode.
    #[arg(long, default_value_t = 17)]
    seed: u64,
    /// Directory for `<generator>/<unit>.jsonl.gz` and
    /// `<generator>/<unit>.summary.json`.
    #[arg(long)]
    output: PathBuf,
    /// Total seconds per input across all its requests.
    #[arg(long, default_value_t = 5.0)]
    timeout: f64,
}

/// The two ways `run` draws its inputs beyond the seeds.
#[derive(ValueEnum, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Batch draws from the generator, with automatic shrinking.
    Random,
    /// LibAFL fuzzer: havoc-mutated corpus entries through the generator's
    /// `fuzz` op, steered by outcome-kind pairs.
    Fuzz,
}

#[derive(Args)]
struct ReportArgs {
    /// A directory of runs; scanned for `<unit>.summary.json` files.
    #[arg(long)]
    output: PathBuf,
}

#[derive(Args)]
struct ReplayArgs {
    /// A finding directory: `finding.json`, `repro.py`, `Repro.lean`,
    /// `Finding.lean`.
    finding_dir: PathBuf,
    /// The target directory. Derived by walking up from the finding
    /// directory when left out.
    #[arg(long)]
    target: Option<PathBuf>,
}

#[derive(Subcommand)]
enum DriverCheck {
    /// Verify citations and replay upstream examples on the driver alone.
    #[command(after_help = "Exit codes: 0 all examples passed, 1 evidence failed, \
     2 missing fixture file, bad invocation or configuration.")]
    Examples(FixtureCheckArgs),
}

#[derive(Args)]
struct FixtureCheckArgs {
    /// The target directory holding diffo.toml.
    #[arg(long)]
    target: PathBuf,
    /// Seconds per request to a worker.
    #[arg(long, default_value_t = 5.0)]
    timeout: f64,
}

#[derive(Args)]
struct CheckRestrictionsArgs {
    /// The target directory holding `diffo.toml` and `compare.toml`.
    #[arg(long)]
    target: PathBuf,
    /// The generator's name, as `[generators]` names it.
    #[arg(long, default_value = "primary")]
    generator: String,
    /// One unit's short name; every unit when left out.
    #[arg(long)]
    unit: Option<String>,
    /// Seconds per request to a worker.
    #[arg(long, default_value_t = 5.0)]
    timeout: f64,
}

#[derive(Args)]
struct SubmitArgs {
    /// The target directory holding `diffo.toml` and `compare.toml`.
    #[arg(long)]
    target: PathBuf,
    /// The unit's short name, as a `[[unit]]` names it.
    #[arg(long)]
    unit: String,
    /// The generator's name, as `[generators]` names it.
    #[arg(long, default_value = "primary")]
    generator: String,
    /// Seconds per request to a worker.
    #[arg(long, default_value_t = 5.0)]
    timeout: f64,
}

/// A step that failed before anything ran: bad arguments or target files.
/// The `--timeout` seconds as a duration that a deadline can be computed from.
fn positive_timeout(seconds: f64) -> Result<Duration, String> {
    Duration::try_from_secs_f64(seconds)
        .ok()
        .filter(|timeout| {
            !timeout.is_zero() && std::time::Instant::now().checked_add(*timeout).is_some()
        })
        .ok_or_else(|| "--timeout must be positive and finite".into())
}

fn config_error(message: String) -> i32 {
    eprintln!("diffo: {message}");
    2
}

#[derive(serde::Deserialize)]
struct PreparedRecipe {
    profile: String,
    commit: String,
    original_commit: Option<String>,
    unit: String,
    generator: String,
}

fn start(args: StartArgs) -> i32 {
    let dir = absolute(&args.prepared_dir);
    let receipt = dir.join("prepared.json");
    let recipe: PreparedRecipe = match std::fs::File::open(&receipt)
        .and_then(|file| serde_json::from_reader(file).map_err(io::Error::from))
    {
        Ok(recipe) => recipe,
        Err(error) => return config_error(format!("{}: {error}", receipt.display())),
    };
    if !matches!(
        recipe.profile.as_str(),
        "text-greeting" | "heapsort" | "auto-text-option" | "auto-word32"
            | "auto-i32-f64" | "auto-u64-bezout" | "auto-f64-digits-out" | "auto-julia-int8-pair"
            | "auto-interval-set-trace" | "auto-cyclic-constraint-rows"
    ) {
        return config_error(format!("unsupported prepared profile {:?}", recipe.profile));
    }
    let original_pin = match (&*recipe.profile, recipe.original_commit.as_deref()) {
        ("auto-julia-int8-pair" | "auto-interval-set-trace", Some(pin)) => pin,
        ("auto-julia-int8-pair" | "auto-interval-set-trace", None) => return config_error("missing external original commit".into()),
        (_, None) => &recipe.commit,
        (_, Some(_)) => return config_error("unexpected external original commit for in-repo profile".into()),
    };
    for name in [&recipe.unit, &recipe.generator] {
        if Path::new(name).file_name() != Some(std::ffi::OsStr::new(name)) {
            return config_error(format!("invalid name {name:?} in {}", receipt.display()));
        }
    }
    let code = run(
        RunArgs {
            target: dir.join("target"),
            unit: recipe.unit,
            generator: recipe.generator,
            mode: Mode::Fuzz,
            lean_coverage: false,
            budget: match args.duration_secs {
                Some(seconds) => FuzzBudget::DurationSecs(seconds),
                None => FuzzBudget::Count(args.count.unwrap_or(100)),
            },
            seed: args.seed,
            output: args.output,
            timeout: args.timeout,
        },
        Some((original_pin, &recipe.commit)),
    );
    if code != 0 {
        eprintln!("diffo start: campaign failed; evidence is incomplete");
    }
    code
}

fn print_first_finding(index: u64, evidence: &str) -> io::Result<()> {
    let mut stdout = io::stdout().lock();
    writeln!(stdout, "First semantic inconsistency at observation {index}: {evidence}")?;
    stdout.flush()
}

fn run(args: RunArgs, prepared_commits: Option<(&str, &str)>) -> i32 {
    if args.lean_coverage && args.mode != Mode::Fuzz {
        return config_error("--lean-coverage requires --mode fuzz".into());
    }
    #[cfg(not(target_os = "linux"))]
    if args.lean_coverage {
        return config_error("--lean-coverage is only supported on Linux".into());
    }
    let timeout = match positive_timeout(args.timeout) {
        Ok(timeout) => timeout,
        Err(message) => return config_error(message),
    };
    let target = match Target::load(&args.target) {
        Ok(target) => target,
        Err(error) => return config_error(error.to_string()),
    };
    if let Some((original, lean)) = prepared_commits
        && (target.manifest.original.commit != original || target.manifest.lean.commit != lean)
    {
        return config_error("prepared.json commit does not match the target's pinned commits".into());
    }
    let Some(unit) = target.manifest.unit(&args.unit) else {
        return config_error(format!(
            "unknown unit {:?} in {}",
            args.unit,
            args.target.display()
        ));
    };
    let mut generator_worker = match target.generator(&args.generator) {
        Some(worker) => worker,
        None => {
            return config_error(format!(
                "unknown generator {:?} in {}",
                args.generator,
                args.target.display()
            ));
        }
    };
    // The pilot's directory rule: a run lands under its generator's name,
    // and a second run in the same directory is refused.
    let directory = args.output.join(&args.generator);
    let raw_path = directory.join(format!("{}.jsonl.gz", args.unit));
    let summary_path = directory.join(format!("{}.summary.json", args.unit));
    if raw_path.exists() || summary_path.exists() {
        return config_error(format!(
            "run already exists in {} for {}; use a new output directory",
            directory.display(),
            args.unit
        ));
    }
    let input_timeout = timeout;
    #[cfg(target_os = "linux")]
    let mut coverage_session = if args.lean_coverage {
        let Some(worker) = target.lean_coverage() else {
            return config_error(format!(
                "{}: --lean-coverage requires [lean] coverage_run",
                args.target.join("diffo.toml").display()
            ));
        };
        match diffo_fuzz::LeanCoverageSession::start(worker, input_timeout) {
            Ok(session) => Some(session),
            Err(error) => return config_error(error.to_string()),
        }
    } else {
        None
    };
    if let Err(error) = std::fs::create_dir_all(&directory) {
        return config_error(format!("could not create {}: {error}", directory.display()));
    }
    let mut log = match JsonlLog::create(&raw_path) {
        Ok(log) => log,
        Err(error) => {
            return config_error(format!("could not create {}: {error}", raw_path.display()));
        }
    };
    if prepared_commits.is_some() {
        log.on_first_finding(print_first_finding);
    }
    let mut original_worker = target.original();
    let summary = match args.mode {
        Mode::Random => {
            let FuzzBudget::Count(count) = args.budget else {
                return config_error("random campaigns require a count budget".into());
            };
            let params = RunParams {
                unit: &args.unit,
                theorem: &unit.theorem,
                generator: &args.generator,
                count,
                seed: args.seed,
                input_timeout,
                original_commit: &target.manifest.original.commit,
                lean_commit: &target.manifest.lean.commit,
                policy: &target.policy,
            };
            match run_campaign(
                &params,
                &mut original_worker,
                &mut target.lean(),
                &mut generator_worker,
                &mut log,
            ) {
                Ok(summary) => summary,
                Err(error) => {
                    let _ = log.finish();
                    eprintln!("diffo: {error}");
                    return match error {
                        CampaignError::Spawn { .. } => 2,
                        CampaignError::Io(_) => 1,
                    };
                }
            }
        }
        Mode::Fuzz => {
            let params = diffo_fuzz::FuzzParams {
                unit: &args.unit,
                theorem: &unit.theorem,
                generator: &args.generator,
                budget: args.budget,
                seed: args.seed,
                input_timeout,
                original_commit: &target.manifest.original.commit,
                lean_commit: &target.manifest.lean.commit,
                policy: &target.policy,
            };
            #[cfg(target_os = "linux")]
            let covered = coverage_session.as_mut().map(|session| {
                diffo_fuzz::run_fuzz_with_lean_coverage(
                    &params,
                    &mut original_worker,
                    session,
                    &mut generator_worker,
                    &mut log,
                )
            });
            #[cfg(not(target_os = "linux"))]
            let covered = None;
            let result = covered.unwrap_or_else(|| {
                diffo_fuzz::run_fuzz(
                    &params,
                    &mut original_worker,
                    &mut target.lean(),
                    &mut generator_worker,
                    &mut log,
                )
            });
            match result {
                Ok(summary) => summary,
                Err(error) => {
                    let _ = log.finish();
                    eprintln!("diffo: {error}");
                    return match error {
                        diffo_fuzz::FuzzError::Spawn { .. } => 2,
                        _ => 1,
                    };
                }
            }
        }
    };
    if let Err(error) = log.finish() {
        eprintln!("diffo: the evidence log failed: {error}");
        return 1;
    }
    if let Err(error) = diffo_core::campaign::write_summary(&summary_path, &summary) {
        return config_error(format!(
            "could not write {}: {error}",
            summary_path.display()
        ));
    }
    write_findings(&target, &args.unit, &args.generator, &summary);
    // Fuzz mode records findings without reducing them (see the module
    // docs); only a random campaign owes every class its reduction.
    let reductions_owed = args.mode == Mode::Random;
    if reductions_owed {
        for (class, finding) in &summary.findings {
            let status = finding
                .reduction
                .as_ref()
                .and_then(|r| r.get("status"))
                .and_then(|s| s.as_str());
            if !matches!(status, Some("reduced" | "not_a_public_output")) {
                eprintln!(
                    "diffo: warning: the reduction of {class:?} is incomplete ({})",
                    status.unwrap_or("undecided")
                );
            }
        }
    }
    println!(
        "{}: {}/{} classified; {} classes",
        args.unit,
        summary.classified,
        summary.inputs,
        summary.distinct_classes()
    );
    // The pilot's exit code: an incident, an incomplete reduction or an
    // invalid input means the run's evidence is not clean.
    let incomplete_reductions = reductions_owed
        && summary.findings.values().any(|finding| {
            !matches!(
                finding
                    .reduction
                    .as_ref()
                    .and_then(|r| r.get("status"))
                    .and_then(|s| s.as_str()),
                Some("reduced" | "not_a_public_output")
            )
        });
    let malformed = summary
        .omitted
        .keys()
        .any(|reason| matches!(reason.as_str(), "invalid_input" | "invalid_json"));
    let unclean = !summary.incidents.is_empty()
        || !summary.generator_incidents.is_empty()
        || summary.timed_mutations.as_ref()
            .is_some_and(|timed| timed.stop_reason != "duration_elapsed")
        || incomplete_reductions
        || malformed;
    if prepared_commits.is_some() {
        if unclean || summary.classified == 0 {
            eprintln!("diffo start: incomplete evidence; see {}", summary_path.display());
            return 1;
        }
        if summary.findings.is_empty() {
            println!("No semantic inconsistency in {} classified observations.", summary.classified);
        }
    }
    i32::from(unclean)
}

/// Writes one finding directory per observed finding class, under the
/// target's `findings/`, from the run's reductions. A class whose reduction
/// carries no witness (an infrastructure or quarantined reduction) has no
/// reproduction to record and is skipped with a warning; a directory that
/// already exists is left alone — it may carry hand-written prose — with a
/// warning. Nothing here can fail the run: the evidence is in the summary.
fn write_findings(target: &Target, unit: &str, generator: &str, summary: &campaign::Summary) {
    let findings_dir = target.dir.join("findings");
    let original_commit = summary.pinned_commits.get("original").cloned();
    let formalization_commit = summary.pinned_commits.get("lean").cloned();
    for (ordinal, (class, entry)) in summary.findings.iter().enumerate() {
        let Some(reduction) = &entry.reduction else {
            // Fuzz mode records findings without reducing them; say so, so
            // nobody takes the findings/ directory for the complete corpus.
            eprintln!(
                "diffo: finding class {class:?} was found but not reduced; no finding document written"
            );
            continue;
        };
        let Some(witness) = reduction.get("witness") else {
            eprintln!("diffo: no witness for finding class {class:?}; no finding document written");
            continue;
        };
        // The restriction bits at the witness decide which budget and
        // documented restrictions were active there.
        let bits: BTreeMap<String, bool> = reduction
            .get("restrictions")
            .and_then(|bits| bits.as_object())
            .map(|bits| {
                bits.iter()
                    .map(|(id, bit)| (id.clone(), bit.as_bool().unwrap_or(false)))
                    .collect()
            })
            .unwrap_or_default();
        // Budget limits (the recorded finding's `"integer_bits": 256`) are
        // the generator's own parameters and are not in its describe reply;
        // the tool records the active budget ids with null limits, for a
        // person to fill when hand-finishing the document.
        let mut active_budget_ids = Vec::new();
        let mut active_documented = Vec::new();
        if let Some(restrictions) = &summary.restrictions {
            for restriction in restrictions {
                let Some(id) = restriction.get("id").and_then(|id| id.as_str()) else {
                    continue;
                };
                if !bits.get(id).copied().unwrap_or(false) {
                    continue;
                }
                match restriction.get("kind").and_then(|kind| kind.as_str()) {
                    Some("budget") => active_budget_ids.push(id.to_string()),
                    Some("documented") => active_documented.push(id.to_string()),
                    _ => {}
                }
            }
        }
        let parsed = (|| -> Result<Finding, String> {
            Ok(Finding {
                theorem: summary.theorem.clone(),
                cell: string_at(witness, "cell")?,
                q_row: string_at(witness, "q_row")?,
                kind: finding::class_kind(class).to_string(),
                input: serde_json::from_value(witness["value"].clone())
                    .map_err(|error| format!("the witness value does not decode: {error}"))?,
                original: serde_json::from_value(witness["original"].clone())
                    .map_err(|error| format!("the witness answer does not decode: {error}"))?,
                lean: serde_json::from_value(witness["lean"].clone())
                    .map_err(|error| format!("the witness answer does not decode: {error}"))?,
                // The recorded pilot file was hand-finished: `reason` prose
                // and a separately-run `unguarded_model` answer are a
                // person's, not the tool's.
                unguarded_model: None,
                comparison_rule: witness
                    .get("comparison_rule")
                    .and_then(|rule| rule.as_str())
                    .map(str::to_string),
                reason: None,
                restriction_state: OrderedMap::from_pairs(
                    bits.iter().map(|(id, bit)| (id.clone(), *bit)).collect(),
                ),
                active_budget: OrderedMap::from_pairs(
                    active_budget_ids
                        .iter()
                        .map(|id| (id.clone(), serde_json::json!(null)))
                        .collect(),
                ),
                active_documented_restrictions: active_documented,
                occurrences_including_seeds: OrderedMap::from_pairs(vec![(
                    generator.to_string(),
                    entry.count,
                )]),
                cpython_commit: original_commit.clone(),
                formalization_commit: formalization_commit.clone(),
                runner_revision: finding::runner_revision(),
            })
        })();
        let finding_doc = match parsed {
            Ok(finding_doc) => finding_doc,
            Err(message) => {
                eprintln!("diffo: skipping finding class {class:?}: {message}");
                continue;
            }
        };
        let directory =
            findings_dir.join(finding::directory_name(unit, class, (ordinal + 1) as u32));
        if directory.exists() {
            eprintln!(
                "diffo: {} already exists; leaving it alone",
                directory.display()
            );
            continue;
        }
        if let Err(error) = std::fs::create_dir_all(&directory) {
            eprintln!("diffo: could not create {}: {error}", directory.display());
            continue;
        }
        match finding_doc.write(&directory) {
            Ok(path) => println!("finding: {}", path.display()),
            Err(error) => eprintln!("diffo: {error}"),
        }
    }
}

fn string_at(witness: &serde_json::Value, key: &str) -> Result<String, String> {
    witness
        .get(key)
        .and_then(|value| value.as_str())
        .map(str::to_string)
        .ok_or_else(|| format!("the witness has no {key}"))
}

/// Every summary under a directory, with its path, sorted for stable output.
fn summaries_under(dir: &Path) -> Vec<(PathBuf, serde_json::Value)> {
    let mut found = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(current) = stack.pop() {
        let entries = match std::fs::read_dir(&current) {
            Ok(entries) => entries,
            Err(error) => {
                eprintln!(
                    "diffo: skipping unreadable directory {}: {error}",
                    current.display()
                );
                continue;
            }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.ends_with(".summary.json"))
            {
                match std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|text| serde_json::from_str(&text).ok())
                {
                    Some(summary) => found.push((path, summary)),
                    None => eprintln!("diffo: skipping unreadable summary {}", path.display()),
                }
            }
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// Per request side across summaries: calls, total nanoseconds.
fn side_totals<'a, I: IntoIterator<Item = &'a serde_json::Value>>(
    summaries: I,
) -> BTreeMap<String, (u64, u64)> {
    let mut totals: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    for summary in summaries {
        for (side, timing) in summary["timing_ns"].as_object().into_iter().flatten() {
            let entry = totals.entry(side.clone()).or_default();
            entry.0 += timing["calls"].as_u64().unwrap_or(0);
            entry.1 += timing["total"].as_u64().unwrap_or(0);
        }
    }
    totals
}

fn report(args: ReportArgs) -> i32 {
    let summaries = summaries_under(&args.output);
    if summaries.is_empty() {
        return config_error(format!("no summaries under {}", args.output.display()));
    }
    let rate = |total: u64, part: u64| {
        if total > 0 {
            part as f64 / total as f64 * 100.0
        } else {
            0.0
        }
    };
    println!("Per unit and generator: inputs, accepted (rate), acceptance cells, q rows");
    println!(
        "{:<10} {:<12} {:>8} {:>8} {:>7}  {:>6} {:>6} {:>6} {:>6}  {:>6} {:>6} {:>9} {:>8} {:>19}",
        "unit",
        "generator",
        "inputs",
        "accept",
        "rate",
        "a_cov",
        "a_exc",
        "r_cov",
        "r_exc",
        "holds",
        "fails",
        "unchecked",
        "excluded",
        "no_original_output"
    );
    for (_, summary) in &summaries {
        let cell = |name| summary["cells"][name].as_u64().unwrap_or(0);
        let q_row = |name| summary["q_rows"][name].as_u64().unwrap_or(0);
        let inputs = summary["inputs"].as_u64().unwrap_or(0);
        let accepted = summary["accepted"].as_u64().unwrap_or(0);
        println!(
            "{:<10} {:<12} {:>8} {:>8} {:>6.1}%  {:>6} {:>6} {:>6} {:>6}  {:>6} {:>6} {:>9} {:>8} {:>19}",
            summary["unit"].as_str().unwrap_or("?"),
            summary["generator"].as_str().unwrap_or("?"),
            inputs,
            accepted,
            rate(inputs, accepted),
            cell("accepted_covered"),
            cell("accepted_excluded"),
            cell("rejected_covered"),
            cell("rejected_excluded"),
            q_row("holds"),
            q_row("fails"),
            q_row("unchecked"),
            q_row("excluded"),
            q_row("no_original_output"),
        );
    }
    println!();
    println!("Per generator: acceptance rate, mean elapsed microseconds per request side");
    let mut generators: BTreeMap<String, Vec<&serde_json::Value>> = BTreeMap::new();
    for (_, summary) in &summaries {
        let generator = summary["generator"].as_str().unwrap_or("?").to_string();
        generators.entry(generator).or_default().push(summary);
    }
    for (generator, runs) in &generators {
        let inputs: u64 = runs.iter().map(|s| s["inputs"].as_u64().unwrap_or(0)).sum();
        let accepted: u64 = runs
            .iter()
            .map(|s| s["accepted"].as_u64().unwrap_or(0))
            .sum();
        let mut line = format!(
            "{:<12} inputs {:>8} accepted {:>8} rate {:>5.1}%",
            generator,
            inputs,
            accepted,
            rate(inputs, accepted)
        );
        for (side, (calls, total)) in side_totals(runs.iter().copied()) {
            if calls > 0 {
                line += &format!("  {side} {:.2}µs", total as f64 / calls as f64 / 1000.0);
            }
        }
        println!("{line}");
    }
    0
}

/// Where a replay runs: the finding directory, its target (found by walking
/// up to the nearest `diffo.toml`), and the target's parsed files. Every
/// path is resolved to absolute here, so that child processes with their
/// own working directories find their files.
fn replay_context(args: &ReplayArgs) -> Result<(PathBuf, Target), String> {
    let finding_dir = args
        .finding_dir
        .canonicalize()
        .map_err(|error| format!("cannot read {}: {error}", args.finding_dir.display()))?;
    let target_dir = match &args.target {
        Some(target) => absolute(target),
        None => {
            let mut candidate = finding_dir.clone();
            loop {
                if candidate.join("diffo.toml").is_file() {
                    break candidate;
                }
                candidate = candidate.parent().map(Path::to_path_buf).ok_or_else(|| {
                    format!(
                        "no diffo.toml above {}; pass --target",
                        args.finding_dir.display()
                    )
                })?;
            }
        }
    };
    Target::load(&target_dir)
        .map(|target| (finding_dir, target))
        .map_err(|error| error.to_string())
}

/// One path, made absolute against the process's working directory.
fn absolute(path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

/// A worker program's absolute path, with the same rule the workers
/// themselves follow: a name with a directory part resolves against the
/// target directory, a bare name resolves on PATH.
fn resolve_program(program: &str, target_dir: &Path) -> PathBuf {
    if program.contains('/') {
        return absolute(&target_dir.join(program));
    }
    let mut found = None;
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(program);
            if candidate.is_file() {
                found = Some(absolute(&candidate));
                break;
            }
        }
    }
    found.unwrap_or_else(|| PathBuf::from(program))
}

/// One reproduction file's outcome, printed as its own PASS/FAIL line.
struct ReplayOutcome {
    file: &'static str,
    ok: bool,
    detail: String,
}

fn broken(file: &'static str, detail: String) -> Vec<ReplayOutcome> {
    vec![ReplayOutcome {
        file,
        ok: false,
        detail,
    }]
}

fn run_repro(args: &ReplayArgs) -> Vec<ReplayOutcome> {
    let (finding_dir, target) = match replay_context(args) {
        Ok(context) => context,
        Err(message) => return broken("finding.json", message),
    };
    let finding = match Finding::load(&finding_dir) {
        Ok(finding) => finding,
        Err(error) => return broken("finding.json", error.to_string()),
    };
    let mut outcomes = Vec::new();
    // The original's reproduction: the pinned interpreter, a fresh process,
    // exit 0, and stdout equal to the recorded error when one is recorded.
    // Like every worker program, a bare name resolves on PATH and a name
    // with a directory part resolves against the target directory.
    let script = finding_dir.join("repro.py");
    let interpreter = target
        .manifest
        .original
        .other
        .get("python")
        .and_then(|value| value.as_str());
    match interpreter {
        Some(interpreter) if script.is_file() => {
            let program = resolve_program(interpreter, &target.dir);
            let cwd = absolute(
                &target.dir.join(
                    target
                        .manifest
                        .original
                        .other
                        .get("cwd")
                        .and_then(|value| value.as_str())
                        .unwrap_or("."),
                ),
            );
            let output = Process::new(program)
                .arg(&script)
                .current_dir(&cwd)
                .output();
            outcomes.push(match output {
                Ok(output) => {
                    // The pilot compares the printed line: only one trailing
                    // newline comes from `print`; nothing else is stripped.
                    let printed = String::from_utf8_lossy(&output.stdout).to_string();
                    let printed = printed.strip_suffix('\n').unwrap_or(&printed);
                    let expected = match &finding.original {
                        Answer::Error(text) => Some(text.as_str()),
                        _ => None,
                    };
                    let ok = output.status.success() && expected.is_none_or(|text| printed == text);
                    let detail = match (output.status.success(), expected) {
                        (true, None) => "exit 0".to_string(),
                        (true, Some(text)) => {
                            if printed == text {
                                format!("exit 0, stdout matches {text:?}")
                            } else {
                                format!("stdout {printed:?}, expected {text:?}")
                            }
                        }
                        (false, _) => format!("exit {}", output.status),
                    };
                    ReplayOutcome {
                        file: "repro.py",
                        ok,
                        detail,
                    }
                }
                Err(error) => ReplayOutcome {
                    file: "repro.py",
                    ok: false,
                    detail: format!("could not run: {error}"),
                },
            });
        }
        Some(_) => outcomes.push(ReplayOutcome {
            file: "repro.py",
            ok: false,
            detail: "missing".to_string(),
        }),
        None => outcomes.push(ReplayOutcome {
            file: "repro.py",
            ok: false,
            detail: "the manifest names no original interpreter".to_string(),
        }),
    }
    // The Lean reproduction and the checked statement: `lake env lean` in
    // the target's lean directory, whose `lean-toolchain` pins the compiler
    // through elan. A missing lean directory fails those two files without
    // discarding the repro.py result above.
    let lean_cwd = absolute(
        &target.dir.join(
            target
                .manifest
                .lean
                .other
                .get("cwd")
                .and_then(|value| value.as_str())
                .unwrap_or("lean"),
        ),
    );
    let lake = resolve_program("lake", &target.dir);
    if !lean_cwd.is_dir() {
        let detail = format!(
            "the manifest's lean directory is missing: {}",
            lean_cwd.display()
        );
        outcomes.push(ReplayOutcome {
            file: "Repro.lean",
            ok: false,
            detail: detail.clone(),
        });
        outcomes.push(ReplayOutcome {
            file: "Finding.lean",
            ok: false,
            detail,
        });
        return outcomes;
    }
    for file in ["Repro.lean", "Finding.lean"] {
        let script = finding_dir.join(file);
        if !script.is_file() {
            outcomes.push(ReplayOutcome {
                file,
                ok: false,
                detail: "missing".to_string(),
            });
            continue;
        }
        let output = Process::new(&lake)
            .args(["env", "lean"])
            .arg(&script)
            .current_dir(&lean_cwd)
            .output();
        outcomes.push(match output {
            Ok(output) if output.status.success() => ReplayOutcome {
                file,
                ok: true,
                detail: "exit 0".to_string(),
            },
            Ok(output) => {
                let noise = String::from_utf8_lossy(&output.stderr);
                let first = noise.lines().next().unwrap_or("").to_string();
                ReplayOutcome {
                    file,
                    ok: false,
                    detail: format!("exit {}: {first}", output.status),
                }
            }
            Err(error) => ReplayOutcome {
                file,
                ok: false,
                detail: format!("could not run lake: {error}"),
            },
        });
    }
    outcomes
}

fn replay(args: ReplayArgs) -> i32 {
    if !args.finding_dir.is_dir() {
        return config_error(format!("{} is not a directory", args.finding_dir.display()));
    }
    let outcomes = run_repro(&args);
    let mut failed = false;
    for outcome in &outcomes {
        let mark = if outcome.ok { "PASS" } else { "FAIL" };
        println!("{mark} {} — {}", outcome.file, outcome.detail);
        failed |= !outcome.ok;
    }
    i32::from(failed)
}

/// A side's command line, as the manifest writes it, with its program
/// resolved the way workers themselves resolve paths.
fn build_command(command: &str, target_dir: &Path) -> Vec<String> {
    let mut argv: Vec<String> = command.split_whitespace().map(str::to_string).collect();
    if let Some(program) = argv.first() {
        argv[0] = resolve_program(program, target_dir)
            .to_string_lossy()
            .into_owned();
    }
    argv
}

/// The target directory a side's files live in: the manifest's `cwd` for
/// the Lean side, `.` for the original's.
fn side_cwd(side: &diffo_core::config::Side, target_dir: &Path, default: &str) -> PathBuf {
    absolute(
        &target_dir.join(
            side.other
                .get("cwd")
                .and_then(|value| value.as_str())
                .unwrap_or(default),
        ),
    )
}

/// The original's checkout directory, when the manifest names one.
fn original_checkout(manifest: &Manifest, dir: &Path) -> Option<PathBuf> {
    manifest
        .original
        .other
        .get("checkout")
        .and_then(|value| value.as_str())
        .map(|checkout| absolute(&dir.join(checkout)))
}

fn check_driver_examples(args: FixtureCheckArgs) -> i32 {
    use diffo_core::checks::{ADAPTER_FIXTURES_FILE, AdapterFixtures, CheckVerdict};
    use diffo_core::process::Worker;

    let Ok(timeout) = Duration::try_from_secs_f64(args.timeout) else {
        return config_error("--timeout must be positive, finite and representable".into());
    };
    if timeout.is_zero() {
        return config_error("--timeout must be at least one nanosecond".into());
    }
    let manifest = match Manifest::load(&args.target) {
        Ok(manifest) => manifest,
        Err(error) => return config_error(error.to_string()),
    };
    let fixtures = match AdapterFixtures::load(&args.target) {
        Ok(Some(fixtures)) => fixtures,
        Ok(None) => return config_error(format!("missing {ADAPTER_FIXTURES_FILE}")),
        Err(error) => return config_error(error),
    };
    match diffo_core::checks::check_driver_examples(
        &fixtures,
        original_checkout(&manifest, &args.target).as_deref(),
        &mut Worker::new(&manifest.original.run, &args.target),
        timeout,
    ) {
        Ok(outcome) => {
            println!(
                "{} {} — {}",
                outcome.verdict.as_str(),
                outcome.name,
                outcome.detail
            );
            i32::from(outcome.verdict != CheckVerdict::Pass)
        }
        Err(error) => config_error(error.to_string()),
    }
}

fn check_adapter(args: FixtureCheckArgs) -> i32 {
    let timeout = match positive_timeout(args.timeout) {
        Ok(timeout) => timeout,
        Err(message) => return config_error(message),
    };
    let target = match Target::load(&args.target) {
        Ok(target) => target,
        Err(error) => return config_error(error.to_string()),
    };
    let fixtures = match diffo_core::checks::AdapterFixtures::load(&target.dir) {
        Ok(fixtures) => fixtures,
        Err(message) => return config_error(message),
    };
    let planted_errors = match diffo_core::checks::PlantedErrors::load(&target.dir) {
        Ok(planted_errors) => planted_errors,
        Err(message) => return config_error(message),
    };
    let lean_cwd = side_cwd(&target.manifest.lean, &target.dir, "lean");
    let adapter_source = lean_cwd.join(diffo_core::checks::ADAPTER_SOURCE_FILE);
    let adapter_build = target
        .manifest
        .lean
        .other
        .get("adapter_build")
        .and_then(|value| value.as_str())
        .map(|command| build_command(command, &target.dir));
    let mut original_worker = target.original();
    let mut lean_worker = target.lean();
    let mut outcomes = Vec::new();
    let error = diffo_core::checks::check_adapter(
        diffo_core::checks::AdapterChecks {
            fixtures,
            original_checkout: original_checkout(&target.manifest, &target.dir),
            adapter_source: adapter_source.is_file().then_some(adapter_source),
            lean_cwd,
            adapter_build,
            planted_errors,
            timeout,
            original: &mut original_worker,
            lean: &mut lean_worker,
        },
        &mut outcomes,
    );
    for outcome in &outcomes {
        println!(
            "{} {} — {}",
            outcome.verdict.as_str(),
            outcome.name,
            outcome.detail
        );
    }
    if let Err(error) = error {
        return config_error(error.to_string());
    }
    let failed = outcomes
        .iter()
        .any(|outcome| outcome.verdict == diffo_core::checks::CheckVerdict::Fail);
    i32::from(failed)
}

fn check_restrictions(args: CheckRestrictionsArgs) -> i32 {
    let timeout = match positive_timeout(args.timeout) {
        Ok(timeout) => timeout,
        Err(message) => return config_error(message),
    };
    let target = match Target::load(&args.target) {
        Ok(target) => target,
        Err(error) => return config_error(error.to_string()),
    };
    let units: Vec<&diffo_core::config::Unit> = match &args.unit {
        Some(name) => match target.manifest.unit(name) {
            Some(unit) => vec![unit],
            None => {
                return config_error(format!(
                    "unknown unit {:?} in {}",
                    name,
                    args.target.display()
                ));
            }
        },
        None => target.manifest.units.iter().collect(),
    };
    let mut generator_worker = match target.generator(&args.generator) {
        Some(worker) => worker,
        None => {
            return config_error(format!(
                "unknown generator {:?} in {}",
                args.generator,
                args.target.display()
            ));
        }
    };
    let mut original_worker = target.original();
    let units: Vec<diffo_core::checks::CheckUnit> = units
        .iter()
        .map(|unit| diffo_core::checks::CheckUnit {
            name: &unit.name,
            theorem: &unit.theorem,
        })
        .collect();
    let (outcome, report) = match diffo_core::checks::check_restrictions(
        &units,
        &mut generator_worker,
        &mut original_worker,
        original_checkout(&target.manifest, &target.dir).as_deref(),
        &target.policy,
        timeout,
    ) {
        Ok(outcome) => outcome,
        Err(error) => return config_error(error.to_string()),
    };
    for check in report["checks"].as_array().into_iter().flatten() {
        let mark = if check["confirmed"] == true {
            "CONFIRMED"
        } else {
            "NOT CONFIRMED"
        };
        let outcome = serde_json::to_string(&check["outcome"]).unwrap_or_default();
        println!(
            "{mark} {}/{} at {} — {}",
            check["unit"].as_str().unwrap_or("?"),
            check["restriction"].as_str().unwrap_or("?"),
            check["source"].as_str().unwrap_or("?"),
            outcome
        );
    }
    for quote in report["documented"].as_array().into_iter().flatten() {
        let mark = if quote["found"] == true {
            "FOUND"
        } else {
            "NOT FOUND"
        };
        let reason = quote["reason"]
            .as_str()
            .map(|why| format!(" — {why}"))
            .unwrap_or_default();
        println!(
            "{mark} documented quote {} at {}{reason}",
            quote["restriction"].as_str().unwrap_or("?"),
            quote["source"].as_str().unwrap_or("?")
        );
    }
    println!(
        "{} {} — {}",
        outcome.verdict.as_str(),
        outcome.name,
        outcome.detail
    );
    println!("{}", report);
    i32::from(outcome.verdict == diffo_core::checks::CheckVerdict::Fail)
}

enum Submission {
    Values { jsonl: bool },
    Preflight,
}

fn submit(args: SubmitArgs, mode: Submission) -> i32 {
    let timeout = match positive_timeout(args.timeout) {
        Ok(timeout) => timeout,
        Err(message) => return config_error(message),
    };
    let target = match Target::load(&args.target) {
        Ok(target) => target,
        Err(error) => return config_error(error.to_string()),
    };
    let Some(unit) = target.manifest.unit(&args.unit) else {
        return config_error(format!(
            "unknown unit {:?} in {}",
            args.unit,
            args.target.display()
        ));
    };
    let mut generator_worker = match target.generator(&args.generator) {
        Some(worker) => worker,
        None => {
            return config_error(format!(
                "unknown generator {:?} in {}",
                args.generator,
                args.target.display()
            ));
        }
    };
    let mut original_worker = target.original();
    let mut lean_worker = target.lean();
    let mut stdout = io::stdout().lock();
    let mut submit_one = |value: &str, expected: Option<&Answer>| {
        let submitted = diffo_core::checks::submit(
            diffo_core::checks::SubmitParams {
                input: value,
                unit: diffo_core::checks::CheckUnit {
                    name: &unit.name,
                    theorem: &unit.theorem,
                },
                generator_name: &args.generator,
                policy: &target.policy,
                timeout,
            },
            &mut generator_worker,
            &mut original_worker,
            &mut lean_worker,
        )
        .map_err(|error| error.to_string())?;
        let passed = match expected {
            Some(expected) => preflight_passes(value, expected, &submitted)?,
            None => submitted.classified,
        };
        writeln!(stdout, "{}", submitted.row)
            .and_then(|()| stdout.flush())
            .map_err(|error| format!("could not write stdout: {error}"))?;
        Ok(passed)
    };
    let stdin = io::stdin().lock();
    let result = match mode {
        Submission::Values { jsonl } => submit_inputs(stdin, jsonl, |value| submit_one(value, None)),
        Submission::Preflight => preflight_input(stdin, |value, expected| {
            submit_one(value, Some(expected))
        }),
    };
    match result {
        Ok(all_classified) => i32::from(!all_classified),
        Err(error) => config_error(error),
    }
}

fn preflight_input(
    stdin: impl BufRead,
    submit_one: impl FnOnce(&str, &Answer) -> Result<bool, String>,
) -> Result<bool, String> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Fixture<'a> {
        #[serde(borrow)]
        value: &'a serde_json::value::RawValue,
        expected: Answer,
    }

    let input = io::read_to_string(stdin).map_err(|e| format!("could not read stdin: {e}"))?;
    // Serde structs can also deserialize from positional arrays; this is a named fixture.
    if !input.trim_start().starts_with('{') {
        return Err("preflight requires one JSON fixture object on stdin".into());
    }
    let fixture: Fixture<'_> =
        serde_json::from_str(&input).map_err(|e| format!("invalid preflight fixture: {e}"))?;
    if !matches!(fixture.expected, Answer::Ok(_)) {
        return Err("preflight expected must be an ok answer".into());
    }
    submit_one(fixture.value.get(), &fixture.expected)
}

fn preflight_passes(input: &str, expected: &Answer, submitted: &Submitted) -> Result<bool, String> {
    #[derive(serde::Deserialize)]
    struct Classified<'a> {
        cell: &'a str,
        verdict: &'a str,
        original: Answer,
        lean: Answer,
    }

    if submitted.classified {
        let row: Classified<'_> = serde_json::from_str(&submitted.row)
            .map_err(|e| format!("could not read submitted classification: {e}"))?;
        if row.cell == "accepted_covered"
            && row.verdict == "agree"
            && row.original == *expected
            && row.lean == *expected
        {
            return Ok(true);
        }
    } else {
        // Submit omits malformed tagged inputs; preflight reports them as fixture errors.
        diffo_core::value::Value::from_json(input)
            .map_err(|e| format!("invalid preflight fixture value: {e}"))?;
    }
    eprintln!(
        "diffo: preflight expected both workers to return {} with accepted_covered/agree; got {}",
        serde_json::to_string(expected).expect("an answer serializes as JSON"),
        submitted.row
    );
    Ok(false)
}

fn submit_inputs(
    mut stdin: impl BufRead,
    jsonl: bool,
    mut submit_one: impl FnMut(&str) -> Result<bool, String>,
) -> Result<bool, String> {
    let read_error = |error| format!("could not read stdin: {error}");
    if !jsonl {
        let input = io::read_to_string(stdin).map_err(read_error)?;
        let mut lines = input.lines().filter(|line| !line.trim().is_empty());
        let value = lines.next().ok_or("no value on stdin")?;
        if lines.next().is_some() {
            return Err("submit takes exactly one value; got more".into());
        }
        return submit_one(value);
    }

    let mut all_classified = true;
    let mut line = String::new();
    while stdin.read_line(&mut line).map_err(read_error)? != 0 {
        all_classified &= submit_one(&line)?;
        line.clear();
    }
    Ok(all_classified)
}
