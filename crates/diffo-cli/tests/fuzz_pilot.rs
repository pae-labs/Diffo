//! `diffo run --mode fuzz` against the real pinned builds of target A,
//! ignored by default like `run_pilot.rs`.
//!
//! The fuzz run starts from the generator's `seeds`, so the pilot's
//! zero-step-slice finding class — the `x`-and-friends `ValueError` the
//! driver raises at the all-zero slice, which the Lean side refuses at its
//! precondition — is found through the seeds themselves, and the mutated
//! executions must honor the budget exactly: the same `--count` as a
//! random run, the same `inputs` in the summary.
//!
//! The campaign runs against a private shadow target in the test's own
//! temp directory, the way `run_pilot.rs` builds one: `diffo.toml` and
//! `compare.toml` are copied (with the generators pointed straight at the
//! workspace python), the heavyweight `vendor/`, `gen/`, `driver/` and
//! `lean/` directories are symlinked from the real target, and the shadow
//! owns its own empty `findings/` directory.
//!
//! Needs the pinned CPython and Lean adapters under `targets/pyform-range/`
//! and the workspace python (`.venv`) for the generator. The Linux coverage
//! test fails on any missing prerequisite, including the coverage adapter;
//! the older campaign test skips when the ordinary pins are absent.
//!
//! ```sh
//! cargo test -p diffo-cli --test fuzz_pilot -- --ignored --nocapture
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

const UNIT: &str = "slice";
const GENERATOR: &str = "primary";
/// Mutated executions beyond the seeds: the same number the random
/// comparison run gets, so the two `inputs` counts must agree.
const COUNT: &str = "500";
const SEED: &str = "1729";
/// The recorded class of `targets/pyform-range/findings/zero-slice-step`.
const FINDING_CLASS: &str = "spec_excludes_input|error:ValueError|rejected:precondition|excluded";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn real_target() -> PathBuf {
    repository().join("targets/pyform-range")
}

/// Everything the shadow target needs, or a skip reason.
fn pins() -> Result<(PathBuf, PathBuf), String> {
    let real = real_target();
    for needed in [
        "vendor/cpython/python",
        "lean/.lake/build/bin/diffo-adapter",
    ] {
        if !real.join(needed).is_file() {
            return Err(format!("missing {needed} under {}", real.display()));
        }
    }
    // The shadow's generators call the workspace python directly: the same
    // interpreter `uv run` would use, without `uv`'s project discovery,
    // which needs the workspace as an ancestor.
    let workspace_python = repository().join(".venv/bin/python");
    if !workspace_python.is_file() {
        return Err(format!(
            "missing the workspace python at {} (run `uv sync --frozen`)",
            workspace_python.display()
        ));
    }
    Ok((real, workspace_python))
}

/// The shadow target: the manifest and policy copied, the heavyweight
/// directories symlinked, the generators on the workspace python.
fn shadow_target(real: &Path, workspace_python: &Path, prefix: &str) -> (TempDir, PathBuf) {
    let temp = TempDir::with_prefix(prefix).expect("a temp dir");
    let shadow = temp.path().join("target-pilot");
    std::fs::create_dir_all(shadow.join("findings")).expect("the shadow's findings dir");
    for linked in ["vendor", "gen", "driver", "lean"] {
        std::os::unix::fs::symlink(real.join(linked), shadow.join(linked))
            .unwrap_or_else(|error| panic!("symlinking {linked}: {error}"));
    }
    std::fs::copy(real.join("compare.toml"), shadow.join("compare.toml"))
        .expect("the policy copies");
    let manifest = std::fs::read_to_string(real.join("diffo.toml")).expect("the manifest reads");
    let patched = manifest.replace(
        "\"uv\", \"run\", \"--frozen\", \"--no-sync\", \"python\", ",
        &format!("\"{}\", ", workspace_python.display()),
    );
    assert_ne!(
        patched, manifest,
        "the generator commands were rewritten for the shadow"
    );
    std::fs::write(shadow.join("diffo.toml"), patched).expect("the shadow manifest writes");
    (temp, shadow)
}

fn diffo_run(
    mode: &str,
    shadow: &Path,
    output: &Path,
    count: &str,
    extra: &[&str],
) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_diffo"))
        .args([
            "run",
            "--target",
            shadow.to_str().expect("utf-8 shadow"),
            "--unit",
            UNIT,
            "--generator",
            GENERATOR,
            "--mode",
            mode,
            "--count",
            count,
            "--seed",
            SEED,
            "--output",
            output.to_str().expect("utf-8 output"),
        ])
        .args(extra)
        .output()
        .expect("the diffo binary runs")
}

fn summary_of(output: &Path) -> Value {
    serde_json::from_str(
        &std::fs::read_to_string(output.join(GENERATOR).join(format!("{UNIT}.summary.json")))
            .expect("the summary"),
    )
    .expect("a summary")
}

#[test]
#[ignore = "needs the pinned builds and the workspace python"]
fn fuzzing_finds_the_zero_slice_step_class_and_honors_the_budget() {
    let (real, workspace_python) = match pins() {
        Ok(pins) => pins,
        Err(reason) => {
            eprintln!("skipping: {reason}");
            return;
        }
    };
    let (temp, shadow) = shadow_target(&real, &workspace_python, "diffo-fuzz-pilot-");

    // The fuzz run: exit clean, the pilot's schema, the finding class.
    let out_fuzz = temp.path().join("out-fuzz");
    let output = diffo_run("fuzz", &shadow, &out_fuzz, COUNT, &[]);
    assert!(
        output.status.success(),
        "the fuzz run exits clean: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let summary = summary_of(&out_fuzz);
    assert_eq!(summary["mode"], "fuzz", "the summary names its mode");
    assert_eq!(
        summary["incidents"],
        serde_json::json!({}),
        "no process incidents"
    );
    assert_eq!(
        summary["generator_incidents"],
        serde_json::json!([]),
        "no generator incidents"
    );
    // The seeds carry the zero-step-slice value, so the class is among the
    // findings without any mutation luck.
    let findings = summary["findings"].as_object().expect("a findings table");
    assert!(
        findings.contains_key(FINDING_CLASS),
        "the zero-slice-step class is found: {findings:?}"
    );

    // The budget: inputs are the seeds' rows plus exactly `count` fuzz
    // rows, and the fuzz cohort says so.
    let inputs = summary["inputs"].as_u64().expect("inputs");
    let seed_inputs = summary["by_source"]["seed"]["inputs"]
        .as_u64()
        .expect("seed inputs");
    let fuzz_inputs = summary["by_source"]["fuzz"]["inputs"]
        .as_u64()
        .expect("fuzz inputs");
    let count = COUNT.parse::<u64>().expect("the count");
    assert_eq!(fuzz_inputs, count, "the fuzz cohort spent its budget");
    assert_eq!(inputs, seed_inputs + count, "inputs are seeds plus count");

    // The random comparison, same count: the equal-budget rule.
    let out_random = temp.path().join("out-random");
    let output = diffo_run("random", &shadow, &out_random, COUNT, &[]);
    assert!(
        output.status.success(),
        "the random run exits clean: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let random_summary = summary_of(&out_random);
    assert_eq!(
        random_summary["inputs"], summary["inputs"],
        "the same --count reaches the same inputs in both modes"
    );
    // And the random campaign finds the class too, as the pilot did.
    assert!(
        random_summary["findings"]
            .as_object()
            .expect("a findings table")
            .contains_key(FINDING_CLASS),
        "the random campaign finds the zero-slice-step class"
    );
}

#[cfg(target_os = "linux")]
fn fixed_slice_rows(output: &Path) -> Vec<Value> {
    use std::io::{BufRead, BufReader};

    let path = output.join(GENERATOR).join(format!("{UNIT}.jsonl.gz"));
    let file =
        std::fs::File::open(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    BufReader::new(flate2::read::GzDecoder::new(file))
        .lines()
        .map(|line| {
            let mut row: Value =
                serde_json::from_str(&line.expect("a UTF-8 row")).expect("a JSON row");
            row.as_object_mut().expect("a row object").remove("timing_ns");
            row
        })
        .collect()
}

#[cfg(target_os = "linux")]
#[test]
#[ignore = "requires the pinned CPython, both Lean adapters, and workspace Python"]
fn lean_coverage_selects_the_negative_slice_without_changing_semantics() {
    let (real, workspace_python) = pins().unwrap_or_else(|reason| panic!("{reason}"));
    let covered = real.join("lean/.lake/build/bin/diffo-adapter-coverage");
    assert!(
        covered.is_file(),
        "missing {} (run python3 targets/pyform-range/lean/build-coverage.py)",
        covered.display()
    );

    let (temp, shadow) = shadow_target(&real, &workspace_python, "diffo-coverage-pilot-");
    // Only the input source is scripted. The real workers and comparison policy
    // run unchanged, regardless of which corpus entry LibAFL chooses to mutate.
    // The zero-step seed is the recorded witness of
    // `targets/pyform-range/findings/zero-slice-step/finding.json`: a valid
    // `range`, whose zero slice step the driver reports as `ValueError`.
    std::fs::write(
        shadow.join("fixed_slices.py"),
        r#"import json
import sys

def sample(fields):
    return {"record": {
        key: {"none": None} if value is None else {"int": str(value)}
        for key, value in fields.items()
    }}

POSITIVE = {"a": 0, "b": 8, "s": 1, "u": None, "v": None, "t": 2}
NEGATIVE = {"a": 0, "b": 8, "s": 1, "u": None, "v": None, "t": -2}
WITNESS = {"a": 0, "b": 0, "s": None, "u": None, "v": None, "t": 0}

mutations = iter((POSITIVE, NEGATIVE, NEGATIVE))
for line in sys.stdin:
    op = json.loads(line)["op"]
    if op == "describe":
        reply = {"restrictions": []}
    elif op == "seeds":
        reply = {"samples": [sample(POSITIVE), sample(WITNESS)]}
    elif op == "fuzz":
        reply = {"sample": sample(next(mutations))}
    else:
        raise AssertionError(op)
    print(json.dumps(reply), flush=True)
"#,
    )
    .expect("write the fixed input generator");
    let manifest_path = shadow.join("diffo.toml");
    let manifest = std::fs::read_to_string(&manifest_path).expect("read the shadow manifest");
    let fixed_manifest = manifest.replace("\"gen/range_args.py\"", "\"fixed_slices.py\"");
    assert_ne!(fixed_manifest, manifest, "switch the primary generator");
    std::fs::write(&manifest_path, fixed_manifest).expect("write the fixed generator command");

    let run = |dir: &str, count: &str, extra: &[&str]| {
        let path = temp.path().join(dir);
        let output = diffo_run("fuzz", &shadow, &path, count, extra);
        let stderr = String::from_utf8(output.stderr).expect("UTF-8 diagnostics");
        assert!(
            output.status.success(),
            "{dir} exited with {}:\n{stderr}",
            output.status
        );
        (path, stderr)
    };

    let (plain, plain_stderr) = run("plain", "3", &[]);
    assert!(!plain_stderr.contains("seed_edges="), "{plain_stderr}");
    let plain_rows = fixed_slice_rows(&plain);
    assert_eq!(plain_rows.len(), 5);
    // The exact semantic replies of the two nonzero slices, as the probe's
    // fixture records them (`check-coverage.py`'s positive and negative).
    let positive_reply = serde_json::json!({"ok": {"tuple": [
        {"tuple": [{"int": "0"}, {"int": "8"}, {"int": "2"}]},
        {"tuple": [{"int": "0"}, {"int": "8"}, {"int": "2"}, {"int": "4"}]},
    ]}});
    let negative_reply = serde_json::json!({"ok": {"tuple": [
        {"tuple": [{"int": "7"}, {"int": "-1"}, {"int": "-2"}]},
        {"tuple": [{"int": "7"}, {"int": "-1"}, {"int": "-2"}, {"int": "4"}]},
    ]}});
    for (row, step) in plain_rows.iter().zip(["2", "0", "2", "-2", "-2"]) {
        assert_eq!(row["value"]["record"]["t"]["int"], step, "{row}");
        if step == "0" {
            // The witness: the driver reports the documented zero-step
            // `ValueError`, the Lean adapter refuses the precondition, so
            // the row carries the pilot's finding class unchanged.
            assert_eq!(row["verdict"], "spec_excludes_input", "{row}");
            assert_eq!(row["cell"], "accepted_excluded", "{row}");
            assert_eq!(row["original_kind"], "error:ValueError", "{row}");
            assert_eq!(row["lean_kind"], "rejected:precondition", "{row}");
            assert_eq!(
                row["original"],
                serde_json::json!({"error": "ValueError: slice step cannot be zero"}),
                "{row}"
            );
            assert_eq!(row["finding_class"], FINDING_CLASS, "{row}");
        } else {
            assert_eq!(row["verdict"], "agree", "{row}");
            assert_eq!(row["original_kind"], "ok", "{row}");
            assert_eq!(row["lean_kind"], "ok", "{row}");
            let expected = if step == "2" { &positive_reply } else { &negative_reply };
            assert_eq!(row["original"], *expected, "{row}");
            assert_eq!(row["lean"], *expected, "{row}");
        }
    }
    let mut plain_summary = summary_of(&plain);
    assert_eq!(plain_summary["findings"][FINDING_CLASS]["count"], 1);

    // Each fresh campaign runs a prefix, isolating which mutation was admitted.
    // Guard numbering and exact edge counts may change with the compiler.
    let mut baseline = None;
    let mut novel_edges = 0;
    for (count, expected_admissions) in [(1, 0), (2, 1), (3, 1)] {
        let (path, stderr) = run(
            &format!("covered-{count}"),
            &count.to_string(),
            &["--lean-coverage"],
        );
        assert_eq!(fixed_slice_rows(&path), plain_rows[..2 + count], "{stderr}");
        let progress = stderr
            .lines()
            .rfind(|line| line.contains("seed_edges="))
            .unwrap_or_else(|| panic!("no coverage counters:\n{stderr}"));
        let counter = |key: &str| -> usize {
            progress
                .split_whitespace()
                .find_map(|field| field.strip_prefix(key))
                .and_then(|value| value.parse().ok())
                .unwrap_or_else(|| panic!("missing or invalid {key}:\n{stderr}"))
        };
        let seed_edges = counter("seed_edges=");
        assert!(seed_edges > 0, "{stderr}");
        assert_eq!(seed_edges, *baseline.get_or_insert(seed_edges), "{stderr}");
        let mutation_edges = counter("mutation_edges=");
        match count {
            1 => assert_eq!(mutation_edges, 0, "{stderr}"),
            2 => {
                assert!(mutation_edges > 0, "{stderr}");
                novel_edges = mutation_edges;
            }
            _ => assert_eq!(mutation_edges, novel_edges, "{stderr}"),
        }
        assert_eq!(counter("coverage_only="), expected_admissions, "{stderr}");
        eprintln!("fixed slices, budget {count}: {progress}");

        if count == 3 {
            let mut covered_summary = summary_of(&path);
            for summary in [&mut plain_summary, &mut covered_summary] {
                let object = summary.as_object_mut().unwrap();
                // Timing is the only field the coverage binary is allowed to
                // move; outcome kinds, verdicts, q rows and cells must match.
                for key in ["timing_ns", "elapsed_ns"] {
                    object.remove(key);
                }
                for batch in summary["batches"].as_array_mut().unwrap() {
                    batch.as_object_mut().unwrap().remove("generator_ns");
                }
            }
            assert_eq!(covered_summary, plain_summary, "{stderr}");
        }
    }
}
