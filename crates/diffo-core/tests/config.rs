//! `diffo.toml` and `compare.toml`, read from the pilot's hand-written target.

use std::path::{Path, PathBuf};

use diffo_core::config::{Manifest, Policy, Rule, Target};

fn pilot_target() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../targets/pyform-range")
}

const COMMIT: &str = "6eaf6979bc96a9041346dcc8f6c982a5669c6ba0";

/// A small valid manifest. Each test below breaks one thing in it.
fn manifest_text() -> String {
    format!(
        r#"
[original]
repo = "https://example.org/original.git"
commit = "{COMMIT}"
run = ["vendor/original/bin/tool", "driver/driver.py"]

[lean]
repo = "https://example.org/port.git"
commit = "{COMMIT}"
run = ["lean/.lake/build/bin/diffo-adapter"]

[generators]
primary = ["python", "gen/args.py"]

[[unit]]
name = "new"
theorem = "Port.new_proven"

[[unit]]
name = "len"
theorem = "Port.len_proven"
"#
    )
}

const POLICY: &str = r#"
[comparison]
values = "exact"
errors = "exact"

[declared_errors]
new = ["ValueError"]
len = []
"#;

fn manifest_error(text: &str) -> String {
    Manifest::from_toml(text).expect_err("the manifest should be refused")
}

fn policy_error(text: &str) -> String {
    let manifest = Manifest::from_toml(&manifest_text()).unwrap();
    Policy::from_toml(text, &manifest).expect_err("the policy should be refused")
}

#[test]
fn loads_the_pilot_target() {
    let target = Target::load(&pilot_target()).unwrap();
    let manifest = &target.manifest;

    assert_eq!(
        manifest.original.commit,
        "5e58eaad7c58df58dfa8ea549c87996e01dd1077"
    );
    assert_eq!(
        manifest.original.run,
        ["vendor/cpython/python", "driver/driver.py"]
    );
    assert_eq!(manifest.lean.commit, COMMIT);
    assert_eq!(manifest.lean.run, ["lean/.lake/build/bin/diffo-adapter"]);
    assert_eq!(
        manifest.lean.coverage_run.as_ref().unwrap(),
        &["lean/.lake/build/bin/diffo-adapter-coverage"]
    );
    assert!(!manifest.lean.other.contains_key("coverage_run"));
    assert_eq!(
        manifest.generators.keys().collect::<Vec<_>>(),
        ["independent", "primary"]
    );
    assert_eq!(
        manifest.generators["primary"].last().unwrap(),
        "gen/range_args.py"
    );

    let units: Vec<_> = manifest
        .units
        .iter()
        .map(|u| (u.name.as_str(), u.theorem.as_str()))
        .collect();
    assert_eq!(
        units,
        [
            ("new", "PyLean.RangeSlice.rangeNewLength_proven"),
            ("len", "PyLean.RangeSlice.lenOverflow_proven"),
            ("get", "PyLean.RangeSlice.getItemSeq_proven"),
            ("search", "PyLean.RangeSlice.searchTwin_proven"),
            ("slice", "PyLean.RangeSlice.rangeSliceSeq_proven"),
            ("errors", "PyLean.RangeSlice.sliceErrors_proven"),
            ("bool", "PyLean.RangeSlice.rangeBoolNonEmpty_proven"),
        ]
    );
    assert_eq!(
        manifest.unit("slice").unwrap().theorem,
        "PyLean.RangeSlice.rangeSliceSeq_proven"
    );
    assert!(manifest.unit("nope").is_none());

    // Build records are kept for people, not interpreted.
    assert_eq!(manifest.original.other["tag"].as_str(), Some("v3.15.2"));
    assert!(manifest.lean.other.contains_key("max_rss_kib"));

    assert_eq!(
        (
            target.policy.comparison.values,
            target.policy.comparison.errors
        ),
        (Rule::Exact, Rule::Exact)
    );
    assert_eq!(target.policy.declared_errors["new"], ["ValueError"]);
    assert_eq!(target.policy.declared_errors["len"], ["OverflowError"]);
    assert!(target.policy.declared_errors["bool"].is_empty());
    assert_eq!(target.policy.declared_errors.len(), 7);
}

#[test]
fn a_missing_target_file_is_named_in_the_error() {
    let error = Target::load(Path::new("/no/such/target"))
        .unwrap_err()
        .to_string();
    assert!(error.contains("/no/such/target/diffo.toml"), "{error}");
}

#[test]
fn accepts_the_small_manifest_and_policy() {
    let manifest = Manifest::from_toml(&manifest_text()).unwrap();
    assert_eq!(manifest.units.len(), 2);
    Policy::from_toml(POLICY, &manifest).unwrap();
    assert!(manifest.lean.coverage_run.is_none());
}

#[test]
fn a_side_must_say_how_to_run_it() {
    let text = manifest_text().replace(r#"run = ["lean/.lake/build/bin/diffo-adapter"]"#, "");
    assert!(manifest_error(&text).contains("run"));
    let text = manifest_text().replace(
        r#"run = ["lean/.lake/build/bin/diffo-adapter"]"#,
        "run = []",
    );
    assert!(manifest_error(&text).contains("lean"));
    let text = manifest_text().replace(r#"primary = ["python", "gen/args.py"]"#, "primary = []");
    assert!(manifest_error(&text).contains("primary"));
}

#[test]
fn a_coverage_run_must_name_a_worker_when_present() {
    let text = manifest_text();
    for command in ["[]", r#"[""]"#, r#""diffo-adapter-coverage""#] {
        let text = text.replace(
            "[generators]",
            &format!("coverage_run = {command}\n\n[generators]"),
        );
        assert!(manifest_error(&text).contains("coverage_run"), "{command}");
    }
}

#[test]
fn original_side_keeps_coverage_run_as_uninterpreted_build_metadata() {
    let text = manifest_text().replace("[lean]", "coverage_run = \"build note\"\n\n[lean]");
    let manifest = Manifest::from_toml(&text).unwrap();
    assert!(manifest.original.coverage_run.is_none());
    assert_eq!(
        manifest.original.other["coverage_run"].as_str(),
        Some("build note")
    );
}

#[test]
fn a_commit_must_be_a_full_hash_because_a_branch_is_not_a_pin() {
    for unpinned in ["main", "v3.15.2", "6eaf697", &COMMIT.to_uppercase(), ""] {
        let text = manifest_text().replacen(COMMIT, unpinned, 1);
        assert!(
            manifest_error(&text).contains("commit"),
            "accepted {unpinned:?}"
        );
    }
}

#[test]
fn units_must_exist_and_be_distinct() {
    let no_units = manifest_text()
        .split("[[unit]]")
        .next()
        .unwrap()
        .to_string();
    assert!(manifest_error(&no_units).contains("unit"));

    let same_name = manifest_text().replace(r#"name = "len""#, r#"name = "new""#);
    assert!(manifest_error(&same_name).contains("new"));

    let same_theorem = manifest_text().replace("Port.len_proven", "Port.new_proven");
    assert!(manifest_error(&same_theorem).contains("Port.new_proven"));

    let empty_name = manifest_text().replace(r#"name = "len""#, r#"name = """#);
    manifest_error(&empty_name);
}

#[test]
fn a_misspelled_table_is_refused_not_ignored() {
    let text = manifest_text().replace("[generators]", "[generator]");
    assert!(manifest_error(&text).contains("generator"));
    let text = format!(
        "{}\n[[unit]]\nname = \"x\"\ntheorem = \"T\"\ngenerater = \"g\"\n",
        manifest_text()
    );
    assert!(manifest_error(&text).contains("generater"));
}

#[test]
fn only_exact_comparison_exists_so_far() {
    assert!(
        policy_error(&POLICY.replace(r#"values = "exact""#, r#"values = "approximate""#))
            .contains("approximate")
    );
    policy_error(&POLICY.replace(r#"errors = "exact""#, ""));
    policy_error(&POLICY.replace(
        r#"errors = "exact""#,
        "errors = \"exact\"\nfloats = \"exact\"",
    ));
    // The alias rules sketched in the design are not implemented. Reading a
    // policy that has them as if it did not would compare by the wrong rule.
    let aliased =
        format!("{POLICY}\n[[error]]\noriginal = \"ValueError\"\nlean = \"valueError\"\n");
    assert!(policy_error(&aliased).contains("error"));
}

#[test]
fn declared_errors_must_cover_exactly_the_units() {
    assert!(policy_error(&POLICY.replace("len = []", "")).contains("len"));
    assert!(policy_error(&format!("{POLICY}get = []\n")).contains("get"));
}

#[test]
fn a_declared_error_is_a_bare_name() {
    // An error travels as "Name: message", so a name cannot hold what follows it.
    for name in ["Value Error", "ValueError: bad", "", "3Error", "a.b"] {
        let text = POLICY.replace(r#"["ValueError"]"#, &format!("[{name:?}]"));
        assert!(policy_error(&text).contains("new"), "accepted {name:?}");
    }
    let manifest = Manifest::from_toml(&manifest_text()).unwrap();
    for name in ["_Private", "Error2", "Ошибка"] {
        let text = POLICY.replace(r#"["ValueError"]"#, &format!("[{name:?}]"));
        Policy::from_toml(&text, &manifest).unwrap_or_else(|e| panic!("refused {name:?}: {e}"));
    }
}

#[test]
fn a_target_starts_its_workers_in_its_own_directory() {
    use diffo_core::process::Failure;
    use std::time::Duration;

    // A target whose programs do not exist: starting must fail, and must have
    // looked inside the target directory, not wherever the tool was started.
    let dir = std::env::temp_dir().join(format!("diffo-config-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("diffo.toml"), manifest_text()).unwrap();
    std::fs::write(dir.join("compare.toml"), POLICY).unwrap();
    let target = Target::load(&dir).unwrap();

    let request = serde_json::json!({"op": "describe"});
    let timeout = Duration::from_secs(5);
    for mut worker in [target.original(), target.lean()] {
        let result = worker.request::<_, serde_json::Value>(&request, timeout);
        assert!(matches!(result, Err(Failure::Spawn(_))), "{result:?}");
    }
    assert!(target.generator("primary").is_some());
    assert!(target.generator("secondary").is_none());

    // With the program in place, the same worker runs.
    std::fs::create_dir_all(dir.join("lean/.lake/build/bin")).unwrap();
    let adapter = dir.join("lean/.lake/build/bin/diffo-adapter");
    std::fs::write(
        &adapter,
        "#!/bin/sh\nread -r line\nprintf '{\"cwd\":\"%s\"}\\n' \"$PWD\"\n",
    )
    .unwrap();
    std::fs::set_permissions(
        &adapter,
        std::os::unix::fs::PermissionsExt::from_mode(0o755),
    )
    .unwrap();
    let reply: serde_json::Value = target.lean().request(&request, timeout).unwrap();
    assert_eq!(
        Path::new(reply["cwd"].as_str().unwrap()),
        std::fs::canonicalize(&dir).unwrap()
    );

    std::fs::remove_dir_all(&dir).unwrap();
}
