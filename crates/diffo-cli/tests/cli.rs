//! The `diffo` command against tiny fake workers: a full campaign over
//! `python3` scripts, its report, a replay, and the exclusive-create rule.

use std::io::BufRead as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use flate2::read::GzDecoder;
use tempfile::TempDir;

fn diffo() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_diffo"));
    // The fake workers print without flushing, and Python buffers a pipe.
    command.env("PYTHONUNBUFFERED", "1");
    command
}

/// A target whose three workers are small python3 scripts. The driver
/// answers `ValueError: zero` for `x == 0` and an ok integer otherwise; the
/// adapter covers everything but rejects `x == 0` at its precondition; the
/// generator serves two seeds and draws `x` values `(seed + i) % 4`.
struct FakeTarget {
    dir: PathBuf,
}

const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

/// What the fake generator's `seeds` and `fuzz` ops do.
#[derive(Clone, Copy)]
enum GenBehavior {
    /// Two seeds and a table-driven fuzz op.
    Normal,
    /// Every fuzz buffer meets the defined overrun refusal.
    AlwaysRefuse,
    /// The seeds list is legally empty.
    EmptySeeds,
}

impl FakeTarget {
    fn new() -> (FakeTarget, TempDir) {
        Self::with_gen_behavior(GenBehavior::Normal)
    }

    fn with_gen_behavior(behavior: GenBehavior) -> (FakeTarget, TempDir) {
        let dir = TempDir::with_prefix("diffo-cli-test-").expect("a temp dir");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).expect("a bin dir");
        std::fs::write(
            dir.path().join("diffo.toml"),
            format!(
                r#"[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["python3", "bin/driver.py"]
python = "python3"
cwd = "."
checkout = "."

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["python3", "bin/lean.py"]

[generators]
primary = ["python3", "bin/gen.py"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#
            ),
        )
        .expect("a manifest");
        std::fs::write(
            dir.path().join("compare.toml"),
            r#"[comparison]
values = "exact"
errors = "exact"

[declared_errors]
u = ["ValueError"]
"#,
        )
        .expect("a policy");
        std::fs::write(
            bin.join("driver.py"),
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "echo":
        print(json.dumps({"ok": request["value"]}))
        continue
    x = int(request["value"]["record"]["x"]["int"])
    if x == 7:
        print(json.dumps({"rejected": "budget"}))
    elif x == 0:
        print(json.dumps({"error": "ValueError: zero"}))
    elif x < 0:
        print(json.dumps({"error": "ValueError: negative"}))
    else:
        print(json.dumps({"ok": {"int": str(x)}}))
"#,
        )
        .expect("a driver");
        std::fs::write(
            bin.join("lean.py"),
            r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "echo":
        print(json.dumps({"ok": request["value"]}))
        continue
    if request["op"] == "check_q":
        print(json.dumps({"q": "holds"}))
        continue
    x = int(request["value"]["record"]["x"]["int"])
    if x == 0:
        print(json.dumps({"rejected": "precondition"}))
    else:
        print(json.dumps({"ok": {"int": str(x)}}))
"#,
        )
        .expect("a lean adapter");
        let mut gen_script = String::from(
            r#"import json, sys
RESTRICTIONS = [
    {"id": "x_budget", "kind": "budget", "source": "test", "quote": "x <= 9",
     "units": ["u"]},
    {"id": "x_nonneg", "kind": "checked", "source": "objects.c:41", "quote": "x >= 0",
     "units": ["u"]},
    {"id": "x_text", "kind": "documented", "source": "docs/notes.md:Notes x_text:",
     "quote": "x is never negative", "units": ["u"]},
]
def holds(x):
    return {"x_budget": x <= 9, "x_nonneg": x >= 0, "x_text": True}
for line in sys.stdin:
    request = json.loads(line)
    op = request["op"]
    if op == "describe":
        print(json.dumps({"restrictions": RESTRICTIONS, "name": "fake"}))
    elif op == "seeds":
        print(json.dumps({"samples": [
            {"record": {"x": {"int": "0"}}},
            {"record": {"x": {"int": "3"}}},
        ]}))
    elif op == "generate":
        count = request["count"]
        seed = request["seed"]
        print(json.dumps({"samples": [
            {"record": {"x": {"int": str((seed + i) % 4)}}} for i in range(count)
        ]}))
    elif op == "check":
        x = int(request["value"].get("record", {}).get("x", {}).get("int", "0"))
        print(json.dumps({"holds": holds(x)}))
    elif op == "violate":
        print(json.dumps({"samples": [{"record": {"x": {"int": "-1"}}}]}))
    elif op == "fuzz":
        data = bytes.fromhex(request["data"])
        if not data:
            print(json.dumps({"protocol_error": "no sample for u in 0 bytes"}))
        else:
            # One byte decides x, kept inside the generator's own budget
            # (x <= 9) so the fuzzer's values are all semantic observations.
            x = data[0] % 10
            print(json.dumps({"sample": {"record": {"x": {"int": str(x)}}}}))
    else:
        print(json.dumps({"protocol_error": "unknown op"}))
"#,
        );
        if matches!(behavior, GenBehavior::AlwaysRefuse) {
            // The defined overrun refusal for every buffer, so a fuzz run
            // spends its refusal cap without drawing a row.
            gen_script = gen_script.replace(
                "            x = data[0] % 10\n            print(json.dumps({\"sample\": {\"record\": {\"x\": {\"int\": str(x)}}}}))",
                "            print(json.dumps({\"protocol_error\": \"no sample for u in %d bytes\" % len(data)}))",
            );
            assert!(
                gen_script.contains("no sample for u in %d bytes"),
                "the refusing branch was spliced in"
            );
        }
        if matches!(behavior, GenBehavior::EmptySeeds) {
            // A legal reply with no seeds at all.
            gen_script = gen_script.replace(
                "        print(json.dumps({\"samples\": [\n            {\"record\": {\"x\": {\"int\": \"0\"}}},\n            {\"record\": {\"x\": {\"int\": \"3\"}}},\n        ]}))",
                "        print(json.dumps({\"samples\": []}))",
            );
            assert!(
                gen_script.contains("\"samples\": []"),
                "the empty seeds branch was spliced in"
            );
        }
        std::fs::write(bin.join("gen.py"), gen_script).expect("a generator");
        std::fs::create_dir_all(dir.path().join("docs")).expect("a docs dir");
        std::fs::write(
            dir.path().join("docs/notes.md"),
            "The input x is never negative; the driver says so.\n\nNotes x_text:\nThe rule here: x is never negative, always.\n",
        )
        .expect("a cited document");
        (
            FakeTarget {
                dir: dir.path().to_path_buf(),
            },
            dir,
        )
    }

    fn run(&self, temp: &TempDir, extra: &[&str]) -> std::process::Output {
        let output_dir = temp.path().join("out");
        diffo()
            .args([
                "run",
                "--target",
                self.dir.to_str().expect("utf-8 target"),
                "--unit",
                "u",
                "--generator",
                "primary",
                "--mode",
                "random",
                "--count",
                "6",
                "--seed",
                "42",
                "--output",
                output_dir.to_str().expect("utf-8 output"),
            ])
            .args(extra)
            .output()
            .expect("the diffo binary runs")
    }

    fn fuzz_with_lean_coverage(&self, temp: &TempDir, generator: &str) -> std::process::Output {
        diffo()
            .args(["run", "--target"])
            .arg(&self.dir)
            .args([
                "--unit",
                "u",
                "--generator",
                generator,
                "--mode",
                "fuzz",
                "--lean-coverage",
                "--count",
                "7",
                "--output",
            ])
            .arg(temp.path().join("out"))
            .output()
            .expect("the diffo binary runs")
    }

    #[cfg(target_os = "linux")]
    fn set_coverage_worker(&self, script: &str) {
        let path = self.dir.join("diffo.toml");
        let manifest = std::fs::read_to_string(&path).unwrap();
        std::fs::write(
            path,
            manifest.replace(
                "[generators]",
                "coverage_run = [\"python3\", \"-u\", \"bin/coverage.py\"]\n\n[generators]",
            ),
        )
        .unwrap();
        std::fs::write(self.dir.join("bin/coverage.py"), script).unwrap();
    }
}

/// Decompresses a run's JSONL rows.
fn rows(run_dir: &Path) -> Vec<String> {
    let file = std::fs::File::open(run_dir.join("u.jsonl.gz")).expect("the raw log");
    let buffered = std::io::BufReader::new(GzDecoder::new(file));
    buffered
        .lines()
        .map(|line| line.expect("the log is utf-8"))
        .collect()
}

fn prepared_fixture() -> TempDir {
    prepared_fixture_for(GenBehavior::Normal, "text-greeting")
}

fn prepared_fixture_for(behavior: GenBehavior, profile: &str) -> TempDir {
    let (target, _workers) = FakeTarget::with_gen_behavior(behavior);
    let bundle = TempDir::new().unwrap();
    std::fs::rename(&target.dir, bundle.path().join("target")).unwrap();
    let receipt = serde_json::json!({
        "profile": profile, "commit": COMMIT, "unit": "u", "generator": "primary"
    });
    std::fs::write(bundle.path().join("prepared.json"), receipt.to_string()).unwrap();
    bundle
}

fn start_fixture(bundle: &TempDir) -> std::process::Output {
    start_with(bundle, &["--count", "0"])
}

fn start_with(bundle: &TempDir, budget: &[&str]) -> std::process::Output {
    diffo()
        .current_dir(bundle.path())
        .args(["start", ".", "--output", "out"])
        .args(budget)
        .output()
        .unwrap()
}

#[test]
fn start_checks_the_external_original_and_model_revisions_separately() {
    for profile in ["auto-julia-int8-pair", "auto-interval-set-trace"] {
        check_external_revisions(profile);
    }
}

fn check_external_revisions(profile: &str) {
    let bundle = prepared_fixture_for(GenBehavior::Normal, profile);
    let receipt = bundle.path().join("prepared.json");
    let upstream = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let mut json: serde_json::Value = serde_json::from_slice(&std::fs::read(&receipt).unwrap()).unwrap();
    json["original_commit"] = upstream.into();
    std::fs::write(receipt, json.to_string()).unwrap();
    assert_eq!(start_fixture(&bundle).status.code(), Some(2));
    let manifest = bundle.path().join("target/diffo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(manifest, text.replacen(COMMIT, upstream, 1)).unwrap();
    let result = start_fixture(&bundle);
    assert!(result.status.success(), "{}", String::from_utf8_lossy(&result.stderr));
    let summary: serde_json::Value = serde_json::from_slice(
        &std::fs::read(bundle.path().join("out/primary/u.summary.json")).unwrap(),
    ).unwrap();
    assert_eq!(summary["pinned_commits"], serde_json::json!({"original":upstream,"lean":COMMIT}));
}

#[test]
fn start_duration_spends_one_second_after_seeding_and_finishes_evidence() {
    let bundle = prepared_fixture_for(GenBehavior::Normal, "auto-i32-f64");
    let generator = bundle.path().join("target/bin/gen.py");
    let script = std::fs::read_to_string(&generator).unwrap();
    std::fs::write(generator, script.replace(
        "elif op == \"seeds\":", "elif op == \"seeds\":\n        import time; time.sleep(0.25)",
    )).unwrap();
    let start = std::time::Instant::now();
    let output = start_with(&bundle, &["--duration-secs", "1", "--seed", "983"]);
    let elapsed = start.elapsed().as_nanos();
    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let dir = bundle.path().join("out/primary");
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("u.summary.json")).unwrap()).unwrap();
    assert_eq!(summary["duration_secs"], 1);
    assert_eq!(summary["stop_reason"], "duration_elapsed");
    assert_eq!(summary["seed"], 983);
    assert!(summary.get("random_requested").is_none());
    let mutation_ns = summary["mutation_elapsed_ns"].as_u64().unwrap();
    let total_ns = summary["elapsed_ns"].as_u64().unwrap();
    assert!(mutation_ns >= 1_000_000_000);
    assert!(total_ns >= mutation_ns + 250_000_000);
    assert!(u128::from(total_ns) <= elapsed);
    let mutations = summary["mutation_rows"].as_u64().unwrap();
    assert!(mutations > 0);
    assert_eq!(summary["by_source"]["fuzz"]["inputs"], mutations);
    assert_eq!(summary["mutation_requests"], mutations + summary["mutation_refusals"].as_u64().unwrap());
    let evidence = rows(&dir);
    assert_eq!(evidence.len() as u64, 2 + mutations);
    assert_eq!(summary["inputs"], evidence.len());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert_eq!(stdout.matches("First semantic inconsistency").count(), 1);
    assert!(stdout.contains(&format!("at observation 1: {}\n", evidence[0])));
}

#[test]
fn start_duration_refusals_cannot_pass_on_seed_evidence() {
    let bundle = prepared_fixture_for(GenBehavior::AlwaysRefuse, "auto-u64-bezout");
    let output = start_with(&bundle, &["--duration-secs", "1"]);
    assert_eq!(output.status.code(), Some(1));
    let dir = bundle.path().join("out/primary");
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("u.summary.json")).unwrap()).unwrap();
    assert_eq!(summary["mutation_rows"], 0);
    assert_eq!(summary["mutation_requests"], summary["mutation_refusals"]);
    assert!(summary["mutation_refusals"].as_u64().unwrap() > 0);
    assert!(matches!(summary["stop_reason"].as_str(), Some("refusal_cap" | "no_mutation_rows")));
    assert_eq!(summary["generator_incidents"][0]["reason"], summary["stop_reason"]);
    assert_eq!(rows(&dir).len(), 2);
}

#[test]
fn start_duration_records_a_generator_failure_without_retrying_until_deadline() {
    let bundle = prepared_fixture();
    let generator = bundle.path().join("target/bin/gen.py");
    let script = std::fs::read_to_string(&generator).unwrap();
    std::fs::write(generator, script.replace(
        "elif op == \"fuzz\":", "elif op == \"fuzz\":\n        sys.exit(3)",
    )).unwrap();
    let output = start_with(&bundle, &["--duration-secs", "1"]);
    assert_eq!(output.status.code(), Some(1));
    let dir = bundle.path().join("out/primary");
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(dir.join("u.summary.json")).unwrap()).unwrap();
    assert_eq!(summary["stop_reason"], "worker_incident");
    assert_eq!(summary["mutation_requests"], 1);
    assert_eq!(summary["mutation_refusals"], 0);
    assert_eq!(summary["mutation_rows"], 1);
    let evidence = rows(&dir);
    assert_eq!(evidence.len(), 3);
    let incident: serde_json::Value = serde_json::from_str(evidence.last().unwrap()).unwrap();
    assert_eq!(incident["incident"]["role"], "generator");
}

#[test]
fn start_rejects_invalid_or_conflicting_budgets_before_running() {
    let bundle = prepared_fixture();
    for args in [
        &["--duration-secs", "1", "--count", "0"][..],
        &["--duration-secs", "0"],
        &["--duration-secs", "-1"],
        &["--duration-secs", "1.5"],
        &["--count", "18446744073709551616"],
        &["--count", "-1"],
    ] {
        let output = start_with(&bundle, args);
        assert_eq!(output.status.code(), Some(2), "{args:?}");
        assert!(!bundle.path().join("out").exists());
    }
}

#[test]
fn start_prints_the_first_evidence_row_not_the_smallest_witness() {
    let bundle = prepared_fixture();
    let target = bundle.path().join("target/bin");
    let generator = target.join("gen.py");
    let script = std::fs::read_to_string(&generator).unwrap();
    std::fs::write(
        generator,
        script.replace(
            r#"{"record": {"x": {"int": "0"}}},"#,
            r#"{"record": {"x": {"int": "1"}}}, {"record": {"x": {"int": "9"}}},"#,
        ),
    )
    .unwrap();
    let adapter = target.join("lean.py");
    let script = std::fs::read_to_string(&adapter).unwrap();
    std::fs::write(adapter, script.replace("str(x)", "str(x if x == 1 else x + 1)")).unwrap();

    let result = start_fixture(&bundle);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let stdout = String::from_utf8(result.stdout).unwrap();
    let output = rows(&bundle.path().join("out/primary"));
    assert_eq!(output.len(), 3);
    assert_eq!(stdout.matches("First semantic inconsistency").count(), 1);
    assert!(stdout.contains(&format!(
        "First semantic inconsistency at observation 2: {}\n",
        output[1]
    )));
    let row: serde_json::Value = serde_json::from_str(&output[1]).unwrap();
    assert_eq!(row["value"]["record"]["x"]["int"], "9");
    assert_eq!(row["original"]["ok"]["int"], "9");
    assert_eq!(row["lean"]["ok"]["int"], "10");
    assert_eq!(row["verdict"], "value_mismatch");
}

#[test]
fn start_distinguishes_clean_agreement_from_a_failed_worker() {
    let bundle = prepared_fixture();
    let generator = bundle.path().join("target/bin/gen.py");
    let script = std::fs::read_to_string(&generator).unwrap();
    std::fs::write(&generator, script.replace(r#""int": "0""#, r#""int": "1""#)).unwrap();
    let result = start_fixture(&bundle);
    assert!(result.status.success());
    assert!(String::from_utf8(result.stdout).unwrap().contains("No semantic inconsistency"));

    std::fs::remove_dir_all(bundle.path().join("out")).unwrap();
    std::fs::remove_file(generator).unwrap();
    let result = start_fixture(&bundle);
    assert!(!result.status.success());
    assert!(!String::from_utf8(result.stdout).unwrap().contains("No semantic inconsistency"));
    assert!(String::from_utf8(result.stderr).unwrap().contains("campaign failed"));
}

#[test]
fn start_requires_a_prepared_receipt() {
    let (_target, raw_checkout) = FakeTarget::new();
    let result = start_fixture(&raw_checkout);
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8(result.stderr).unwrap().contains("prepared.json"));
    assert!(!raw_checkout.path().join("out").exists());
}

#[test]
fn prepare_abi_requires_explicit_source_discovery_consent() {
    let dir = TempDir::new().unwrap();
    let output = dir.path().join("bundle");
    for abi in ["word32", "text-option", "i32-f64", "u64-bezout", "f64-digits-out", "julia-int8-pair", "interval-set-trace", "cyclic-constraint-rows"] {
        let result = diffo().arg("prepare").arg(dir.path()).args(["--abi", abi, "--output"])
            .arg(&output).output().unwrap();
        assert_eq!(result.status.code(), Some(2));
        assert!(String::from_utf8(result.stderr).unwrap().contains("--auto"));
        assert!(!output.exists());
    }
}

fn check_input_types(home: &Path) -> std::process::Output {
    diffo()
        .env("DIFFO_HOME", home)
        .args(["check-input-types", "--independent", "a.toml", "--driver", "b.toml"])
        .output()
        .unwrap()
}

#[test]
fn diffo_home_selects_the_checkout_whose_scripts_run() {
    let home = TempDir::new().unwrap();
    std::fs::create_dir(home.path().join("agents")).unwrap();
    std::fs::write(
        home.path().join("agents/input_types.py"),
        "import sys\nprint(' '.join(sys.argv[1:]))\nsys.exit(7)\n",
    )
    .unwrap();
    let result = check_input_types(home.path());
    assert_eq!(result.status.code(), Some(7));
    assert_eq!(
        String::from_utf8(result.stdout).unwrap(),
        "compare --independent a.toml --driver b.toml\n"
    );
}

#[test]
fn diffo_home_without_scripts_does_not_fall_back_to_the_build_checkout() {
    let home = TempDir::new().unwrap();
    let result = check_input_types(home.path());
    assert_eq!(result.status.code(), Some(2));
    assert!(String::from_utf8(result.stderr).unwrap().contains("is not a Diffo checkout"));
}

#[test]
fn lean_coverage_requires_fuzz_mode() {
    let (target, temp) = FakeTarget::new();
    let output = target.run(&temp, &["--lean-coverage"]);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("--lean-coverage requires --mode fuzz"),
        "{stderr}"
    );
    assert!(!temp.path().join("out").exists());
}

#[test]
fn lean_coverage_requires_a_configured_worker_on_linux() {
    let (target, temp) = FakeTarget::new();
    let output = target.fuzz_with_lean_coverage(&temp, "primary");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    if cfg!(target_os = "linux") {
        assert!(stderr.contains("[lean] coverage_run"), "{stderr}");
    } else {
        assert!(stderr.contains("only supported on Linux"), "{stderr}");
    }
    assert!(!temp.path().join("out").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn lean_coverage_startup_is_checked_before_the_generator_or_evidence() {
    let (target, temp) = FakeTarget::new();
    target.set_coverage_worker(
        "import sys\nfor line in sys.stdin:\n    print('{\"guard_count\": 1, \"map_size\": 8}')\n",
    );
    std::fs::write(
        target.dir.join("bin/gen.py"),
        "from pathlib import Path\nPath('generator-started').touch()\n",
    )
    .unwrap();
    let output = target.fuzz_with_lean_coverage(&temp, "primary");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(
        stderr.contains("could not start the lean") && stderr.contains("map size"),
        "{stderr}"
    );
    assert!(!target.dir.join("generator-started").exists());
    assert!(!temp.path().join("out").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn lean_coverage_rejects_invalid_runs_before_starting_lean() {
    let (target, temp) = FakeTarget::new();
    target.set_coverage_worker("from pathlib import Path\nPath('lean-started').touch()\n");
    let output = target.fuzz_with_lean_coverage(&temp, "unknown");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("unknown generator"), "{stderr}");
    assert!(!temp.path().join("out").exists());

    let run_dir = temp.path().join("out/primary");
    std::fs::create_dir_all(&run_dir).unwrap();
    for name in ["u.jsonl.gz", "u.summary.json"] {
        let evidence = run_dir.join(name);
        std::fs::write(&evidence, b"original evidence").unwrap();
        let output = target.fuzz_with_lean_coverage(&temp, "primary");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(2), "{stderr}");
        assert!(stderr.contains("run already exists"), "{stderr}");
        assert_eq!(std::fs::read(&evidence).unwrap(), b"original evidence");
        std::fs::remove_file(evidence).unwrap();
    }
    assert!(!target.dir.join("lean-started").exists());
}

#[cfg(target_os = "linux")]
#[test]
fn lean_coverage_keeps_completed_edges_and_discards_failed_observations() {
    let (target, temp) = FakeTarget::new();
    target.set_coverage_worker(
        r#"import ctypes, json, os, sys
libc = ctypes.CDLL(None)
libc.shmat.argtypes = (ctypes.c_int, ctypes.c_void_p, ctypes.c_int)
libc.shmat.restype = ctypes.c_void_p
size = int(os.environ["DIFFO_LEAN_COVERAGE_MAP_SIZE"])
addr = libc.shmat(int(os.environ["DIFFO_LEAN_COVERAGE_SHMID"]), None, 0)
assert addr != ctypes.c_void_p(-1).value
bitmap = (ctypes.c_uint8 * size).from_address(addr)
for line in sys.stdin:
    request = json.loads(line)
    op = request["op"]
    if op == "coverage_info":
        print(json.dumps({"guard_count": 32, "map_size": size}))
        continue
    x = int(request["value"]["record"]["x"]["int"])
    if op == "run":
        assert not any(bitmap), "each input starts from zero"
        bitmap[x] = 1
        print("not json" if x in (1, 4) else json.dumps({"ok": {"int": str(x)}}))
    elif op == "check_q":
        assert bitmap[x] == 1, "run and check_q share one input's observations"
        print("not json" if x in (5, 8) else '{"q": "holds"}')
"#,
    );
    std::fs::write(
        target.dir.join("bin/gen.py"),
        r#"import json, sys
def sample(x):
    return {"record": {"x": {"int": str(x)}}}
mutations = iter([2, 3, 4, 5, 4, 5, 6])
for line in sys.stdin:
    op = json.loads(line)["op"]
    if op == "describe":
        print('{"restrictions": []}')
    elif op == "seeds":
        print(json.dumps({"samples": [sample(x) for x in [1, 2, 8]]}))
    elif op == "fuzz":
        print(json.dumps({"sample": sample(next(mutations))}))
"#,
    )
    .unwrap();

    let output = target.fuzz_with_lean_coverage(&temp, "primary");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        output.status.code(),
        Some(1),
        "semantic incidents remain: {stderr}"
    );
    assert!(
        stderr.contains("seed_edges=1 mutation_edges=2 coverage_only=2"),
        "{stderr}"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("seed_edges"));
    let run_dir = temp.path().join("out/primary");
    let rows: Vec<serde_json::Value> = rows(&run_dir)
        .iter()
        .map(|row| serde_json::from_str(row).unwrap())
        .collect();
    assert_eq!(rows.len(), 10);
    for (index, check_q) in [(0, false), (2, true), (5, false), (6, true)] {
        let row = &rows[index];
        assert_eq!(row["incident"]["role"], "lean", "{row}");
        assert_eq!(row["timing_ns"].get("check_q").is_some(), check_q, "{row}");
    }
    assert_eq!(rows[7]["omitted"], "quarantined");
    assert_eq!(rows[8]["omitted"], "quarantined");
    let summary: serde_json::Value =
        serde_json::from_slice(&std::fs::read(run_dir.join("u.summary.json")).unwrap()).unwrap();
    assert_eq!(summary["findings"], serde_json::json!({}));
    for key in ["seed_edges", "mutation_edges", "coverage_only"] {
        assert!(summary.get(key).is_none(), "{key} is progress, not evidence");
    }
    let report = diffo()
        .args(["report", "--output"])
        .arg(temp.path().join("out"))
        .output()
        .unwrap();
    assert!(report.status.success());
    let report = String::from_utf8_lossy(&report.stdout);
    assert!(
        report.lines().any(|line| {
            line.split_whitespace().take(3).eq(["u", "primary", "10"])
        }),
        "{report}"
    );
}

#[test]
fn run_help_names_the_subcommands() {
    let output = diffo().arg("--help").output().expect("the binary runs");
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).expect("utf-8 help");
    for subcommand in ["run", "report", "replay"] {
        assert!(text.contains(subcommand), "help names {subcommand}");
    }
    let run_help = diffo().args(["run", "--help"]).output().expect("runs");
    let run_text = String::from_utf8(run_help.stdout).expect("utf-8 run help");
    assert!(
        run_text.contains("0 clean evidence") && run_text.contains("2 bad invocation"),
        "the run help names its exit codes: {run_text}"
    );
    assert!(
        run_text.contains("fuzz"),
        "the run help names the fuzz mode: {run_text}"
    );
}

/// Fuzz mode end to end over the fake workers: the seeds' rows keep their
/// cohort, every mutated execution that drew a value writes one fuzz row,
/// the budget counts rows, and the summary stays in the pilot's schema.
#[test]
fn fuzz_mode_observes_through_the_same_rows_and_honors_the_budget() {
    let (target, temp) = FakeTarget::new();
    #[cfg(target_os = "linux")]
    target.set_coverage_worker("raise AssertionError('plain fuzz must not launch this worker')\n");
    let out = temp.path().join("out-fuzz");
    let output = diffo()
        .args([
            "run",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
            "--generator",
            "primary",
            "--mode",
            "fuzz",
            "--count",
            "12",
            "--seed",
            "5",
            "--output",
            out.to_str().expect("utf-8 output"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert!(
        output.status.success(),
        "a clean fuzz run exits 0: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // Statistics go to stderr; stdout stays clean for the one-line report.
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        !stdout.contains("diffo-fuzz"),
        "the fuzzer's progress does not touch stdout: {stdout}"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("diffo-fuzz: 12 rows"),
        "the fuzzer reports its final count on stderr: {stderr}"
    );
    assert!(!stderr.contains("seed_edges="), "{stderr}");

    let run_dir = out.join("primary");
    let rows = rows(&run_dir);
    // Two seed rows, then one row per execution that drew a value: the
    // budget is rows, so 12 executions beyond the seeds.
    assert_eq!(rows.len(), 14);
    assert!(
        rows[0].starts_with(r#"{"id":1,"source":"seed","batch":-1,"#),
        "the seeds keep their cohort: {}",
        rows[0]
    );
    assert!(
        rows[2].starts_with(r#"{"id":3,"source":"fuzz","batch":null,"#),
        "fuzz rows carry source fuzz and no batch: {}",
        rows[2]
    );

    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(run_dir.join("u.summary.json")).expect("the summary"),
    )
    .expect("a summary");
    assert_eq!(summary["mode"], "fuzz");
    assert_eq!(summary["inputs"], 14);
    assert_eq!(summary["incidents"], serde_json::json!({}));
    assert_eq!(summary["generator_incidents"], serde_json::json!([]));
    // The seeds batch record, the campaign's shape and id.
    let batches = summary["batches"].as_array().expect("a batches list");
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0]["id"], -1);
    assert_eq!(batches[0]["source"], "seed");
    assert_eq!(batches[0]["returned"], 2);
    assert!(batches[0]["generator_ns"].as_u64().expect("nanoseconds") > 0);
    // An execution can hit the driver's x == 7 budget rejection; that is
    // the one omission a fuzz run can record here, and it still counts as
    // an input.
    let driver_budget = summary["omitted"]["driver_budget"].as_u64().unwrap_or(0);
    assert!(
        summary["omitted"]
            .as_object()
            .expect("an omitted table")
            .keys()
            .all(|reason| reason == "driver_budget"),
        "the only omissions are budget rejections: {summary}"
    );
    assert_eq!(
        summary["classified"].as_u64().expect("a count") + driver_budget,
        summary["inputs"],
        "every input classified or budget-omitted"
    );
    // The cohorts: the seeds', then the fuzzer's own.
    assert_eq!(summary["by_source"]["seed"]["inputs"], 2);
    assert_eq!(summary["by_source"]["fuzz"]["inputs"], 12);
    let fuzz_cells: u64 = summary["by_source"]["fuzz"]["cells"]
        .as_object()
        .expect("a cells table")
        .values()
        .map(|v| v.as_u64().expect("a count"))
        .sum();
    assert_eq!(
        fuzz_cells + driver_budget,
        12,
        "every fuzz row classified or budget-omitted"
    );
    let expected_line = format!(
        "u: {}/{} classified; {} classes",
        summary["classified"],
        summary["inputs"],
        summary["findings"].as_object().unwrap().len()
    );
    assert!(
        stdout.contains(&expected_line),
        "the fuzz run reports the pilot's one line: {stdout} (wanted {expected_line})"
    );

    // The same budget in random mode reaches the same inputs.
    let out_random = temp.path().join("out-random");
    let output = diffo()
        .args([
            "run",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
            "--generator",
            "primary",
            "--mode",
            "random",
            "--count",
            "12",
            "--seed",
            "42",
            "--output",
            out_random.to_str().expect("utf-8 output"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert!(output.status.success(), "the random run exits clean");
    let random_summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out_random.join("primary").join("u.summary.json"))
            .expect("the summary"),
    )
    .expect("a summary");
    assert_eq!(
        random_summary["inputs"], summary["inputs"],
        "the same --count reaches the same inputs in both modes"
    );

    // A second fuzz run in the same directory is refused, as in random
    // mode.
    let output = diffo()
        .args([
            "run",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
            "--generator",
            "primary",
            "--mode",
            "fuzz",
            "--count",
            "12",
            "--output",
            out.to_str().expect("utf-8 output"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(
        output.status.code(),
        Some(2),
        "an existing run is refused: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// A generator that refuses every buffer with the defined overrun refusal
/// never draws a row: the run stops at its refusal cap, records the
/// refusal-cap generator incident with its counts, and exits unclean —
/// never a clean exit with fewer inputs than asked for.
#[test]
fn a_fuzz_run_that_refuses_everything_ends_unclean() {
    let (target, temp) = FakeTarget::with_gen_behavior(GenBehavior::AlwaysRefuse);
    let out = temp.path().join("out-refusing");
    let output = diffo()
        .args([
            "run",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
            "--generator",
            "primary",
            "--mode",
            "fuzz",
            "--count",
            "6",
            "--seed",
            "5",
            "--output",
            out.to_str().expect("utf-8 output"),
        ])
        .output()
        .expect("the diffo binary runs");
    // The evidence is unclean: the generator incident makes exit 1.
    assert_eq!(
        output.status.code(),
        Some(1),
        "a capped run exits 1: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out.join("primary").join("u.summary.json")).expect("the summary"),
    )
    .expect("a summary");
    // Only the seeds were ever observed, and the batch record says so.
    assert_eq!(summary["inputs"], 2);
    assert_eq!(summary["by_source"]["seed"]["inputs"], 2);
    assert!(
        summary["by_source"].get("fuzz").is_none(),
        "no fuzz cohort: {}",
        summary["by_source"]
    );
    assert_eq!(
        summary["batches"][0]["returned"], 2,
        "the seeds batch record is written despite the cap"
    );
    // The refusal-cap incident carries the counts.
    let incidents = summary["generator_incidents"]
        .as_array()
        .expect("incidents");
    assert_eq!(incidents.len(), 1, "one generator incident: {incidents:?}");
    assert_eq!(incidents[0]["op"], "fuzz");
    assert_eq!(incidents[0]["reason"], "refusal_cap");
    assert_eq!(incidents[0]["rows"], 0);
    assert_eq!(
        incidents[0]["refusals"].as_u64().expect("refusals"),
        6 * 8,
        "the cap is budget times the ratio"
    );
    assert!(incidents[0]["requests"].as_u64().expect("requests") >= 48);
}

/// A legal `seeds: []` with a positive budget leaves the fuzzer nothing to
/// mutate: the run records an `empty_seed_corpus` generator incident with
/// the seeds facts and exits unclean — a fuzzer that cannot start cannot
/// promise a budget.
#[test]
fn an_empty_seed_list_with_a_budget_ends_unclean() {
    let (target, temp) = FakeTarget::with_gen_behavior(GenBehavior::EmptySeeds);
    let out = temp.path().join("out-empty-seeds");
    let output = diffo()
        .args([
            "run",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
            "--generator",
            "primary",
            "--mode",
            "fuzz",
            "--count",
            "6",
            "--seed",
            "5",
            "--output",
            out.to_str().expect("utf-8 output"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(
        output.status.code(),
        Some(1),
        "an empty-corpus run exits 1: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(out.join("primary").join("u.summary.json")).expect("the summary"),
    )
    .expect("a summary");
    // Nothing was observed at all, and the batch record says the generator
    // answered with nothing.
    assert_eq!(summary["inputs"], 0);
    assert_eq!(summary["by_source"], serde_json::json!({}));
    assert_eq!(summary["batches"][0]["id"], -1);
    assert_eq!(summary["batches"][0]["returned"], 0);
    let incidents = summary["generator_incidents"]
        .as_array()
        .expect("incidents");
    assert_eq!(incidents.len(), 1, "one generator incident: {incidents:?}");
    assert_eq!(incidents[0]["op"], "fuzz");
    assert_eq!(incidents[0]["reason"], "empty_seed_corpus");
    assert_eq!(incidents[0]["seeds"], 0);
    // No process ever misbehaved.
    assert_eq!(summary["incidents"], serde_json::json!({}));
}

#[test]
fn a_campaign_over_fake_workers_matches_the_pilots_shapes() {
    let (target, temp) = FakeTarget::new();
    let output = target.run(&temp, &[]);
    assert!(
        output.status.success(),
        "a clean campaign exits 0: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("u: 8/8 classified; 1 classes"),
        "the pilot's one-line report: {stdout}"
    );

    let run_dir = temp.path().join("out/primary");
    // Two seeds plus one generate batch of 6.
    let rows = rows(&run_dir);
    assert_eq!(rows.len(), 8);
    // The first seed row, byte for byte as to_pilot_line writes it — with
    // the run's own (nondeterministic) timing values spliced in.
    let timing = |row: &str| {
        let start =
            row.find(r#""timing_ns":"#).expect("the row times itself") + r#""timing_ns":"#.len();
        let end = start + row[start..].find('}').expect("a timing object") + 1;
        row[start..end].to_string()
    };
    let expected_first_row = |timing: &str| {
        format!(
            r#"{{"id":1,"source":"seed","batch":-1,"value":{{"record":{{"x":{{"int":"0"}}}}}},"original":{{"error":"ValueError: zero"}},"lean":{{"rejected":"precondition"}},"q":null,"timing_ns":{timing},"cell":"accepted_excluded","original_kind":"error:ValueError","lean_kind":"rejected:precondition","q_row":"excluded","verdict":"spec_excludes_input","comparison_rule":null,"finding_class":"spec_excludes_input|error:ValueError|rejected:precondition|excluded"}}"#
        )
    };
    assert_eq!(
        rows[0],
        expected_first_row(&timing(&rows[0])),
        "the finding row's full pilot byte shape"
    );
    let expected_agree_row = |timing: &str| {
        format!(
            r#"{{"id":2,"source":"seed","batch":-1,"value":{{"record":{{"x":{{"int":"3"}}}}}},"original":{{"ok":{{"int":"3"}}}},"lean":{{"ok":{{"int":"3"}}}},"q":{{"q":"holds"}},"timing_ns":{timing},"cell":"accepted_covered","original_kind":"ok","lean_kind":"ok","q_row":"holds","verdict":"agree","comparison_rule":"exact_value"}}"#
        )
    };
    assert_eq!(rows[1], expected_agree_row(&timing(&rows[1])));
    assert!(
        rows[2].contains(r#""source":"random","batch":0,"#),
        "random rows carry their batch: {}",
        rows[2]
    );

    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(run_dir.join("u.summary.json")).expect("the summary"),
    )
    .expect("a summary");
    assert_eq!(summary["schema"], 1);
    assert_eq!(summary["mode"], "generated");
    assert_eq!(summary["batch_size"], 500);
    assert_eq!(summary["random_requested"], 6);
    assert_eq!(summary["pinned_commits"]["original"], COMMIT);
    assert_eq!(summary["raw_file"], "u.jsonl.gz");
    // cells sum to classified; nothing was omitted and no incident ran.
    let cell_sum: u64 = summary["cells"]
        .as_object()
        .expect("cells")
        .values()
        .map(|v| v.as_u64().expect("a count"))
        .sum();
    assert_eq!(cell_sum, summary["classified"]);
    assert_eq!(summary["classified"], 8);
    assert_eq!(summary["omitted"], serde_json::json!({}));
    assert_eq!(summary["incidents"], serde_json::json!({}));
    assert_eq!(summary["generator_incidents"], serde_json::json!([]));
    // The generator's describe arrived: restrictions, description, policy.
    assert_eq!(summary["restrictions"][0]["id"], "x_budget");
    assert_eq!(summary["generator_description"]["name"], "fake");
    assert_eq!(
        summary["policy"]["declared_errors"]["u"],
        serde_json::json!(["ValueError"])
    );
    // Batches: seeds at -1, then one generate batch with its drawn seed.
    assert_eq!(summary["batches"][0]["id"], -1);
    assert_eq!(summary["batches"][0]["source"], "seed");
    assert_eq!(summary["batches"][1]["id"], 0);
    assert_eq!(summary["batches"][1]["count"], 6);
    assert_eq!(summary["batches"][1]["returned"], 6);
    assert!(summary["batches"][1]["seed"].is_u64());
    // Timing means are divided per side.
    assert!(
        summary["timing_ns"]["driver"]["mean"]
            .as_f64()
            .expect("mean")
            > 0.0
    );

    // The seeds carry the finding: x == 0 raises, the model excludes it.
    let class = "spec_excludes_input|error:ValueError|rejected:precondition|excluded";
    let finding = &summary["findings"][class];
    assert_eq!(finding["count"], 2);
    assert_eq!(finding["smallest_observed_id"], 1);
    assert_eq!(finding["reduction"]["status"], "reduced");
    // Nothing kept means the witness is the original row as-is, id, source
    // and batch included — the pilot's `best` starts as the row and is
    // returned untouched. A kept candidate would carry none of those.
    let witness = &finding["reduction"]["witness"];
    assert_eq!(
        witness["value"],
        serde_json::json!({"record": {"x": {"int": "0"}}})
    );
    assert_eq!(witness["id"], 1);
    assert_eq!(witness["source"], "seed");
    assert_eq!(witness["batch"], -1);
    assert_eq!(witness["cell"], "accepted_excluded");
    assert_eq!(
        witness["original"],
        serde_json::json!({"error": "ValueError: zero"})
    );
    assert!(witness["timing_ns"].is_object());
    assert_eq!(
        finding["reduction"]["restrictions"],
        serde_json::json!({"x_budget": true, "x_nonneg": true, "x_text": true})
    );

    // The run writes the finding document under the target's findings/.
    let finding_path = target
        .dir
        .join("findings/0001-u-spec_excludes_input/finding.json");
    let document: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(&finding_path).unwrap_or_else(|error| {
            panic!(
                "the finding document at {}: {error}",
                finding_path.display()
            )
        }),
    )
    .expect("a finding document");
    assert_eq!(document["theorem"], "T.u_proven");
    assert_eq!(document["cell"], "accepted_excluded");
    assert_eq!(document["q_row"], "excluded");
    assert_eq!(document["kind"], "spec_excludes_input");
    assert_eq!(
        document["input"],
        serde_json::json!({"record": {"x": {"int": "0"}}})
    );
    assert_eq!(
        document["original"],
        serde_json::json!({"error": "ValueError: zero"})
    );
    assert_eq!(
        document["lean"],
        serde_json::json!({"rejected": "precondition"})
    );
    assert_eq!(document["comparison_rule"], serde_json::json!(null));
    assert_eq!(
        document["restriction_state"],
        serde_json::json!({"x_budget": true, "x_nonneg": true, "x_text": true})
    );
    assert_eq!(
        document["active_budget"],
        serde_json::json!({"x_budget": null})
    );
    // The fake target's documented restriction holds at the witness, so it
    // is one of the document's active documented restrictions.
    assert_eq!(
        document["active_documented_restrictions"],
        serde_json::json!(["x_text"])
    );
    assert_eq!(
        document["occurrences_including_seeds"],
        serde_json::json!({"primary": 2})
    );
    assert_eq!(document["cpython_commit"], COMMIT);
    assert_eq!(document["formalization_commit"], COMMIT);
    assert!(document.get("reason").is_none(), "reason is hand-finished");
    assert!(
        document.get("unguarded_model").is_none(),
        "unguarded_model is hand-finished"
    );
}

#[test]
fn a_second_run_in_the_same_directory_is_refused() {
    let (target, temp) = FakeTarget::new();
    assert!(target.run(&temp, &[]).status.success());
    let second = target.run(&temp, &[]);
    assert_eq!(second.status.code(), Some(2), "a refusal is a config error");
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        stderr.contains("run already exists"),
        "the pilot's refusal: {stderr}"
    );
}

#[test]
fn a_worker_failure_is_an_incident_and_a_nonzero_exit() {
    let dir = TempDir::with_prefix("diffo-cli-garbage-").expect("a temp dir");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("a bin dir");
    std::fs::write(
        dir.path().join("diffo.toml"),
        format!(
            r#"[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["python3", "bin/driver.py"]

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["python3", "bin/lean.py"]

[generators]
primary = ["python3", "bin/gen.py"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#
        ),
    )
    .expect("a manifest");
    std::fs::write(
        dir.path().join("compare.toml"),
        "[comparison]\nvalues = \"exact\"\nerrors = \"exact\"\n\n[declared_errors]\nu = []\n",
    )
    .expect("a policy");
    std::fs::write(bin.join("driver.py"), "print('not json')\n").expect("a driver");
    std::fs::write(bin.join("lean.py"), "").expect("a lean stub");
    std::fs::write(
        bin.join("gen.py"),
        r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    if request["op"] == "describe":
        print(json.dumps({"restrictions": []}))
    elif request["op"] == "seeds":
        print(json.dumps({"samples": [{"record": {"x": {"int": "1"}}}]}))
    elif request["op"] == "generate":
        print(json.dumps({"samples": []}))
    elif request["op"] == "check":
        print(json.dumps({"holds": {}}))
"#,
    )
    .expect("a generator");
    let output = diffo()
        .args([
            "run",
            "--target",
            dir.path().to_str().expect("utf-8"),
            "--unit",
            "u",
            "--mode",
            "random",
            "--count",
            "0",
            "--seed",
            "1",
            "--output",
            dir.path().join("out").to_str().expect("utf-8"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(output.status.code(), Some(1), "an incident exits 1");
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("out/primary/u.summary.json"))
            .expect("the summary"),
    )
    .expect("a summary");
    assert_eq!(summary["classified"], 0);
    assert_eq!(
        summary["incidents"],
        serde_json::json!({"driver:JSONDecodeError": 1})
    );
}

#[test]
fn a_wrong_generate_count_is_the_generators_incident() {
    let dir = TempDir::with_prefix("diffo-cli-batch-").expect("a temp dir");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("a bin dir");
    std::fs::write(
        dir.path().join("diffo.toml"),
        format!(
            r#"[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["python3", "bin/driver.py"]

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["python3", "bin/lean.py"]

[generators]
primary = ["python3", "bin/gen.py"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#
        ),
    )
    .expect("a manifest");
    std::fs::write(
        dir.path().join("compare.toml"),
        "[comparison]\nvalues = \"exact\"\nerrors = \"exact\"\n\n[declared_errors]\nu = []\n",
    )
    .expect("a policy");
    std::fs::write(
        bin.join("driver.py"),
        "print('{\"ok\": {\"int\": \"1\"}}')\n",
    )
    .expect("a driver");
    std::fs::write(bin.join("lean.py"), "print('{\"ok\": {\"int\": \"1\"}}')\n")
        .expect("a lean stub");
    std::fs::write(
        bin.join("gen.py"),
        r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    op = request["op"]
    if op == "describe":
        print(json.dumps({"restrictions": []}))
    elif op == "seeds":
        print(json.dumps({"samples": [{"record": {"x": {"int": "1"}}}]}))
    elif op == "generate":
        count = request["count"]
        # One draw short: the whole batch is invalid.
        print(json.dumps({"samples": [{"record": {"x": {"int": "1"}}} for _ in range(count - 1)]}))
    elif op == "check":
        print(json.dumps({"holds": {}}))
"#,
    )
    .expect("a generator");
    let output = diffo()
        .args([
            "run",
            "--target",
            dir.path().to_str().expect("utf-8"),
            "--unit",
            "u",
            "--mode",
            "random",
            "--count",
            "4",
            "--seed",
            "1",
            "--output",
            dir.path().join("out").to_str().expect("utf-8"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(
        output.status.code(),
        Some(1),
        "a generator incident exits 1"
    );
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("out/primary/u.summary.json"))
            .expect("the summary"),
    )
    .expect("a summary");
    // The seeds ran; the short batch exists nowhere.
    assert_eq!(summary["inputs"], 1);
    assert_eq!(summary["batches"][1]["returned"], 0);
    assert_eq!(
        summary["generator_incidents"],
        serde_json::json!([{
            "source": "random",
            "batch": 0,
            "reason": "invalid_sample_batch",
            "seed": summary["batches"][1]["seed"],
            "count": 4,
        }])
    );
    let rows = rows(&dir.path().join("out/primary"));
    assert_eq!(rows.len(), 1, "only the seed row exists");
}

#[test]
fn samples_keep_wire_order_and_invalid_ones_take_their_place() {
    let dir = TempDir::with_prefix("diffo-cli-order-").expect("a temp dir");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("a bin dir");
    std::fs::write(
        dir.path().join("diffo.toml"),
        format!(
            r#"[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["python3", "bin/driver.py"]

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["python3", "bin/lean.py"]

[generators]
primary = ["python3", "bin/gen.py"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#
        ),
    )
    .expect("a manifest");
    std::fs::write(
        dir.path().join("compare.toml"),
        "[comparison]\nvalues = \"exact\"\nerrors = \"exact\"\n\n[declared_errors]\nu = []\n",
    )
    .expect("a policy");
    // Both sides answer the same ok:none for every request, in a loop.
    std::fs::write(
        bin.join("driver.py"),
        "import json, sys\nfor line in sys.stdin:\n    print('{\"ok\": {\"none\": null}}')\n",
    )
    .expect("a driver");
    std::fs::write(
        bin.join("lean.py"),
        "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n    else:\n        print('{\"ok\": {\"none\": null}}')\n",
    )
    .expect("a lean stub");
    // The seeds batch: records whose fields arrive in non-alphabetical
    // wire order, with an undecodable sample between them.
    std::fs::write(
        bin.join("gen.py"),
        r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    op = request["op"]
    if op == "describe":
        print(json.dumps({"restrictions": []}))
    elif op == "seeds":
        print('{"samples": ['
              '{"record": {"z": {"int": "1"}, "a": {"int": "2"}}}, '
              '{"nope": [1]}, '
              '{"record": {"z": {"int": "3"}, "a": {"int": "4"}}}]}')
    elif op == "check":
        print(json.dumps({"holds": {}}))
"#,
    )
    .expect("a generator");
    let output = diffo()
        .args([
            "run",
            "--target",
            dir.path().to_str().expect("utf-8"),
            "--unit",
            "u",
            "--mode",
            "random",
            "--count",
            "0",
            "--seed",
            "1",
            "--output",
            dir.path().join("out").to_str().expect("utf-8"),
        ])
        .output()
        .expect("the diffo binary runs");
    // An invalid_input omission makes the evidence malformed: exit 1, the
    // pilot's own verdict, while the run itself completes.
    assert_eq!(output.status.code(), Some(1));
    let rows = rows(&dir.path().join("out/primary"));
    assert_eq!(rows.len(), 3, "one row per sample, in batch order");
    // Wire order is kept byte for byte: `z` arrives before `a`, ahead of
    // the rest of the row.
    assert!(
        rows[0].starts_with(
            r#"{"id":1,"source":"seed","batch":-1,"value":{"record":{"z":{"int":"1"},"a":{"int":"2"}}},"original":"#
        ),
        "the record keeps the generator's field order: {}",
        rows[0]
    );
    // The undecodable sample takes its own sequence position, with no value.
    assert_eq!(
        rows[1],
        r#"{"id":2,"source":"seed","batch":-1,"omitted":"invalid_input","timing_ns":{}}"#
    );
    assert!(
        rows[2].starts_with(
            r#"{"id":3,"source":"seed","batch":-1,"value":{"record":{"z":{"int":"3"},"a":{"int":"4"}}},"original":"#
        )
    );
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("out/primary/u.summary.json"))
            .expect("the summary"),
    )
    .expect("a summary");
    assert_eq!(summary["inputs"], 3);
    assert_eq!(summary["classified"], 2);
    assert_eq!(summary["omitted"], serde_json::json!({"invalid_input": 1}));
}

#[test]
fn a_non_list_samples_reply_is_invalid_sample_batch() {
    for samples in ["{}", "3"] {
        let dir = TempDir::with_prefix("diffo-cli-shape-").expect("a temp dir");
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).expect("a bin dir");
        std::fs::write(
            dir.path().join("diffo.toml"),
            format!(
                r#"[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["python3", "bin/driver.py"]

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["python3", "bin/lean.py"]

[generators]
primary = ["python3", "bin/gen.py"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#
            ),
        )
        .expect("a manifest");
        std::fs::write(
            dir.path().join("compare.toml"),
            "[comparison]\nvalues = \"exact\"\nerrors = \"exact\"\n\n[declared_errors]\nu = []\n",
        )
        .expect("a policy");
        std::fs::write(
            bin.join("driver.py"),
            "print('{\"ok\": {\"none\": null}}')\n",
        )
        .expect("a driver");
        std::fs::write(bin.join("lean.py"), "print('{\"ok\": {\"none\": null}}')\n")
            .expect("a lean stub");
        std::fs::write(
            bin.join("gen.py"),
            format!(
                r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    op = request["op"]
    if op == "describe":
        print(json.dumps({{"restrictions": []}}))
    elif op == "seeds":
        print('{{"samples": {samples}}}')
    elif op == "check":
        print(json.dumps({{"holds": {{}}}}))
"#
            ),
        )
        .expect("a generator");
        let output = diffo()
            .args([
                "run",
                "--target",
                dir.path().to_str().expect("utf-8"),
                "--unit",
                "u",
                "--mode",
                "random",
                "--count",
                "0",
                "--seed",
                "1",
                "--output",
                dir.path().join("out").to_str().expect("utf-8"),
            ])
            .output()
            .expect("the diffo binary runs");
        assert_eq!(
            output.status.code(),
            Some(1),
            "a generator incident exits 1"
        );
        let summary: serde_json::Value = serde_json::from_str(
            &std::fs::read_to_string(dir.path().join("out/primary/u.summary.json"))
                .expect("the summary"),
        )
        .expect("a summary");
        // A samples value that is not a list is the pilot's
        // invalid_sample_batch, for seeds and generate alike.
        assert_eq!(
            summary["generator_incidents"],
            serde_json::json!([{
                "source": "seed",
                "batch": -1,
                "reason": "invalid_sample_batch",
            }])
        );
        assert_eq!(summary["batches"][0]["returned"], 0);
        assert_eq!(summary["inputs"], 0);
    }
}

#[test]
fn a_transport_batch_failure_logs_one_incident() {
    let dir = TempDir::with_prefix("diffo-cli-transport-").expect("a temp dir");
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("a bin dir");
    std::fs::write(
        dir.path().join("diffo.toml"),
        format!(
            r#"[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["python3", "bin/driver.py"]

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["python3", "bin/lean.py"]

[generators]
primary = ["python3", "bin/gen.py"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#
        ),
    )
    .expect("a manifest");
    std::fs::write(
        dir.path().join("compare.toml"),
        "[comparison]\nvalues = \"exact\"\nerrors = \"exact\"\n\n[declared_errors]\nu = []\n",
    )
    .expect("a policy");
    std::fs::write(
        bin.join("driver.py"),
        "print('{\"ok\": {\"none\": null}}')\n",
    )
    .expect("a driver");
    std::fs::write(bin.join("lean.py"), "print('{\"ok\": {\"none\": null}}')\n")
        .expect("a lean stub");
    // The generator answers the seeds, then sends a line that is not JSON
    // for the generate batch: a transport incident, not a shape violation.
    std::fs::write(
        bin.join("gen.py"),
        r#"import json, sys
for line in sys.stdin:
    request = json.loads(line)
    op = request["op"]
    if op == "describe":
        print(json.dumps({"restrictions": []}))
    elif op == "seeds":
        print(json.dumps({"samples": [{"record": {"x": {"int": "1"}}}]}))
    elif op == "generate":
        print("not json at all")
    elif op == "check":
        print(json.dumps({"holds": {}}))
"#,
    )
    .expect("a generator");
    let output = diffo()
        .args([
            "run",
            "--target",
            dir.path().to_str().expect("utf-8"),
            "--unit",
            "u",
            "--mode",
            "random",
            "--count",
            "4",
            "--seed",
            "1",
            "--output",
            dir.path().join("out").to_str().expect("utf-8"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(output.status.code(), Some(1));
    let summary: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(dir.path().join("out/primary/u.summary.json"))
            .expect("the summary"),
    )
    .expect("a summary");
    // Exactly one incident, the transport's own reason — no second
    // invalid_sample_batch entry from the shape check.
    assert_eq!(
        summary["generator_incidents"]
            .as_array()
            .expect("entries")
            .len(),
        1
    );
    assert_eq!(
        summary["generator_incidents"][0],
        serde_json::json!({
            "source": "random",
            "batch": 0,
            "reason": "JSONDecodeError",
            "seed": summary["batches"][1]["seed"],
            "count": 4,
        })
    );
    assert_eq!(summary["batches"][1]["returned"], 0);
    assert_eq!(summary["inputs"], 1, "only the seed row exists");
}

/// Builds a target with the given worker scripts, for reduction-status
/// scenarios. The policy declares ValueError for the unit `u`.
fn scripted_target(dir: &TempDir, driver: &str, lean: &str, generator_script: &str) -> PathBuf {
    let bin = dir.path().join("bin");
    std::fs::create_dir_all(&bin).expect("a bin dir");
    std::fs::write(
        dir.path().join("diffo.toml"),
        format!(
            r#"[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["python3", "bin/driver.py"]

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["python3", "bin/lean.py"]

[generators]
primary = ["python3", "bin/gen.py"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#
        ),
    )
    .expect("a manifest");
    std::fs::write(
        dir.path().join("compare.toml"),
        "[comparison]\nvalues = \"exact\"\nerrors = \"exact\"\n\n[declared_errors]\nu = [\"ValueError\"]\n",
    )
    .expect("a policy");
    std::fs::write(bin.join("driver.py"), driver).expect("a driver");
    std::fs::write(bin.join("lean.py"), lean).expect("a lean adapter");
    std::fs::write(bin.join("gen.py"), generator_script).expect("a generator");
    dir.path().to_path_buf()
}

fn run_cli(target: &Path, out: &Path, count: &str, seed: &str) -> std::process::Output {
    diffo()
        .args([
            "run",
            "--target",
            target.to_str().expect("utf-8 target"),
            "--unit",
            "u",
            "--mode",
            "random",
            "--count",
            count,
            "--seed",
            seed,
            "--output",
            out.to_str().expect("utf-8 output"),
        ])
        .output()
        .expect("the diffo binary runs")
}

fn summary_of(out: &Path) -> serde_json::Value {
    serde_json::from_str(
        &std::fs::read_to_string(out.join("primary/u.summary.json")).expect("the summary"),
    )
    .expect("a summary")
}

const SIDE_STUBS_OK: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n        continue\n    x = int(request[\"value\"][\"record\"][\"x\"][\"int\"])\n    if x == 0:\n        print('{\"error\": \"ValueError: zero\"}')\n    else:\n        print(json.dumps({\"ok\": {\"int\": str(x)}}))\n";

/// The adapter rejects the finding input at its precondition and covers
/// everything else, so a driver error on x == 0 is a spec exclusion.
const PRECONDITION_LEAN: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n        continue\n    x = int(request[\"value\"][\"record\"][\"x\"][\"int\"])\n    if x == 0:\n        print('{\"rejected\": \"precondition\"}')\n    else:\n        print(json.dumps({\"ok\": {\"int\": str(x)}}))\n";

/// The adapter covers every input, so a driver setup rejection is a
/// covered_setup_rejection.
const OK_LEAN: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n        continue\n    x = int(request[\"value\"][\"record\"][\"x\"][\"int\"])\n    print(json.dumps({\"ok\": {\"int\": str(x)}}))\n";

/// A generator that seeds one finding and draws one repeat of it.
const FINDING_GEN: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    op = request[\"op\"]\n    if op == \"describe\":\n        print(json.dumps({\"restrictions\": [\n            {\"id\": \"x_budget\", \"kind\": \"budget\", \"source\": \"t\", \"quote\": \"q\", \"units\": [\"u\"]},\n            {\"id\": \"x_nonneg\", \"kind\": \"checked\", \"source\": \"t\", \"quote\": \"q\", \"units\": [\"u\"]},\n        ]}))\n    elif op == \"seeds\":\n        print(json.dumps({\"samples\": [{\"record\": {\"x\": {\"int\": \"0\"}}}]}))\n    elif op == \"generate\":\n        count = request[\"count\"]\n        print(json.dumps({\"samples\": [{\"record\": {\"x\": {\"int\": \"0\"}}} for _ in range(count)]}))\n    elif op == \"check\":\n        print(json.dumps({\"holds\": {\"x_budget\": True, \"x_nonneg\": True}}))\n";

/// A generator whose `check` names the wrong restrictions.
const WRONG_CHECK_GEN: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    op = request[\"op\"]\n    if op == \"describe\":\n        print(json.dumps({\"restrictions\": [\n            {\"id\": \"x_budget\", \"kind\": \"budget\", \"source\": \"t\", \"quote\": \"q\", \"units\": [\"u\"]},\n        ]}))\n    elif op == \"seeds\":\n        print(json.dumps({\"samples\": [{\"record\": {\"x\": {\"int\": \"0\"}}}]}))\n    elif op == \"generate\":\n        print(json.dumps({\"samples\": []}))\n    elif op == \"check\":\n        print(json.dumps({\"holds\": {\"bogus\": True}}))\n";

#[test]
fn a_wrong_check_reduces_to_infrastructure() {
    let dir = TempDir::with_prefix("diffo-cli-infra-").expect("a temp dir");
    let target = scripted_target(&dir, SIDE_STUBS_OK, PRECONDITION_LEAN, WRONG_CHECK_GEN);
    let output = run_cli(&target, &dir.path().join("out"), "0", "1");
    assert_eq!(output.status.code(), Some(1), "infrastructure exits 1");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("infrastructure"),
        "the run warns about the reduction: {stderr}"
    );
    let finding = &summary_of(&dir.path().join("out"))["findings"]["spec_excludes_input|error:ValueError|rejected:precondition|excluded"];
    let reduction = &finding["reduction"];
    assert_eq!(reduction["status"], "infrastructure");
    assert_eq!(reduction["attempts"], 0);
    assert_eq!(
        reduction["incidents"][0]["reason"],
        "invalid_restriction_check"
    );
}

/// The driver rejects setup for x == 0 while the adapter covers it.
const SETUP_DRIVER: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n        continue\n    print('{\"rejected\": \"setup\"}')\n";

#[test]
fn a_setup_rejection_reduces_to_not_a_public_output() {
    let dir = TempDir::with_prefix("diffo-cli-setup-").expect("a temp dir");
    let target = scripted_target(&dir, SETUP_DRIVER, OK_LEAN, FINDING_GEN);
    let output = run_cli(&target, &dir.path().join("out"), "1", "1");
    // not_a_public_output is a complete reduction: the evidence is clean.
    assert!(output.status.success(), "a clean reduction exits 0");
    let finding = &summary_of(&dir.path().join("out"))["findings"]["covered_setup_rejection|rejected:setup|ok|no_original_output"];
    let reduction = &finding["reduction"];
    assert_eq!(reduction["status"], "not_a_public_output");
    // The witness is the full row, kept as it was observed.
    assert_eq!(reduction["witness"]["value"]["record"]["x"]["int"], "0");
    assert_eq!(reduction["witness"]["cell"], "rejected_covered");
}

/// The driver refuses x == 0 at a precondition the original enforces.
const PRECONDITION_DRIVER: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    x = int(request[\"value\"][\"record\"][\"x\"][\"int\"])\n    if x == 0:\n        print('{\"rejected\": \"precondition\"}')\n    else:\n        print(json.dumps({\"ok\": {\"int\": str(x)}}))\n";

/// An adapter that cannot answer x == 0: asking it would be an incident.
const NO_ZERO_LEAN: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n        continue\n    x = int(request[\"value\"][\"record\"][\"x\"][\"int\"])\n    print(\"garbage\" if x == 0 else json.dumps({\"ok\": {\"int\": str(x)}}))\n";

#[test]
fn a_driver_precondition_rejection_is_counted_and_never_compared() {
    let dir = TempDir::with_prefix("diffo-cli-driver-precondition-").expect("a temp dir");
    let target = scripted_target(&dir, PRECONDITION_DRIVER, NO_ZERO_LEAN, FINDING_GEN);
    let output = run_cli(&target, &dir.path().join("out"), "2", "1");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary = summary_of(&dir.path().join("out"));
    let inputs = summary["inputs"].as_u64().expect("an input count");
    assert!(inputs > 0);
    assert_eq!(
        summary["omitted"],
        serde_json::json!({"driver_precondition": inputs})
    );
    assert_eq!(summary["classified"], 0);
    assert_eq!(summary["incidents"], serde_json::json!({}));
    assert_eq!(summary["findings"], serde_json::json!({}));
}

/// The driver answers the finding once, then fails on the same input: the
/// witness's fingerprint lands in quarantine before the reductions run.
const QUARANTINE_DRIVER: &str = "import json, sys\nseen = False\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n        continue\n    x = int(request[\"value\"][\"record\"][\"x\"][\"int\"])\n    if seen:\n        print(\"garbage\")\n    elif x == 0:\n        seen = True\n        print('{\"error\": \"ValueError: zero\"}')\n    else:\n        print(json.dumps({\"ok\": {\"int\": str(x)}}))\n";

#[test]
fn a_quarantined_witness_reduces_to_quarantined() {
    let dir = TempDir::with_prefix("diffo-cli-quarantine-").expect("a temp dir");
    let target = scripted_target(&dir, QUARANTINE_DRIVER, PRECONDITION_LEAN, FINDING_GEN);
    let output = run_cli(&target, &dir.path().join("out"), "1", "1");
    assert_eq!(output.status.code(), Some(1));
    let summary = summary_of(&dir.path().join("out"));
    assert_eq!(
        summary["incidents"],
        serde_json::json!({"driver:JSONDecodeError": 1})
    );
    let finding =
        &summary["findings"]["spec_excludes_input|error:ValueError|rejected:precondition|excluded"];
    let reduction = &finding["reduction"];
    assert_eq!(reduction["status"], "quarantined");
    assert_eq!(reduction["attempts"], 0);
}

/// The driver fails on the first shrink candidate (x == 0), aborting the
/// shrink after the original.
const INTERRUPT_DRIVER: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n        continue\n    x = int(request[\"value\"][\"record\"][\"x\"][\"int\"])\n    if x == 7:\n        print('{\"error\": \"ValueError: seven\"}')\n    elif x == 0:\n        print(\"garbage\")\n    else:\n        print(json.dumps({\"ok\": {\"int\": str(x)}}))\n";

const INTERRUPT_LEAN: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    if request[\"op\"] == \"check_q\":\n        print('{\"q\": \"holds\"}')\n        continue\n    x = int(request[\"value\"][\"record\"][\"x\"][\"int\"])\n    if x == 7:\n        print('{\"rejected\": \"precondition\"}')\n    else:\n        print(json.dumps({\"ok\": {\"int\": str(x)}}))\n";

const INTERRUPT_GEN: &str = "import json, sys\nfor line in sys.stdin:\n    request = json.loads(line)\n    op = request[\"op\"]\n    if op == \"describe\":\n        print(json.dumps({\"restrictions\": [\n            {\"id\": \"x_budget\", \"kind\": \"budget\", \"source\": \"t\", \"quote\": \"q\", \"units\": [\"u\"]},\n            {\"id\": \"x_nonneg\", \"kind\": \"checked\", \"source\": \"t\", \"quote\": \"q\", \"units\": [\"u\"]},\n        ]}))\n    elif op == \"seeds\":\n        print(json.dumps({\"samples\": [{\"record\": {\"x\": {\"int\": \"7\"}}}]}))\n    elif op == \"generate\":\n        count = request[\"count\"]\n        seed = request[\"seed\"]\n        print(json.dumps({\"samples\": [\n            {\"record\": {\"x\": {\"int\": str(seed % 3 + i + 1)}}} for i in range(count)\n        ]}))\n    elif op == \"check\":\n        print(json.dumps({\"holds\": {\"x_budget\": True, \"x_nonneg\": True}}))\n";

#[test]
fn an_incident_mid_shrink_reduces_to_interrupted() {
    let dir = TempDir::with_prefix("diffo-cli-interrupt-").expect("a temp dir");
    let target = scripted_target(&dir, INTERRUPT_DRIVER, INTERRUPT_LEAN, INTERRUPT_GEN);
    let output = run_cli(&target, &dir.path().join("out"), "2", "42");
    assert_eq!(output.status.code(), Some(1));
    let finding = &summary_of(&dir.path().join("out"))["findings"]["spec_excludes_input|error:ValueError|rejected:precondition|excluded"];
    let reduction = &finding["reduction"];
    assert_eq!(reduction["status"], "interrupted");
    // One candidate (x == 0) reached the workers before the incident.
    assert_eq!(reduction["attempts"], 1);
    // Nothing was kept, so the witness is the original row, id included.
    assert_eq!(reduction["witness"]["id"], 1);
    assert_eq!(reduction["witness"]["value"]["record"]["x"]["int"], "7");
    assert_eq!(reduction["incidents"][0]["role"], "driver");
}

#[test]
fn bad_invocations_exit_two() {
    let (target, temp) = FakeTarget::new();
    let output = diffo()
        .args([
            "run",
            "--target",
            target.dir.to_str().expect("utf-8"),
            "--unit",
            "no-such-unit",
            "--mode",
            "random",
            "--count",
            "1",
            "--seed",
            "1",
            "--output",
            temp.path().join("out").to_str().expect("utf-8"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(output.status.code(), Some(2), "unknown unit exits 2");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("unknown unit"));
}

#[test]
fn the_report_tabulates_run_directories() {
    let (target, temp) = FakeTarget::new();
    assert!(target.run(&temp, &[]).status.success());
    let output = diffo()
        .args([
            "report",
            "--output",
            temp.path().join("out").to_str().expect("utf-8"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert!(output.status.success());
    let text = String::from_utf8_lossy(&output.stdout);
    assert!(text.contains("u"), "a unit row: {text}");
    assert!(text.contains("primary"), "the generator: {text}");
    assert!(text.contains("accepted_covered") || text.contains("a_cov"));
    assert!(text.contains("100.0%"), "the acceptance rate: {text}");
    assert!(text.contains("check_q"), "mean time per side: {text}");
}

#[test]
fn replay_reports_pass_and_fail_per_file() {
    let parent = TempDir::with_prefix("diffo-replay-test-").expect("a temp dir");
    // The whole target lives under a literal `target/` child, so the replay
    // can be invoked with relative paths from the parent directory.
    let target_dir = parent.path().join("target");
    let bin = target_dir.join("bin");
    std::fs::create_dir_all(&bin).expect("a bin dir");
    std::fs::write(
        target_dir.join("compare.toml"),
        "[comparison]\nvalues = \"exact\"\nerrors = \"exact\"\n\n[declared_errors]\nu = []\n",
    )
    .expect("a policy");
    // A fake `lake` on PATH that accepts anything and records the script
    // path it was handed, so the Lean files can be checked without a Lean
    // toolchain and the absolute-path rule can be pinned.
    let lake_log = parent.path().join("lake-args.log");
    let fake_bin = parent.path().join("fake-bin");
    std::fs::create_dir_all(&fake_bin).expect("a bin dir");
    std::fs::write(
        fake_bin.join("lake"),
        format!(
            "#!/bin/sh\nfor arg in \"$@\"; do\n  case \"$arg\" in *.lean) printf '%s\\n' \"$arg\" >> '{}';; esac\ndone\nexit 0\n",
            lake_log.display()
        ),
    )
    .expect("a fake lake");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(
            fake_bin.join("lake"),
            std::fs::Permissions::from_mode(0o755),
        )
        .expect("executable");
    }
    // The manifest's interpreter is named with a directory part, relative to
    // the target directory — the case that breaks when a child process runs
    // with a different working directory and a relative path.
    std::fs::write(bin.join("py"), "#!/bin/sh\nexec python3 \"$@\"\n").expect("a wrapper");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(bin.join("py"), std::fs::Permissions::from_mode(0o755))
            .expect("executable");
    }
    std::fs::write(
        target_dir.join("diffo.toml"),
        format!(
            r#"[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["python3", "bin/driver.py"]
python = "bin/py"
cwd = "."

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["python3", "bin/lean.py"]

[generators]
primary = ["python3", "bin/gen.py"]

[[unit]]
name = "u"
theorem = "T.u_proven"
"#
        ),
    )
    .expect("a manifest");
    let finding_dir = target_dir.join("findings/0001-u-spec_excludes_input");
    std::fs::create_dir_all(&finding_dir).expect("a finding dir");
    // The manifest's lean cwd, where the fake `lake` is invoked.
    std::fs::create_dir_all(target_dir.join("lean")).expect("a lean dir");
    // The recorded error text ends in whitespace; the comparison may only
    // strip the newline that `print` adds, nothing else.
    std::fs::write(
        finding_dir.join("finding.json"),
        format!(
            r#"{{
  "theorem": "T.u_proven",
  "cell": "accepted_excluded",
  "q_row": "excluded",
  "kind": "spec_excludes_input",
  "input": {{"record": {{"x": {{"int": "0"}}}}}},
  "original": {{"error": "ValueError: zero "}},
  "lean": {{"rejected": "precondition"}},
  "comparison_rule": null,
  "restriction_state": {{"x_budget": true, "x_nonneg": true}},
  "active_budget": {{"x_budget": 9}},
  "active_documented_restrictions": [],
  "occurrences_including_seeds": {{"primary": 2}},
  "cpython_commit": "{COMMIT}",
  "formalization_commit": "{COMMIT}",
  "runner_revision": "test"
}}
"#
        ),
    )
    .expect("a finding");
    std::fs::write(finding_dir.join("repro.py"), "print('ValueError: zero ')\n").expect("a repro");
    std::fs::write(finding_dir.join("Repro.lean"), "").expect("a Repro.lean");
    std::fs::write(finding_dir.join("Finding.lean"), "").expect("a Finding.lean");

    // Replay with RELATIVE paths, from the parent's directory: every path
    // the tool spawns must resolve to absolute regardless.
    let relative_finding = Path::new("target")
        .join("findings")
        .join("0001-u-spec_excludes_input");
    let pass = diffo()
        .arg("replay")
        .arg(&relative_finding)
        .arg("--target")
        .arg("target")
        .current_dir(parent.path())
        .env("PATH", {
            let mut path = fake_bin.clone().into_os_string();
            path.push(":");
            path.push(std::env::var_os("PATH").unwrap_or_default());
            path
        })
        .output()
        .expect("the diffo binary runs");
    assert!(pass.status.success(), "all three files pass");
    let text = String::from_utf8_lossy(&pass.stdout);
    assert!(text.contains("PASS repro.py"));
    assert!(text.contains("PASS Repro.lean"));
    assert!(text.contains("PASS Finding.lean"));
    // The interpreter wrapper ran: stdout carries the trailing space.
    // (If trim() were used instead of stripping one newline, this would
    // have failed above.)
    // The lean files were handed absolute paths.
    let handed = std::fs::read_to_string(&lake_log).expect("the fake lake recorded its args");
    for file in ["Repro.lean", "Finding.lean"] {
        let line = handed
            .lines()
            .find(|line| line.ends_with(file))
            .expect(file);
        assert!(
            Path::new(line).is_absolute(),
            "lake was handed the absolute path: {line}"
        );
    }

    // A repro that disagrees fails the replay; the lean files still pass.
    std::fs::write(finding_dir.join("repro.py"), "print('ValueError: other')\n")
        .expect("a wrong repro");
    let fail = diffo()
        .arg("replay")
        .arg(&relative_finding)
        .arg("--target")
        .arg("target")
        .current_dir(parent.path())
        .env("PATH", {
            let mut path = fake_bin.into_os_string();
            path.push(":");
            path.push(std::env::var_os("PATH").unwrap_or_default());
            path
        })
        .output()
        .expect("the diffo binary runs");
    assert_eq!(fail.status.code(), Some(1));
    let text = String::from_utf8_lossy(&fail.stdout);
    assert!(text.contains("FAIL repro.py"));
    assert!(text.contains("PASS Repro.lean"), "lean files still pass");

    // A missing lean cwd fails only the two lean files; the repro.py result
    // is still reported.
    std::fs::write(finding_dir.join("repro.py"), "print('ValueError: zero ')\n")
        .expect("a good repro");
    std::fs::remove_dir_all(target_dir.join("lean")).expect("the lean dir removed");
    let no_lean = diffo()
        .arg("replay")
        .arg(&finding_dir)
        .output()
        .expect("the diffo binary runs");
    assert_eq!(no_lean.status.code(), Some(1));
    let text = String::from_utf8_lossy(&no_lean.stdout);
    assert!(
        text.contains("PASS repro.py"),
        "repro still reported: {text}"
    );
    assert!(text.contains("FAIL Repro.lean"));
    assert!(text.contains("FAIL Finding.lean"));
}

// ---- check-adapter, check-restrictions, submit ----

/// Writes the fake target's adapter-fixtures.json, with the fixture's
/// expected output taken from `expect` (3 for the real driver, anything
/// else to make check 3 fail).
fn write_fixtures(target: &FakeTarget, expect: i64) {
    std::fs::write(
        target.dir.join("adapter-fixtures.json"),
        format!(
            r#"{{
                "test_root": ".",
                "echo": [{{"int": "0"}}, {{"str": "héllo"}}],
                "fixtures": [{{
                    "unit": "u", "theorem": "T.u_proven",
                    "value": {{"record": {{"x": {{"int": "3"}}}}}},
                    "source": "docs/notes.md:1",
                    "quote": "The input x is never negative; the driver says so.",
                    "expect": {expect}
                }}]
            }}"#
        ),
    )
    .expect("a fixture file");
}

#[test]
fn check_driver_examples_needs_only_original_evidence() {
    let (target, _temp) = FakeTarget::new();
    for file in ["compare.toml", "bin/lean.py", "bin/gen.py"] {
        std::fs::remove_file(target.dir.join(file)).unwrap();
    }
    let check = || {
        diffo()
            .args(["check-driver", "examples", "--target"])
            .arg(&target.dir)
            .output()
            .unwrap()
    };
    assert_eq!(check().status.code(), Some(2), "missing evidence");
    std::fs::write(
        target.dir.join("adapter-fixtures.json"),
        r#"{"fixtures":[]}"#,
    )
    .unwrap();
    assert_eq!(check().status.code(), Some(1), "empty evidence");

    write_fixtures(&target, 3);
    let output = check();
    assert!(output.status.success(), "{output:?}");
    write_fixtures(&target, 9);
    let output = check();
    assert_eq!(output.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&output.stdout).contains("docs/notes.md:1"));

    write_fixtures(&target, 3);
    std::fs::write(target.dir.join("docs/notes.md"), "different assertion\n").unwrap();
    assert_eq!(check().status.code(), Some(1), "stale citation");
}

#[test]
fn check_adapter_passes_over_fake_workers_and_skips_mutants() {
    let (target, _temp) = FakeTarget::new();
    write_fixtures(&target, 3);
    let output = diffo()
        .args([
            "check-adapter",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    // Three echo values per adapter: the file's two plus the fixture input.
    assert!(
        stdout.contains("PASS 1 codec — 3 round trips per adapter"),
        "{stdout}"
    );
    assert!(
        stdout.contains("PASS 2 determinism — 1 observations per pass, 3 passes per adapter"),
        "{stdout}"
    );
    assert!(
        stdout.contains("PASS 3 upstream examples — 1 fixtures per adapter"),
        "{stdout}"
    );
    // The fake manifest names no adapter_build: check 4 is skipped, not run.
    assert!(stdout.contains("SKIP 4 mutants"), "{stdout}");
}

#[test]
fn check_adapter_fails_when_a_fixture_expectation_is_wrong() {
    let (target, temp) = FakeTarget::new();
    write_fixtures(&target, 9);
    let output = diffo()
        .args([
            "check-adapter",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("FAIL 3 upstream examples"), "{stdout}");
    // The other checks still report their verdicts.
    assert!(stdout.contains("PASS 1 codec"), "{stdout}");
    assert!(stdout.contains("PASS 2 determinism"), "{stdout}");
    let _ = temp;
}

#[test]
fn check_adapter_refuses_a_broken_fixture_file() {
    let (target, _temp) = FakeTarget::new();
    std::fs::write(
        target.dir.join("adapter-fixtures.json"),
        "{\"fixtures\": [{\"nonsense\": true}]}",
    )
    .expect("a broken fixture file");
    let output = diffo()
        .args([
            "check-adapter",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(output.status.code(), Some(2));
}

fn planted_target() -> (FakeTarget, TempDir) {
    let (target, temp) = FakeTarget::new();
    let manifest = target.dir.join("diffo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    std::fs::write(
        manifest,
        text.replace(
            "[lean]",
            "[lean]\ncwd = \"models\"\nadapter_build = \"python3 ../bin/build.py\"",
        ),
    )
    .unwrap();
    std::fs::create_dir(target.dir.join("models")).unwrap();
    std::fs::write(target.dir.join("models/settings.txt"), "0\n").unwrap();
    std::fs::write(target.dir.join("models/build.txt"), "valid aaa\n").unwrap();
    std::fs::write(
        target.dir.join("bin/build.py"),
        r#"from pathlib import Path
raise SystemExit(int("invalid" in Path("build.txt").read_text()))
"#,
    )
    .unwrap();
    std::fs::write(
        target.dir.join("bin/lean.py"),
        r#"import json, sys
from pathlib import Path
delta = int(Path("models/settings.txt").read_text())
for line in sys.stdin:
    q = json.loads(line)
    if q["op"] == "echo":
        out = q["value"]
    else:
        x = int(q["value"]["record"]["x"]["int"])
        if x == 5 and delta == 2:
            sys.exit(1)
        out = {"int": str(x + delta if x == 4 else x)}
    print(json.dumps({"ok": out}))
"#,
    )
    .unwrap();
    (target, temp)
}

fn check_adapter_with_planted_errors(
    target: &FakeTarget,
    required: f64,
    errors: &serde_json::Value,
) -> (i32, String) {
    std::fs::write(
        target.dir.join("planted-errors.json"),
        serde_json::json!({"required": required, "errors": errors}).to_string(),
    )
    .unwrap();
    let output = diffo()
        .args(["check-adapter", "--target"])
        .arg(&target.dir)
        .output()
        .unwrap();
    assert_eq!(
        std::fs::read_to_string(target.dir.join("models/settings.txt")).unwrap(),
        "0\n"
    );
    assert_eq!(
        std::fs::read_to_string(target.dir.join("models/build.txt")).unwrap(),
        "valid aaa\n"
    );
    (
        output.status.code().expect("a normal exit"),
        String::from_utf8(output.stdout).unwrap(),
    )
}

#[test]
fn check_adapter_counts_only_planted_errors_that_apply_and_build() {
    let (target, _temp) = planted_target();
    write_fixtures(&target, 3);
    let path = target.dir.join("adapter-fixtures.json");
    let mut fixtures: serde_json::Value =
        serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    fixtures["probes"] = serde_json::json!([
        {"unit": "u", "theorem": "T.u_proven", "value": {"record": {"x": {"int": "4"}}}}
    ]);
    std::fs::write(path, fixtures.to_string()).unwrap();
    let errors = serde_json::json!([
        {"name": "offset", "file": "settings.txt", "find": "0", "replace": "1"},
        {"name": "spacing", "file": "settings.txt", "find": "0", "replace": " 0"},
        {"name": "missing", "file": "build.txt", "find": "absent", "replace": "?"},
        {"name": "duplicate", "file": "build.txt", "find": "aa", "replace": "?"},
        {"name": "broken", "file": "build.txt", "find": "valid", "replace": "invalid"}
    ]);
    for (required, code, verdict) in [(0.5, 0, "PASS"), (0.51, 1, "FAIL")] {
        let (actual, stdout) = check_adapter_with_planted_errors(&target, required, &errors);
        assert!(
            stdout.contains("PASS 1 codec — 4 round trips per adapter"),
            "{stdout}"
        );
        assert!(
            stdout.contains("PASS 2 determinism — 2 observations per pass"),
            "{stdout}"
        );
        assert!(
            stdout.contains("PASS 3 upstream examples — 1 fixtures per adapter"),
            "{stdout}"
        );
        assert!(
            stdout.contains(&format!(
                "{verdict} 4 mutants — 1 of 2 counted errors detected"
            )),
            "{stdout}"
        );
        for detail in [
            "offset: detected",
            "spacing: no battery answer changed",
            "missing: pattern absent, skipped",
            "duplicate: pattern repeated, skipped",
            "broken: does not build, skipped",
        ] {
            assert!(stdout.contains(detail), "{stdout}");
        }
        assert_eq!(actual, code, "{stdout}");
    }
}

#[test]
fn check_adapter_keeps_uncited_probes_out_of_examples_and_reports_worker_failure() {
    let (target, _temp) = planted_target();
    std::fs::write(
        target.dir.join("adapter-fixtures.json"),
        r#"{"probes": [
            {"unit": "u", "theorem": "T.u_proven", "value": {"record": {"x": {"int": "4"}}}},
            {"unit": "u", "theorem": "T.u_proven", "value": {"record": {"x": {"int": "5"}}}}
        ]}"#,
    )
    .unwrap();
    let errors = serde_json::json!([
        {"name": "offset", "file": "settings.txt", "find": "0", "replace": "1"},
        {"name": "crash", "file": "settings.txt", "find": "0", "replace": "2"}
    ]);
    let (code, stdout) = check_adapter_with_planted_errors(&target, 0.51, &errors);
    assert!(
        stdout.contains("PASS 2 determinism — 2 observations per pass"),
        "{stdout}"
    );
    assert!(stdout.contains("SKIP 3 upstream examples"), "{stdout}");
    assert!(
        stdout.contains("FAIL 4 mutants — 1 of 2 counted errors detected"),
        "{stdout}"
    );
    assert!(
        stdout.contains("crash: the worker failed during the battery"),
        "{stdout}"
    );
    assert_eq!(code, 1, "{stdout}");
}

#[test]
fn check_restrictions_confirms_and_verifies_the_quote() {
    let (target, temp) = FakeTarget::new();
    let output = diffo()
        .args([
            "check-restrictions",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--generator",
            "primary",
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("CONFIRMED u/x_nonneg at objects.c:41"),
        "{stdout}"
    );
    assert!(
        stdout.contains("FOUND documented quote x_text at docs/notes.md:Notes x_text:"),
        "{stdout}"
    );
    assert!(stdout.contains("PASS restrictions"), "{stdout}");
    // The report is the last stdout line: the pilot's record shape.
    let report: serde_json::Value =
        serde_json::from_str(stdout.lines().last().expect("the report line")).expect("a report");
    assert_eq!(report["confirmed"], true);
    assert_eq!(report["checks"][0]["confirmed"], true);
    assert_eq!(report["checks"][0]["restriction"], "x_nonneg");
    assert_eq!(
        report["checks"][0]["value"],
        serde_json::json!({"record": {"x": {"int": "-1"}}})
    );
    assert_eq!(report["documented"][0]["found"], true);
    let _ = temp;
}

#[test]
fn check_restrictions_fails_on_an_unconfirmed_restriction() {
    let (target, temp) = FakeTarget::new();
    // The cited document is gone: the documented quote cannot be found,
    // which fails the check like an unconfirmed restriction does.
    std::fs::remove_file(target.dir.join("docs/notes.md")).expect("the document removed");
    let output = diffo()
        .args([
            "check-restrictions",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
        ])
        .output()
        .expect("the diffo binary runs");
    assert_eq!(output.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(
        stdout.contains("NOT FOUND documented quote x_text"),
        "{stdout}"
    );
    assert!(stdout.contains("FAIL restrictions"), "{stdout}");
    let _ = temp;
}

#[test]
fn submit_classifies_a_value_and_prints_the_row() {
    let (target, temp) = FakeTarget::new();
    let mut child = diffo()
        .args([
            "submit",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("the diffo binary runs");
    std::io::Write::write_all(
        &mut child.stdin.as_mut().expect("stdin"),
        br#"{"record": {"x": {"int": "3"}}}
"#,
    )
    .expect("the value is written");
    let output = child.wait_with_output().expect("the submit finishes");
    assert_eq!(output.status.code(), Some(0));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).expect("one JSON row");
    assert_eq!(row["id"], 1);
    assert_eq!(row["source"], "submitted");
    assert_eq!(row["batch"], serde_json::Value::Null);
    assert_eq!(row["cell"], "accepted_covered");
    assert_eq!(row["q_row"], "holds");
    assert_eq!(row["verdict"], "agree");
    assert_eq!(row["original"], serde_json::json!({"ok": {"int": "3"}}));
    let _ = temp;
}

#[test]
fn submit_omits_on_the_budget_gate_and_exit_one() {
    let (target, temp) = FakeTarget::new();
    let mut child = diffo()
        .args([
            "submit",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("the diffo binary runs");
    std::io::Write::write_all(
        &mut child.stdin.as_mut().expect("stdin"),
        br#"{"record": {"x": {"int": "10"}}}
"#,
    )
    .expect("the value is written");
    let output = child.wait_with_output().expect("the submit finishes");
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).expect("one JSON row");
    assert_eq!(row["omitted"], "x_budget");
    // The driver never saw the value.
    assert!(row.get("original").is_none());
    assert_eq!(
        row["value"],
        serde_json::json!({"record": {"x": {"int": "10"}}})
    );
    let _ = temp;
}

#[test]
fn submit_omits_when_the_driver_itself_names_a_budget() {
    let (target, temp) = FakeTarget::new();
    let run = |value: &str| {
        let mut child = diffo()
            .args([
                "submit",
                "--target",
                target.dir.to_str().expect("utf-8 target"),
                "--unit",
                "u",
            ])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .spawn()
            .expect("the diffo binary runs");
        std::io::Write::write_all(&mut child.stdin.as_mut().expect("stdin"), value.as_bytes())
            .expect("the value is written");
        child.wait_with_output().expect("the submit finishes")
    };
    let output = run(r#"{"record": {"x": {"int": "7"}}}
"#);
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).expect("one JSON row");
    assert_eq!(row["omitted"], "driver_budget");
    assert_eq!(row["original"], serde_json::json!({"rejected": "budget"}));
    // Unparsable stdin is the pilot's invalid_json row.
    let output = run("not json\n");
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).expect("one JSON row");
    assert_eq!(row["omitted"], "invalid_json");
    // A parsable line that is not a value is invalid_input.
    let output = run("[1, 2]\n");
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).expect("one JSON row");
    assert_eq!(row["omitted"], "invalid_input");
    let _ = temp;
}

#[test]
fn submit_reports_a_worker_incident_and_exit_one() {
    let (target, temp) = FakeTarget::new();
    // A value the fake driver cannot read: it crashes instead of answering.
    let mut child = diffo()
        .args([
            "submit",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("the diffo binary runs");
    std::io::Write::write_all(
        &mut child.stdin.as_mut().expect("stdin"),
        br#"{"record": {"y": {"int": "1"}}}
"#,
    )
    .expect("the value is written");
    let output = child.wait_with_output().expect("the submit finishes");
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).expect("one JSON row");
    assert!(row["incident"].is_object());
    let _ = temp;
}

#[test]
fn submit_refuses_empty_and_multi_line_stdin() {
    let (target, temp) = FakeTarget::new();
    let empty = diffo()
        .args([
            "submit",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
        ])
        .stdin(std::process::Stdio::null())
        .output()
        .expect("the diffo binary runs");
    assert_eq!(empty.status.code(), Some(2));
    let mut child = diffo()
        .args([
            "submit",
            "--target",
            target.dir.to_str().expect("utf-8 target"),
            "--unit",
            "u",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("the diffo binary runs");
    std::io::Write::write_all(
        &mut child.stdin.as_mut().expect("stdin"),
        br#"{"record": {"x": {"int": "3"}}}
{"record": {"x": {"int": "4"}}}
"#,
    )
    .expect("two values written");
    let output = child.wait_with_output().expect("the submit finishes");
    assert_eq!(output.status.code(), Some(2));
    let _ = temp;
}

fn stdin_command(target: &FakeTarget, args: &[&str], inputs: &[u8]) -> std::process::Output {
    use std::io::Write;
    use std::process::Stdio;

    let mut child = diffo()
        .args(args)
        .args(["--unit", "u", "--target"])
        .arg(&target.dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(inputs).unwrap();
    child.wait_with_output().unwrap()
}

fn submit_jsonl(target: &FakeTarget, inputs: &[u8]) -> std::process::Output {
    stdin_command(target, &["submit", "--jsonl"], inputs)
}

fn preflight(target: &FakeTarget, x: &str, expected: serde_json::Value) -> std::process::Output {
    let fixture = serde_json::json!({"value": {"record": {"x": {"int": x}}}, "expected": expected});
    stdin_command(
        target,
        &["preflight"],
        &serde_json::to_vec_pretty(&fixture).unwrap(),
    )
}

#[test]
fn preflight_accepts_exact_output_with_holds_or_unchecked_but_not_fails() {
    let (target, _temp) = FakeTarget::new();
    let lean = target.dir.join("bin/lean.py");
    let script = std::fs::read_to_string(&lean).unwrap();
    for (q, status) in [("holds", 0), ("unchecked", 0), ("fails", 1)] {
        std::fs::write(&lean, script.replace("\"holds\"", &format!("\"{q}\""))).unwrap();
        let output = preflight(&target, "3", serde_json::json!({"ok": {"int": "3"}}));
        assert_eq!(
            output.status.code(),
            Some(status),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(row["q_row"], q);
        assert_eq!(row["cell"], "accepted_covered");
    }
}

#[test]
fn preflight_rejects_matching_answers_with_the_wrong_shape_or_value() {
    let (target, _temp) = FakeTarget::new();
    for expected in [
        serde_json::json!({"ok": {"list": [{"int": "3"}]}}),
        serde_json::json!({"ok": {"int": "4"}}),
    ] {
        let output = preflight(&target, "3", expected);
        assert_eq!(output.status.code(), Some(1));
        let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(row["verdict"], "agree");
        assert_eq!(row["original"], row["lean"]);
        assert!(String::from_utf8_lossy(&output.stderr).contains("expected"));
    }
}

#[test]
fn preflight_rejects_a_budget_omission_and_two_worker_rejections() {
    let (target, _temp) = FakeTarget::new();
    let expected = serde_json::json!({"ok": {"int": "0"}});
    let output = preflight(&target, "10", expected.clone());
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["omitted"], "x_budget");

    std::fs::write(
        target.dir.join("bin/driver.py"),
        "import sys\nfor line in sys.stdin: print('{\"rejected\":\"setup\"}')\n",
    )
    .unwrap();
    let output = preflight(&target, "0", expected);
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["verdict"], "both_reject");
}

#[test]
fn preflight_fails_on_a_worker_incident() {
    let (target, _temp) = FakeTarget::new();
    std::fs::write(target.dir.join("bin/lean.py"), "raise SystemExit(1)").unwrap();
    let output = preflight(&target, "3", serde_json::json!({"ok": {"int": "3"}}));
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(row["incident"].is_object());
}

#[test]
fn preflight_fails_if_only_one_worker_returns_the_expected_answer() {
    let (target, _temp) = FakeTarget::new();
    let lean = target.dir.join("bin/lean.py");
    let script = std::fs::read_to_string(&lean).unwrap();
    std::fs::write(&lean, script.replace("str(x)", "str(x + 1)")).unwrap();
    let output = preflight(&target, "3", serde_json::json!({"ok": {"int": "3"}}));
    assert_eq!(output.status.code(), Some(1));
    let row: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(row["verdict"], "value_mismatch");
}

#[test]
fn preflight_requires_exactly_one_well_formed_known_good_fixture() {
    let (target, _temp) = FakeTarget::new();
    for input in [
        "",
        "{}",
        r#"{"value":{"int":"1"},"expected":{"error":"ValueError"}}"#,
        r#"{"value":{"int":"1"},"expected":{"ok":{"int":1}}}"#,
        r#"{"value":{"int":"1","int":"2"},"expected":{"ok":{"int":"3"}}}"#,
        r#"{"value":{"int":"1"},"expected":{"ok":{"int":"3"}},"extra":1}"#,
        r#"[{"int":"1"},{"ok":{"int":"3"}}]"#,
        r#"{"value":{"int":"1"},"expected":{"ok":{"int":"3"}}} {}"#,
    ] {
        let output = stdin_command(&target, &["preflight"], input.as_bytes());
        assert_eq!(output.status.code(), Some(2), "input: {input}");
        assert!(!output.stderr.is_empty());
    }
}

fn submitted_rows(output: &std::process::Output) -> Vec<serde_json::Value> {
    std::str::from_utf8(&output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn submit_jsonl_reuses_all_three_worker_processes() {
    let (target, _temp) = FakeTarget::new();
    let scripts = ["gen", "driver", "lean"].map(|name| target.dir.join(format!("bin/{name}.py")));
    for path in &scripts {
        let script = std::fs::read_to_string(path).unwrap();
        std::fs::write(
            path,
            format!("with open(__file__ + '.starts', 'a') as f: print('start', file=f)\n{script}"),
        )
        .unwrap();
    }
    let output = submit_jsonl(
        &target,
        br#"{"record":{"x":{"int":"3"}}}
{"record":{"x":{"int":"4"}}}"#,
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let rows = submitted_rows(&output);
    assert_eq!(rows.len(), 2);
    for (row, x) in rows.iter().zip(["3", "4"]) {
        assert_eq!(row["id"], 1);
        assert_eq!(row["original"], serde_json::json!({"ok": {"int": x}}));
        assert_eq!(row["verdict"], "agree");
    }
    for path in scripts {
        assert_eq!(
            std::fs::read_to_string(path.with_extension("py.starts")).unwrap(),
            "start\n",
            "{} did not start exactly once",
            path.display()
        );
    }
}

#[test]
fn submit_jsonl_preserves_omissions_and_incidents_before_a_classified_row() {
    let (target, _temp) = FakeTarget::new();
    let output = submit_jsonl(
        &target,
        br#"{"record":{"x":{"int":"10"}}}
not json
{"unknown":"1"}
{"record":{"y":{"int":"1"}}}
{"record":{"x":{"int":"3"}}}
"#,
    );
    assert_eq!(output.status.code(), Some(1));
    let rows = submitted_rows(&output);
    assert_eq!(rows.len(), 5);
    assert_eq!(rows[0]["omitted"], "x_budget");
    assert!(rows[0].get("original").is_none());
    assert_eq!(rows[1]["omitted"], "invalid_json");
    assert_eq!(rows[2]["omitted"], "invalid_input");
    assert_eq!(rows[3]["incident"]["role"], "driver");
    assert_eq!(rows[4]["verdict"], "agree");
}

#[test]
fn submit_jsonl_keeps_emitted_rows_on_a_stdin_error() {
    let (target, _temp) = FakeTarget::new();
    let output = submit_jsonl(&target, b"!\n\xff\n");
    assert_eq!(output.status.code(), Some(2));
    let rows = submitted_rows(&output);
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["omitted"], "invalid_json");
    assert!(String::from_utf8_lossy(&output.stderr).contains("could not read stdin"));
}

#[test]
fn a_slow_start_is_not_charged_to_the_input_that_waits_for_it() {
    let (target, dir) = FakeTarget::new();
    // Both sides take longer to come up than one input may take in total.
    for name in ["driver.py", "lean.py"] {
        let path = target.dir.join("bin").join(name);
        let script = std::fs::read_to_string(&path).unwrap();
        std::fs::write(&path, format!("import time\ntime.sleep(1.5)\n{script}")).unwrap();
    }
    let out = dir.path().join("slow-start");
    let result = diffo()
        .args(["run", "--unit", "u", "--count", "2", "--timeout", "1"])
        .arg("--target")
        .arg(&target.dir)
        .arg("--output")
        .arg(&out)
        .output()
        .unwrap();
    let summary: serde_json::Value = serde_json::from_slice(
        &std::fs::read(out.join("primary/u.summary.json")).expect("a summary"),
    )
    .unwrap();
    assert_eq!(summary["incidents"], serde_json::json!({}), "{result:?}");
    assert_eq!(summary["classified"], 4);
}

#[test]
fn an_unrepresentable_timeout_is_a_configuration_error() {
    let (target, dir) = FakeTarget::new();
    for timeout in ["1e20", "inf", "nan", "0"] {
        let result = diffo()
            .args(["run", "--unit", "u", "--count", "1", "--timeout", timeout])
            .arg("--target")
            .arg(&target.dir)
            .arg("--output")
            .arg(dir.path().join("huge-timeout"))
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(2), "{timeout}: {result:?}");
    }
}
