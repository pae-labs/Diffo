//! `diffo check-adapter`, `diffo check-restrictions`, and `diffo submit`
//! against the real pinned builds of target A, ignored by default.
//!
//! The campaign's shadow-target pattern, with one difference: check 4
//! temporarily rewrites the adapter's Lean source and rebuilds it, so the
//! shadow owns a real copy of the target's `lean/` directory — sources and
//! build artifacts — instead of symlinking it. The checked-out target is
//! never touched; the copy costs one build directory's disk.
//!
//! Needs the pinned CPython and Lean adapter under `targets/pyform-range/`,
//! the workspace python (`.venv`) for the generator, and `lake` on PATH —
//! elan's bin directory is added when it exists.
//!
//! ```sh
//! cargo test -p diffo-cli --test checks_pilot -- --ignored
//! ```

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;
use tempfile::TempDir;

/// The pilot's own confirmation record for the same target.
const RESTRICTIONS_EVIDENCE: &str = "crates/diffo-cli/tests/fixtures/restrictions.json";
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
fn pins() -> Result<PathBuf, String> {
    let real = real_target();
    for needed in [
        "vendor/cpython/python",
        "lean/.lake/build/bin/diffo-adapter",
        "adapter-fixtures.json",
    ] {
        if !real.join(needed).is_file() {
            return Err(format!("missing {needed} under {}", real.display()));
        }
    }
    let workspace_python = repository().join(".venv/bin/python");
    if !workspace_python.is_file() {
        return Err(format!(
            "missing the workspace python at {} (run `uv sync --frozen`)",
            workspace_python.display()
        ));
    }
    Ok(real)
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

/// A shadow target with its own copy of everything the checks touch: the
/// manifest (generators on the workspace python), the policy, the fixture
/// file, and the whole lean directory — check 4 rewrites and rebuilds it.
fn shadow_target(temp: &TempDir) -> PathBuf {
    let real = real_target();
    let shadow = temp.path().join("target-pilot");
    std::fs::create_dir_all(shadow.join("findings")).expect("the shadow's findings dir");
    for linked in ["vendor", "gen", "driver"] {
        std::os::unix::fs::symlink(real.join(linked), shadow.join(linked))
            .unwrap_or_else(|error| panic!("symlinking {linked}: {error}"));
    }
    copy_dir(&real.join("lean"), &shadow.join("lean")).expect("the lean copy");
    std::fs::copy(real.join("compare.toml"), shadow.join("compare.toml"))
        .expect("the policy copies");
    std::fs::copy(
        real.join("adapter-fixtures.json"),
        shadow.join("adapter-fixtures.json"),
    )
    .expect("the fixture file copies");
    let manifest = std::fs::read_to_string(real.join("diffo.toml")).expect("the manifest reads");
    let workspace_python = repository().join(".venv/bin/python");
    let patched = manifest.replace(
        "\"uv\", \"run\", \"--frozen\", \"--no-sync\", \"python\", ",
        &format!("\"{}\", ", workspace_python.display()),
    );
    assert_ne!(
        patched, manifest,
        "the generator commands were rewritten for the shadow"
    );
    std::fs::write(shadow.join("diffo.toml"), patched).expect("the shadow manifest writes");
    shadow
}

fn diffo() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_diffo"));
    command.env("PATH", path_with_elan());
    command
}

fn adapter_source(shadow: &Path) -> PathBuf {
    shadow.join("lean/DiffoAdapter.lean")
}

#[test]
#[ignore = "needs the pinned builds, the workspace python and lake"]
fn the_four_adapter_checks_pass_and_the_mutants_are_detected() {
    let real = match pins() {
        Ok(real) => real,
        Err(reason) => {
            eprintln!("skipping: {reason}");
            return;
        }
    };
    let temp = TempDir::with_prefix("diffo-checks-pilot-").expect("a temp dir");
    let shadow = shadow_target(&temp);
    let before = std::fs::read_to_string(adapter_source(&shadow)).expect("the adapter source");

    let output = diffo()
        .args([
            "check-adapter",
            "--target",
            shadow.to_str().expect("utf-8 shadow"),
        ])
        .output()
        .expect("the diffo binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(0),
        "the four checks pass: {stdout} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    // The pilot's own counts: 25 round trips per adapter, 15 observations
    // in three passes, 15 upstream examples per adapter.
    assert!(
        stdout.contains("PASS 1 codec — 25 round trips per adapter"),
        "{stdout}"
    );
    assert!(
        stdout.contains("PASS 2 determinism — 15 observations per pass, 3 passes per adapter"),
        "{stdout}"
    );
    assert!(
        stdout.contains("PASS 3 upstream examples — 15 fixtures per adapter; citations verified"),
        "{stdout}"
    );
    assert!(stdout.contains("PASS 4 mutants"), "{stdout}");
    assert!(stdout.contains("3 detected"), "{stdout}");
    // The tree is back to the original text, and the restored adapter is
    // the one that is built.
    let after = std::fs::read_to_string(adapter_source(&shadow)).expect("the adapter source");
    assert_eq!(after, before, "the mutated source was restored");
    let rebuild = Command::new("lake")
        .args(["build", "diffo-adapter"])
        .current_dir(shadow.join("lean"))
        .env("PATH", path_with_elan())
        .output()
        .expect("lake runs");
    assert!(
        rebuild.status.success(),
        "the restored adapter rebuilds: {}",
        String::from_utf8_lossy(&rebuild.stderr)
    );
    let _ = real;
}

#[test]
#[ignore = "needs the pinned builds and the workspace python"]
fn check_restrictions_confirms_the_six_pilot_restrictions() {
    let real = match pins() {
        Ok(real) => real,
        Err(reason) => {
            eprintln!("skipping: {reason}");
            return;
        }
    };
    let temp = TempDir::with_prefix("diffo-checks-restrictions-").expect("a temp dir");
    let shadow = shadow_target(&temp);
    let output = diffo()
        .args([
            "check-restrictions",
            "--target",
            shadow.to_str().expect("utf-8 shadow"),
            "--generator",
            "primary",
        ])
        .output()
        .expect("the diffo binary runs");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        output.status.code(),
        Some(0),
        "every restriction confirms: {stdout} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let report: Value = serde_json::from_str(stdout.lines().last().expect("the report line"))
        .expect("the report is JSON");
    assert_eq!(report["confirmed"], true);
    assert_eq!(
        report["documented"],
        serde_json::json!([]),
        "target A documents nothing"
    );
    // Each of the pilot's checks — every (unit, restriction) pair it
    // confirmed — is confirmed here too, on the same witness shape.
    let evidence: Value = serde_json::from_str(
        &std::fs::read_to_string(repository().join(RESTRICTIONS_EVIDENCE))
            .expect("the pilot's evidence"),
    )
    .expect("the evidence is JSON");
    let confirmed = |unit: &str, restriction: &str| {
        report["checks"]
            .as_array()
            .expect("checks")
            .iter()
            .any(|check| {
                check["unit"] == unit
                    && check["restriction"] == restriction
                    && check["confirmed"] == true
            })
    };
    for pilot in evidence["checks"].as_array().expect("the pilot's checks") {
        let unit = pilot["unit"].as_str().expect("a unit");
        let restriction = pilot["restriction"].as_str().expect("a restriction");
        assert!(
            confirmed(unit, restriction),
            "the pilot confirmed {unit}/{restriction}; this run did not: {stdout}"
        );
    }
    let unique: std::collections::BTreeSet<_> = evidence["checks"]
        .as_array()
        .expect("the pilot's checks")
        .iter()
        .map(|check| {
            format!(
                "{}/{}",
                check["unit"].as_str().unwrap_or("?"),
                check["restriction"].as_str().unwrap_or("?")
            )
        })
        .collect();
    assert_eq!(
        unique.len(),
        7,
        "the pilot's evidence covers seven checked (unit, restriction) pairs"
    );
    let _ = real;
}

#[test]
#[ignore = "needs the pinned builds and the workspace python"]
fn submit_classifies_the_recorded_zero_slice_step_witness() {
    let real = match pins() {
        Ok(real) => real,
        Err(reason) => {
            eprintln!("skipping: {reason}");
            return;
        }
    };
    let temp = TempDir::with_prefix("diffo-checks-submit-").expect("a temp dir");
    let shadow = shadow_target(&temp);
    // The recorded finding's input value, replayed through `diffo submit`.
    let finding: Value = serde_json::from_str(
        &std::fs::read_to_string(real.join("findings/zero-slice-step/finding.json"))
            .expect("the recorded finding"),
    )
    .expect("the finding is JSON");
    let witness = finding["input"].to_string();

    use std::io::Write as _;
    let mut child = diffo()
        .args([
            "submit",
            "--target",
            shadow.to_str().expect("utf-8 shadow"),
            "--unit",
            "slice",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("the diffo binary runs");
    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(format!("{witness}\n").as_bytes())
        .expect("the witness is written");
    let output = child.wait_with_output().expect("the submit finishes");
    assert_eq!(output.status.code(), Some(0), "the value classified");
    let row: Value = serde_json::from_slice(&output.stdout).expect("one JSON row");
    assert_eq!(row["id"], 1);
    assert_eq!(row["source"], "submitted");
    assert_eq!(row["batch"], Value::Null);
    assert_eq!(row["finding_class"], FINDING_CLASS);
    assert_eq!(row["cell"], "accepted_excluded");
    assert_eq!(row["original"], finding["original"]);
    assert_eq!(row["lean"], finding["lean"]);
}
