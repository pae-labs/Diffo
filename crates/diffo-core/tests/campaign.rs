//! The pure campaign pieces: the batch plan, the tally and summary schema,
//! size ranking, and the finding document — checked against fixture receipts
//! (`crates/diffo-cli/tests/fixtures/campaigns.json`) and the
//! recorded finding of `targets/pyform-range`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use num_bigint::BigInt;
use serde::Serialize;

use diffo_core::campaign::{
    FindingEntry, Rank, Row, Summary, batch_plan, size_rank, write_summary,
};
use diffo_core::classify::{
    Cell, Classification, ComparisonRule, OutcomeKind, QRow, Rejection, Verdict,
};
use diffo_core::message::{Answer, QAnswer, Verdict as QVerdict};
use diffo_core::record::{Batch, Classified, IncidentRow, Omitted, Source, Timings};
use diffo_core::value::Value;

fn int(n: i64) -> Value {
    Value::Int(BigInt::from(n))
}

fn record(fields: &[(&str, i64)]) -> Value {
    Value::record(
        fields
            .iter()
            .map(|(name, n)| (name.to_string(), int(*n)))
            .collect(),
    )
    .expect("distinct fields")
}

fn none_record(fields: &[(&str, i64)], nones: &[&str]) -> Value {
    Value::record(
        fields
            .iter()
            .map(|(name, n)| {
                let atom = if nones.contains(name) {
                    Value::None
                } else {
                    int(*n)
                };
                (name.to_string(), atom)
            })
            .collect(),
    )
    .expect("distinct fields")
}

fn q(verdict: QVerdict) -> Option<QAnswer> {
    Some(QAnswer {
        q: verdict,
        why: None,
    })
}

fn classification(
    cell: Cell,
    q_row: QRow,
    verdict: Verdict,
    comparison_rule: Option<ComparisonRule>,
    original_kind: OutcomeKind,
    lean_kind: OutcomeKind,
) -> Classification {
    let finding_class = match verdict {
        Verdict::SpecExcludesInput
        | Verdict::ValueMismatch
        | Verdict::QFailure
        | Verdict::CoveredSetupRejection => Some(
            [
                verdict.to_string(),
                original_kind.to_string(),
                lean_kind.to_string(),
                q_row.to_string(),
            ]
            .join("|"),
        ),
        Verdict::Agree | Verdict::BothReject => None,
    };
    Classification {
        cell,
        original_kind,
        lean_kind,
        q_row,
        verdict,
        comparison_rule,
        finding_class,
    }
}

fn classified_row(
    id: u64,
    source: Source,
    batch: Batch,
    value: Value,
    class: Classification,
) -> Classified {
    Classified {
        id,
        source,
        batch,
        value,
        original: Answer::Ok(int(1)),
        lean: Answer::Ok(int(1)),
        q: q(QVerdict::Holds),
        timing_ns: Timings::new().record("driver", 100).record("lean", 50),
        classification: class,
    }
}

fn summary() -> Summary {
    Summary::new(
        "slice",
        "PyLean.RangeSlice.rangeSliceSeq_proven",
        "primary",
        100_000,
        1729,
        5.0,
        "5e58eaad7c58df58dfa8ea549c87996e01dd1077",
        "6eaf6979bc96a9041346dcc8f6c982a5669c6ba0",
    )
}

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The recorded slice finding class of `targets/pyform-range`.
const SLICE_CLASS: &str = "spec_excludes_input|error:ValueError|rejected:precondition|excluded";

// ---------------------------------------------------------------- batch plan

#[test]
fn the_batch_plan_starts_with_the_seed_batch() {
    let batches: Vec<_> = batch_plan(0, 7).collect();
    assert_eq!(batches.len(), 1);
    assert_eq!(batches[0].id, -1);
    assert_eq!(batches[0].source, Source::Seed);
    assert_eq!(batches[0].seed, None);
    assert_eq!(batches[0].count, None);
}

#[test]
fn the_batch_plan_requests_batches_of_500_with_a_last_remainder() {
    let batches: Vec<_> = batch_plan(1200, 7).collect();
    assert_eq!(batches.len(), 4);
    assert_eq!(batches[0].id, -1);
    let random = &batches[1..];
    assert!(random.iter().all(|b| b.source == Source::Random));
    let counts: Vec<_> = random.iter().map(|b| b.count).collect();
    assert_eq!(counts, [Some(500), Some(500), Some(200)]);
    assert_eq!(random.iter().map(|b| b.id).collect::<Vec<_>>(), [0, 1, 2]);
    // Batches get distinct per-batch seeds, as the pilot's getrandbits(64) does.
    let first: Vec<_> = random.iter().map(|b| b.seed).collect();
    assert!(first.iter().all(|seed| seed.is_some()));
    assert_eq!(
        first.iter().collect::<BTreeSet<_>>().len(),
        first.len(),
        "each generate batch draws its own seed"
    );
    let second: Vec<_> = batch_plan(1200, 7).skip(1).map(|b| b.seed).collect();
    assert_eq!(first, second, "the plan is deterministic in its seed");
    let other: Vec<_> = batch_plan(1200, 8).skip(1).map(|b| b.seed).collect();
    assert_ne!(first, other, "a different campaign seed draws differently");
}

#[test]
fn one_partial_batch_is_requested_when_count_is_under_the_batch_size() {
    let batches: Vec<_> = batch_plan(3, 17).collect();
    assert_eq!(batches.len(), 2);
    assert_eq!(batches[1].count, Some(3));
    assert_eq!(batches[1].id, 0);
}

// --------------------------------------------------------------- size ranking

#[test]
fn size_ranks_by_total_magnitude_then_atom_count_then_raw_text() {
    let zero = record(&[("a", 0), ("b", 0)]);
    let five = record(&[("a", 5), ("b", 0)]);
    let two_and_two = record(&[("a", 2), ("b", 2)]);
    // Total magnitude first: 2+2 loses to 5.
    assert!(size_rank(&five) > size_rank(&two_and_two));
    // Zero magnitude beats everything with any magnitude.
    assert!(size_rank(&zero) < size_rank(&two_and_two));
    // The recorded zero-slice-step witness, with omitted (`none`) atoms.
    let witness = none_record(
        &[("a", 0), ("b", 0), ("s", 0), ("u", 0), ("v", 0), ("t", 0)],
        &["s", "u", "v"],
    );
    let rank = size_rank(&witness);
    assert_eq!(rank.magnitude, num_bigint::BigUint::from(0u32));
    assert_eq!(rank.ints, 3); // a, b, t; s, u, v are `none`.
    assert_eq!(
        rank.atoms,
        ["0", "0", "", "", "", "0"],
        "raw decimal strings over the fields, empty for non-int atoms"
    );
}

#[test]
fn negative_and_positive_magnitude_tie_breaks_on_raw_text_like_the_pilot() {
    let minus_five = record(&[("a", -5)]);
    let five = record(&[("a", 5)]);
    assert_eq!(size_rank(&minus_five).magnitude, size_rank(&five).magnitude);
    // The pilot compares raw decimal text: '-' sorts before digits.
    assert!(size_rank(&minus_five) < size_rank(&five));
    // A non-record value falls back to (0, 0, its encoding).
    let bare = size_rank(&int(7));
    assert_eq!(
        bare,
        Rank {
            magnitude: num_bigint::BigUint::from(0u32),
            ints: 0,
            atoms: vec![int(7).to_json()],
        }
    );
}

// -------------------------------------------------------------------- tally

/// A small synthetic run mirroring the recorded `slice`/`primary` receipt:
/// agreeing rows, one exclusion finding, a rejection, a mismatch, an omitted
/// budget input and a driver incident, split over the seed and random
/// sources.
fn tallied_summary() -> Summary {
    let mut summary = summary();
    let rows = vec![
        Row::Classified(classified_row(
            1,
            Source::Seed,
            Batch::Seed,
            none_record(
                &[("a", 0), ("b", 0), ("s", 0), ("u", 0), ("v", 0), ("t", 0)],
                &["s", "u", "v"],
            ),
            classification(
                Cell::AcceptedCovered,
                QRow::Holds,
                Verdict::Agree,
                Some(ComparisonRule::ExactValue),
                OutcomeKind::Ok,
                OutcomeKind::Ok,
            ),
        )),
        Row::Classified(Classified {
            id: 2,
            source: Source::Seed,
            batch: Batch::Seed,
            value: none_record(
                &[("a", 0), ("b", 0), ("s", 0), ("u", 0), ("v", 0), ("t", 0)],
                &["s", "u", "v"],
            ),
            original: Answer::Error("ValueError: slice step cannot be zero".into()),
            lean: Answer::Rejected("precondition".into()),
            q: None,
            timing_ns: Timings::new().record("driver", 200).record("lean", 60),
            classification: classification(
                Cell::AcceptedExcluded,
                QRow::Excluded,
                Verdict::SpecExcludesInput,
                None,
                OutcomeKind::Error("ValueError".into()),
                OutcomeKind::Rejected(Rejection::Precondition),
            ),
        }),
        Row::Classified(classified_row(
            3,
            Source::Random,
            Batch::Number(0),
            record(&[("a", 5)]),
            classification(
                Cell::AcceptedCovered,
                QRow::Unchecked,
                Verdict::Agree,
                Some(ComparisonRule::ExactValue),
                OutcomeKind::Ok,
                OutcomeKind::Ok,
            ),
        )),
        Row::Classified(Classified {
            id: 4,
            source: Source::Random,
            batch: Batch::Number(0),
            value: record(&[("a", 1)]),
            original: Answer::Rejected("setup".into()),
            lean: Answer::Rejected("type".into()),
            q: None,
            timing_ns: Timings::new().record("driver", 30).record("lean", 20),
            classification: classification(
                Cell::RejectedExcluded,
                QRow::NoOriginalOutput,
                Verdict::BothReject,
                None,
                OutcomeKind::Rejected(Rejection::Setup),
                OutcomeKind::Rejected(Rejection::Type),
            ),
        }),
        Row::Classified(Classified {
            id: 5,
            source: Source::Random,
            batch: Batch::Number(1),
            value: record(&[("a", 2)]),
            original: Answer::Ok(int(2)),
            lean: Answer::Ok(int(3)),
            q: q(QVerdict::Fails),
            timing_ns: Timings::new()
                .record("driver", 10)
                .record("lean", 5)
                .record("check_q", 7),
            classification: classification(
                Cell::AcceptedCovered,
                QRow::Fails,
                Verdict::ValueMismatch,
                None,
                OutcomeKind::Ok,
                OutcomeKind::Ok,
            ),
        }),
        Row::Omitted(Omitted {
            id: 6,
            source: Source::Random,
            batch: Batch::Number(1),
            value: Some(record(&[("a", 9)])),
            original: Some(Answer::Rejected("budget".into())),
            omitted: "driver_budget".into(),
            timing_ns: Timings::new().record("driver", 4),
        }),
        Row::Incident(IncidentRow {
            id: 7,
            source: Source::Random,
            batch: Batch::Number(1),
            incident: diffo_core::record::Incident::failure("driver", "read_timeout"),
            timing_ns: Timings::new().record("driver", 2),
        }),
    ];
    for row in &rows {
        summary.tally(row);
    }
    summary
}

#[test]
fn the_tally_reproduces_the_recorded_counters() {
    let summary = tallied_summary();
    // inputs counts every row; classified only complete comparisons.
    assert_eq!(summary.inputs, 7);
    assert_eq!(summary.classified, 5);
    assert_eq!(summary.accepted, 4);
    assert_eq!(summary.covered, 3);
    assert_eq!(
        summary.cells,
        BTreeMap::from([
            ("accepted_covered".to_string(), 3),
            ("accepted_excluded".to_string(), 1),
            ("rejected_covered".to_string(), 0),
            ("rejected_excluded".to_string(), 1),
        ])
    );
    assert_eq!(
        summary.q_rows,
        BTreeMap::from([
            ("holds".to_string(), 1),
            ("fails".to_string(), 1),
            ("unchecked".to_string(), 1),
            ("excluded".to_string(), 1),
            ("no_original_output".to_string(), 1),
        ])
    );
    assert_eq!(
        summary.lean_rejections,
        BTreeMap::from([("precondition".to_string(), 1), ("type".to_string(), 1),])
    );
    assert_eq!(
        summary.verdicts,
        BTreeMap::from([
            ("agree".to_string(), 2),
            ("both_reject".to_string(), 1),
            ("spec_excludes_input".to_string(), 1),
            ("value_mismatch".to_string(), 1),
        ])
    );
    assert_eq!(
        summary.comparison_rules,
        BTreeMap::from([("exact_value".to_string(), 2)])
    );
    assert_eq!(
        summary.mismatch_q,
        BTreeMap::from([("fails".to_string(), 1)])
    );
    assert_eq!(
        summary.omitted,
        BTreeMap::from([("driver_budget".to_string(), 1)])
    );
    assert_eq!(
        summary.incidents,
        BTreeMap::from([("driver:read_timeout".to_string(), 1)])
    );
}

#[test]
fn the_tally_splits_cohorts_by_source_like_the_receipt() {
    let summary = tallied_summary();
    let seed = &summary.by_source["seed"];
    assert_eq!(seed.inputs, 2);
    assert_eq!(seed.accepted, 2);
    assert_eq!(
        seed.cells,
        BTreeMap::from([
            ("accepted_covered".to_string(), 1),
            ("accepted_excluded".to_string(), 1),
        ])
    );
    assert_eq!(
        seed.q_rows,
        BTreeMap::from([("holds".to_string(), 1), ("excluded".to_string(), 1),])
    );
    let random = &summary.by_source["random"];
    assert_eq!(random.inputs, 5);
    assert_eq!(random.accepted, 2);
    assert_eq!(random.q_rows[&"no_original_output".to_string()], 1);
    // A source that never appeared is absent, like the pilot's setdefault.
    assert!(!summary.by_source.contains_key("submitted"));
}

#[test]
fn the_tally_sums_timings_per_side() {
    let summary = tallied_summary();
    let driver = &summary.timing_ns["driver"];
    assert_eq!(driver.calls, 7);
    assert_eq!(driver.total, 100 + 200 + 100 + 30 + 10 + 4 + 2);
    let lean = &summary.timing_ns["lean"];
    assert_eq!(lean.calls, 5);
    assert_eq!(lean.total, 50 + 60 + 50 + 20 + 5);
    let check_q = &summary.timing_ns["check_q"];
    assert_eq!(check_q.calls, 1);
    assert_eq!(check_q.total, 7);
}

#[test]
fn findings_keep_the_smallest_row_by_size() {
    let mut summary = tallied_summary();
    // Row 2 is the only finding; a larger finding row must not displace it.
    let bigger = Classified {
        id: 8,
        source: Source::Random,
        batch: Batch::Number(1),
        value: record(&[("a", 0), ("b", 0), ("s", 0), ("u", 0), ("v", 0), ("t", 4)]),
        original: Answer::Error("ValueError: slice step cannot be zero".into()),
        lean: Answer::Rejected("precondition".into()),
        q: None,
        timing_ns: Timings::new(),
        classification: classification(
            Cell::AcceptedExcluded,
            QRow::Excluded,
            Verdict::SpecExcludesInput,
            None,
            OutcomeKind::Error("ValueError".into()),
            OutcomeKind::Rejected(Rejection::Precondition),
        ),
    };
    summary.tally(&Row::Classified(bigger));
    let entry: &FindingEntry = &summary.findings[SLICE_CLASS];
    assert_eq!(entry.count, 2);
    assert_eq!(entry.smallest_observed_id, None, "set only by the runner");
    let (_, row) = entry.smallest.as_ref().expect("the smallest row is kept");
    assert_eq!(row.id, 2);
}

// ------------------------------------------------------------------ summary

#[test]
fn the_summary_json_has_the_pilots_keys() {
    let json = summary().to_json();
    let keys: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
    let mut expected = [
        "schema",
        "unit",
        "theorem",
        "generator",
        "mode",
        "pinned_commits",
        "random_requested",
        "seed",
        "batch_size",
        "input_timeout_s",
        "inputs",
        "classified",
        "accepted",
        "covered",
        "cells",
        "q_rows",
        "lean_rejections",
        "verdicts",
        "mismatch_q",
        "comparison_rules",
        "by_source",
        "omitted",
        "incidents",
        "generator_incidents",
        "batches",
        "timing_ns",
        "findings",
        "distinct_classes",
        "elapsed_ns",
        "raw_file",
    ]
    .iter()
    .map(|key| key.to_string())
    .collect::<Vec<_>>();
    expected.sort();
    assert_eq!(keys, expected, "the pilot's summary keys, exactly");
}

#[test]
fn a_described_summary_adds_the_generator_keys() {
    let mut summary = summary();
    summary.describe_succeeded(
        vec![serde_json::json!({"id": "integer_bits", "kind": "budget"})],
        serde_json::json!({"name": "primary"}),
        serde_json::json!({"comparison": {"values": "exact", "errors": "exact"}}),
    );
    let keys = summary
        .to_json()
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect::<Vec<_>>();
    assert!(keys.contains(&"restrictions".to_string()));
    assert!(keys.contains(&"generator_description".to_string()));
    assert!(keys.contains(&"policy".to_string()));
    assert_eq!(keys.len(), 33);
}

#[test]
fn an_undescribed_summary_omits_the_generator_keys() {
    let json = summary().to_json();
    let keys = json.as_object().unwrap();
    assert!(!keys.contains_key("restrictions"));
    assert!(!keys.contains_key("generator_description"));
    assert!(!keys.contains_key("policy"));
}

#[test]
fn the_summary_file_is_pretty_sorted_and_newline_terminated_and_exclusive() {
    let dir = std::env::temp_dir().join(format!("diffo-campaign-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("slice.summary.json");
    write_summary(&path, &summary()).unwrap();
    let text = std::fs::read_to_string(&path).unwrap();
    assert!(text.ends_with("}\n"), "trailing newline");
    assert!(
        text.starts_with("{\n  \"accepted\":"),
        "sorted keys, 2-space indent"
    );
    // json.dump(indent=2, sort_keys=True) separates this way.
    assert!(text.contains("\n  \"batch_size\": 500,\n"));
    // Exclusive create: a second run in the same directory is refused.
    assert!(write_summary(&path, &summary()).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn timing_means_are_divided_like_the_pilots_true_division() {
    let mut summary = tallied_summary();
    summary.describe_succeeded(Vec::new(), serde_json::json!({}), serde_json::json!({}));
    let json = summary.to_json();
    let driver = &json["timing_ns"]["driver"];
    assert_eq!(driver["calls"], 7);
    assert_eq!(driver["total"], 446);
    assert_eq!(driver["mean"], serde_json::json!(446f64 / 7f64));
}

// ------------------------------------------------------------------ findings

#[test]
fn the_recorded_finding_document_round_trips_byte_for_byte() {
    let path = repository().join("targets/pyform-range/findings/zero-slice-step/finding.json");
    let text = std::fs::read_to_string(&path).unwrap();
    let finding: diffo_core::finding::Finding = serde_json::from_str(&text).expect("parses");
    assert_eq!(finding.theorem, "PyLean.RangeSlice.rangeSliceSeq_proven");
    assert_eq!(finding.kind, "spec_excludes_input");
    assert_eq!(
        finding.restriction_state.get("slice_step_nonzero"),
        Some(&false)
    );
    assert_eq!(
        finding
            .active_budget
            .get("integer_bits")
            .map(|limit| limit.to_string()),
        Some("256".to_string())
    );
    assert_eq!(
        finding.occurrences_including_seeds.get("primary"),
        Some(&11833)
    );
    let dir = std::env::temp_dir().join(format!("diffo-finding-roundtrip-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let written = finding.write(&dir).unwrap();
    let rewritten = std::fs::read_to_string(written).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(rewritten, text, "byte-for-byte round trip");
}

#[test]
fn a_finding_document_is_written_exclusively_under_its_class_name() {
    let dir = std::env::temp_dir().join(format!("diffo-finding-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let finding = diffo_core::finding::Finding {
        theorem: "T.u_proven".into(),
        cell: "accepted_excluded".into(),
        q_row: "excluded".into(),
        kind: "spec_excludes_input".into(),
        input: record(&[("x", 0)]),
        original: Answer::Error("ValueError: zero".into()),
        lean: Answer::Rejected("precondition".into()),
        unguarded_model: None,
        comparison_rule: None,
        reason: None,
        restriction_state: diffo_core::finding::OrderedMap::from_pairs(vec![(
            "x_budget".to_string(),
            true,
        )]),
        active_budget: diffo_core::finding::OrderedMap::from_pairs(vec![(
            "x_budget".to_string(),
            serde_json::json!(9),
        )]),
        active_documented_restrictions: vec![],
        occurrences_including_seeds: diffo_core::finding::OrderedMap::from_pairs(vec![(
            "primary".to_string(),
            2,
        )]),
        cpython_commit: Some("a".repeat(40)),
        formalization_commit: Some("b".repeat(40)),
        runner_revision: diffo_core::finding::runner_revision(),
    };
    let written = finding.write(&dir).unwrap();
    assert_eq!(written, dir.join("finding.json"));
    assert!(finding.write(&dir).is_err(), "exclusive create");
    let text = std::fs::read_to_string(&written).unwrap();
    assert!(text.starts_with("{\n  \"theorem\": \"T.u_proven\",\n"));
    assert!(text.contains("\"runner_revision\": \""));

    // The recorded naming scheme: ordinal-unit-kind.
    assert_eq!(
        diffo_core::finding::directory_name(
            "rangeNewLength",
            "spec_excludes_input|error:x|rejected:y|excluded",
            7
        ),
        "0007-rangeNewLength-spec_excludes_input"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Serializes like the runner's log rows do.
#[allow(dead_code)]
fn pilot_line<T: Serialize>(row: &T) -> String {
    diffo_core::record::to_pilot_line(row)
}
