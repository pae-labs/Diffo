//! Re-runs the pilot's reduction of the zero-slice-step finding against the
//! real pinned workers, and must land on the recorded witness.
//!
//! Takes the first row in the recorded `primary`/`slice` log carrying the
//! finding class of `targets/pyform-range/findings/zero-slice-step/finding.json`
//! and shrinks it the way the pilot does: every candidate must hold exactly
//! the original's restriction bits and reproduce the original's finding class
//! and q answer, through the real generator, driver, and adapter. The shrunk
//! witness must equal the recorded finding input byte for byte.
//!
//! Ignored by default: it needs the pinned CPython and Lean builds under
//! `targets/pyform-range/` and the recorded run under `runs/rangeslice-A/`,
//! neither of which is checked into the repository.
//!
//! ```sh
//! cargo test -p diffo-core --test shrink_pilot -- --ignored
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use diffo_core::classify::classify;
use diffo_core::config::{Policy, Target};
use diffo_core::message::{
    Answer, Description, GeneratorRequest, Holds, QAnswer, Request, Restriction, RestrictionKind,
};
use diffo_core::process::Worker;
use diffo_core::record::to_pilot_line;
use diffo_core::shrink::{Outcome, Shrinker};
use diffo_core::value::Value;
use serde::Deserialize;

const TIMEOUT: Duration = Duration::from_secs(30);
const UNIT: &str = "slice";
/// The pilot's `FIELDS["slice"]` and `OPTIONAL`.
const FIELDS: [&str; 6] = ["a", "b", "s", "u", "v", "t"];
const OPTIONAL: [&str; 4] = ["s", "u", "v", "t"];
const FINDING_CLASS: &str = "spec_excludes_input|error:ValueError|rejected:precondition|excluded";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// One row of the pilot's raw log, reduced to what the shrink needs.
/// Incident and omitted rows carry no value.
#[derive(Deserialize)]
struct Row {
    value: Option<Value>,
    finding_class: Option<String>,
    q: Option<QAnswer>,
}

#[derive(Deserialize)]
struct Finding {
    input: Value,
}

/// The pilot's `holds()`: a reply that does not name exactly the unit's
/// restrictions (and only bools under them, which decoding already insists
/// on) is the generator's incident, not an answer.
fn checked_holds(holds: Holds, ids: &BTreeSet<String>) -> Result<Holds, String> {
    let named: BTreeSet<String> = holds.holds.keys().cloned().collect();
    if &named != ids {
        return Err("invalid_restriction_check".to_string());
    }
    Ok(holds)
}

/// The pilot's `try_atom`, on the real workers: a check naming the wrong
/// restrictions is an incident; otherwise restriction bits must match, then
/// both sides run, then `check_q` where neither side rejected, then
/// `classify`. A worker failure is an incident: `Err`, and the whole shrink
/// stops — as the pilot's does on any incident.
#[allow(clippy::too_many_arguments)]
fn keeps_the_signature(
    generator: &mut Worker,
    original: &mut Worker,
    lean: &mut Worker,
    policy: &Policy,
    theorem: &str,
    signature: (&Option<String>, &Option<QAnswer>),
    ids: &BTreeSet<String>,
    original_bits: &BTreeMap<String, bool>,
    value: &Value,
) -> Result<bool, String> {
    let check = GeneratorRequest::Check { unit: UNIT, value };
    let holds = generator
        .request(&check, TIMEOUT)
        .map_err(|f| f.to_string())?;
    // A check that does not name exactly the unit's restrictions is the
    // generator's incident; the pilot aborts the whole shrink on it.
    let holds = checked_holds(holds, ids)?;
    if &holds.holds != original_bits {
        return Ok(false);
    }
    let run = Request::Run { theorem, value };
    let from_original: Answer = original.request(&run, TIMEOUT).map_err(|f| f.to_string())?;
    let from_lean: Answer = lean.request(&run, TIMEOUT).map_err(|f| f.to_string())?;
    let q: Option<QAnswer> = if !matches!(from_original, Answer::Rejected(_))
        && !matches!(from_lean, Answer::Rejected(_))
    {
        let check = Request::CheckQ {
            theorem,
            value,
            output: &from_original,
        };
        Some(lean.request(&check, TIMEOUT).map_err(|f| f.to_string())?)
    } else {
        None
    };
    let classification = classify(&from_original, &from_lean, q.as_ref(), policy, UNIT)
        .map_err(|e| e.to_string())?;
    Ok(&classification.finding_class == signature.0 && &q == signature.1)
}

#[test]
#[ignore = "needs the pinned builds and a recorded pilot run"]
fn the_zero_slice_step_row_shrinks_to_the_recorded_witness() {
    let repository = repository();
    let target_dir = repository.join("targets/pyform-range");
    let log = repository.join("runs/rangeslice-A/primary/slice.jsonl.gz");
    let pinned_python = target_dir.join("vendor/cpython/python");
    let pinned_adapter = target_dir.join("lean/.lake/build/bin/diffo-adapter");
    if !log.is_file() || !pinned_python.is_file() || !pinned_adapter.is_file() {
        return;
    }

    let target = Target::load(&target_dir).expect("the target files parse");
    let theorem = target.manifest.unit(UNIT).unwrap().theorem.clone();
    let finding: Finding = serde_json::from_str(
        &std::fs::read_to_string(target_dir.join("findings/zero-slice-step/finding.json"))
            .expect("the recorded finding"),
    )
    .expect("the finding parses");

    // The first recorded row carrying the finding, as the pilot's log has it.
    let mut zcat = match Command::new("zcat")
        .arg(&log)
        .stdout(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        // Like the missing-data guards above: a machine without zcat is not
        // a failing test, it is a skipped one.
        Err(_) => {
            eprintln!("skipping: zcat is not installed");
            return;
        }
    };
    let mut row = None;
    for line in BufReader::new(zcat.stdout.take().unwrap()).lines() {
        let parsed: Row = serde_json::from_str(&line.expect("the log is utf-8")).expect("a row");
        if parsed.finding_class.as_deref() == Some(FINDING_CLASS) {
            row = Some(parsed);
            break;
        }
    }
    let _ = zcat.kill();
    let _ = zcat.wait();
    let row = row.expect("the recorded run contains the finding");

    let restrictions: Vec<Restriction> = {
        let mut generator = target.generator("primary").unwrap();
        let described: Description = generator
            .request(&GeneratorRequest::Describe { unit: UNIT }, TIMEOUT)
            .expect("describe");
        described
            .restrictions
            .into_iter()
            .filter(|r| {
                r.units
                    .as_ref()
                    .is_none_or(|units| units.iter().any(|u| u == UNIT))
            })
            .collect()
    };
    let mut generator = target.generator("primary").unwrap();
    let mut original = target.original();
    let mut lean = target.lean();
    let ids: BTreeSet<String> = restrictions.iter().map(|r| r.id.clone()).collect();

    // Pilot gates before the loop: the original's bits, with a failed
    // documented or budget restriction reported as outside_restrictions.
    // A check that does not name the unit's restrictions is the generator's
    // incident, which makes the pilot's status infrastructure.
    let check = GeneratorRequest::Check {
        unit: UNIT,
        value: row
            .value
            .as_ref()
            .expect("the finding row carries its value"),
    };
    let original_holds = generator
        .request(&check, TIMEOUT)
        .expect("the generator answers the original");
    let original_bits =
        checked_holds(original_holds, &ids).expect("infrastructure: invalid_restriction_check");
    for r in &restrictions {
        if matches!(
            r.kind,
            RestrictionKind::Documented | RestrictionKind::Budget
        ) {
            assert!(
                original_bits.holds.get(&r.id).copied().unwrap_or(false),
                "outside_restrictions: {} does not hold",
                r.id
            );
        }
    }
    assert_eq!(
        original_bits.holds,
        BTreeMap::from([
            ("integer_bits".to_string(), true),
            ("range_step_nonzero".to_string(), true),
            ("slice_step_nonzero".to_string(), false),
        ]),
        "the finding's restriction_state",
    );

    let value = row.value.expect("the finding row carries its value");
    let mut shrinker = Shrinker::new(value, &FIELDS, &OPTIONAL).expect("a slice record");
    loop {
        let Some(candidate) = shrinker.next_candidate() else {
            break;
        };
        let kept = keeps_the_signature(
            &mut generator,
            &mut original,
            &mut lean,
            &target.policy,
            &theorem,
            (&row.finding_class, &row.q),
            &ids,
            &original_bits.holds,
            candidate,
        );
        match kept {
            Ok(true) => shrinker.accept(),
            Ok(false) => shrinker.reject(),
            Err(failure) => {
                shrinker.incident();
                panic!("the shrink was interrupted: {failure}");
            }
        }
    }
    let (attempts, witness) = match shrinker.outcome() {
        Some(Outcome::Reduced { attempts, witness }) => (attempts, witness),
        Some(Outcome::Interrupted {
            attempts,
            witness_so_far,
        }) => panic!(
            "interrupted after {attempts} attempts at {}",
            to_pilot_line(&witness_so_far)
        ),
        None => panic!("the shrink loop ended without an outcome"),
    };
    // a and b are already 0; s:none is kept; t:none loses the zero step and
    // is asked once per pass.
    assert_eq!(attempts, 4, "b:0, s:none, then t:none rejected twice");
    assert_eq!(
        to_pilot_line(&witness),
        to_pilot_line(&finding.input),
        "the witness is the recorded finding input, byte for byte: {witness:?}"
    );
    println!(
        "reduced in {attempts} attempts to {}",
        to_pilot_line(&witness)
    );
}
