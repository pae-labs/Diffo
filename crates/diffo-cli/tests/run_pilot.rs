//! `diffo run --mode random` against the real pinned builds of target A,
//! and `diffo replay` of the recorded finding, ignored by default.
//!
//! The campaign runs against a private shadow target in the test's own temp
//! directory: `diffo.toml` and `compare.toml` are copied (with the
//! generators pointed straight at the workspace python, since `uv` cannot
//! find the workspace from a temp dir), the heavyweight `vendor/`, `gen/`,
//! `driver/` and `lean/` directories are symlinked from the real target,
//! and the shadow owns its own empty `findings/` directory. The
//! tool-written finding document and its removal therefore belong to this
//! test unconditionally, and the checked-out target stays untouched.
//!
//! Needs the pinned CPython and Lean adapter under `targets/pyform-range/`
//! and the workspace python (`.venv`) for the generator; for the replay,
//! `lake` on PATH — elan's bin directory is added when it exists.
//!
//! ```sh
//! cargo test -p diffo-cli --test run_pilot -- --ignored
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

const UNIT: &str = "slice";
const GENERATOR: &str = "primary";
const COUNT: &str = "20000";
const SEED: &str = "1729";
/// The recorded class of `targets/pyform-range/findings/zero-slice-step`.
const FINDING_CLASS: &str = "spec_excludes_input|error:ValueError|rejected:precondition|excluded";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn real_target() -> PathBuf {
    repository().join("targets/pyform-range")
}

/// The PATH with elan's shims, when they are installed but not on PATH.
fn path_with_elan() -> std::ffi::OsString {
    let mut path = std::env::var_os("PATH").unwrap_or_default();
    if let Some(elan_bin) = std::env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| home.join(".elan/bin"))
        .filter(|bin| bin.is_dir())
    {
        path =
            std::ffi::OsString::from(format!("{}:{}", elan_bin.display(), path.to_string_lossy()));
    }
    path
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

/// Copies a directory tree, files only at the leaves.
fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &dst.join(entry.file_name()))?;
        } else {
            std::fs::copy(entry.path(), dst.join(entry.file_name()))?;
        }
    }
    Ok(())
}

#[test]
#[ignore = "needs the pinned builds and the workspace python"]
fn the_slice_campaign_matches_the_recorded_receipt_and_the_finding_replays() {
    let (real, workspace_python) = match pins() {
        Ok(pins) => pins,
        Err(reason) => {
            eprintln!("skipping: {reason}");
            return;
        }
    };
    let temp = TempDir::with_prefix("diffo-run-pilot-").expect("a temp dir");
    let shadow = temp.path().join("target-pilot");
    std::fs::create_dir_all(shadow.join("findings")).expect("the shadow's findings dir");
    // The heavyweight material is symlinked; the workers and lake resolve
    // their paths through the shadow.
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

    let status = Command::new(env!("CARGO_BIN_EXE_diffo"))
        .args([
            "run",
            "--target",
            shadow.to_str().expect("utf-8"),
            "--unit",
            UNIT,
            "--generator",
            GENERATOR,
            "--mode",
            "random",
            "--count",
            COUNT,
            "--seed",
            SEED,
            "--output",
            temp.path().join("out").to_str().expect("utf-8"),
        ])
        .status()
        .expect("the diffo binary runs");
    assert!(status.success(), "the campaign exits clean");

    let summary: Value = serde_json::from_str(
        &std::fs::read_to_string(
            temp.path()
                .join("out")
                .join(GENERATOR)
                .join(format!("{UNIT}.summary.json")),
        )
        .expect("the summary"),
    )
    .expect("a summary");

    // Zero incidents, nothing omitted.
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
    assert_eq!(summary["omitted"], serde_json::json!({}));

    // The cells sum to the classified count, and everything was classified.
    let cell_sum: u64 = summary["cells"]
        .as_object()
        .expect("cells")
        .values()
        .map(|v| v.as_u64().expect("a count"))
        .sum();
    assert_eq!(cell_sum, summary["classified"]);
    assert_eq!(summary["classified"], summary["inputs"]);

    // Cell proportions stay near the recorded receipt for slice/primary.
    // All four expected shares come from the receipt itself
    // (`crates/diffo-cli/tests/fixtures/campaigns.json`); the tolerance covers the
    // run's own randomness — the per-batch seeds are SplitMix64, not the
    // pilot's Mersenne Twister (a documented deviation), so counts are
    // comparable up to randomness, never identical.
    let receipts: Vec<Value> = serde_json::from_str(
        &std::fs::read_to_string(repository().join("crates/diffo-cli/tests/fixtures/campaigns.json"))
            .expect("the recorded receipts"),
    )
    .expect("the receipts parse");
    let receipt = receipts
        .iter()
        .find(|r| r["generator"] == GENERATOR && r["unit"] == UNIT)
        .expect("the slice/primary receipt");
    let receipt_inputs = receipt["inputs"].as_u64().expect("receipt inputs");
    let inputs = summary["inputs"].as_u64().expect("inputs");
    const TOLERANCE: f64 = 0.04;
    for cell in [
        "accepted_covered",
        "accepted_excluded",
        "rejected_covered",
        "rejected_excluded",
    ] {
        let expected = receipt["cells"][cell].as_u64().expect("a recorded count") as f64
            / receipt_inputs as f64;
        let actual = summary["cells"][cell].as_u64().expect("a count") as f64 / inputs as f64;
        assert!(
            (actual - expected).abs() < TOLERANCE,
            "{cell} share {actual:.4} is not near the recorded {expected:.4}"
        );
    }

    // The zero-slice-step finding class appears, and its reduction reaches
    // the recorded witness byte shape. Parsing into serde_json's maps sorts
    // every object, so string equality compares the same key sets.
    let finding = &summary["findings"][FINDING_CLASS];
    assert!(
        finding.is_object(),
        "the zero-slice-step class appears: {:?}",
        summary["findings"]
    );
    assert!(finding["count"].as_u64().expect("a count") > 0);
    let reduction = &finding["reduction"];
    assert_eq!(reduction["status"], "reduced");
    let recorded: Value = serde_json::from_str(
        &std::fs::read_to_string(real.join("findings/zero-slice-step/finding.json"))
            .expect("the recorded finding"),
    )
    .expect("a finding");
    assert_eq!(
        serde_json::to_string(&reduction["witness"]["value"]).expect("serializes"),
        serde_json::to_string(&recorded["input"]).expect("serializes"),
        "the reduction reaches the recorded witness"
    );

    // The run writes its own finding document into the shadow's findings/,
    // which this test created empty: the document and its removal belong to
    // the test unconditionally, and the TempDir cleans everything up.
    let tool_finding_dir = shadow.join("findings/0001-slice-spec_excludes_input");
    let document: Value = serde_json::from_str(
        &std::fs::read_to_string(tool_finding_dir.join("finding.json")).unwrap_or_else(|error| {
            panic!(
                "the run wrote its finding document: {error} ({})",
                tool_finding_dir.display()
            )
        }),
    )
    .expect("the finding document parses");
    assert_eq!(document["theorem"], recorded["theorem"]);
    assert_eq!(document["kind"], "spec_excludes_input");
    assert_eq!(document["input"], recorded["input"]);
    assert_eq!(
        document["restriction_state"],
        serde_json::json!({
            "integer_bits": true,
            "range_step_nonzero": true,
            "slice_step_nonzero": false,
        })
    );
    assert_eq!(
        document["active_budget"],
        serde_json::json!({"integer_bits": null})
    );
    assert_eq!(document.get("reason"), None, "reason is hand-finished");

    // The recorded finding replays: its directory is copied into the
    // shadow's findings/, so the replay resolves the shadow target by
    // walking up, with the pinned lean toolchain through elan.
    copy_dir(
        &real.join("findings/zero-slice-step"),
        &shadow.join("findings/zero-slice-step"),
    )
    .expect("the recorded finding copies into the shadow");
    let replay = Command::new(env!("CARGO_BIN_EXE_diffo"))
        .arg("replay")
        .arg(shadow.join("findings/zero-slice-step"))
        .env("PATH", path_with_elan())
        .output()
        .expect("the diffo binary runs");
    let replay_out = String::from_utf8_lossy(&replay.stdout);
    assert!(
        replay.status.success(),
        "the recorded finding replays: {replay_out}{}",
        String::from_utf8_lossy(&replay.stderr)
    );
    assert!(replay_out.contains("PASS repro.py"));
    assert!(replay_out.contains("PASS Repro.lean"));
    assert!(replay_out.contains("PASS Finding.lean"));
}
