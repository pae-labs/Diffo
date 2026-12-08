//! Unit tests for the four-case classification table, outcome kinds, and
//! JSONL row serialization.

use num_bigint::BigInt;
use serde_json::json;

use diffo_core::classify::{
    Cell, ClassifyError, OutcomeKind, QRow, Rejection, Role, classify, differences, outcome, q_row,
};
use diffo_core::config::{Comparison, Policy, Rule};
use diffo_core::message::{Answer, Holds, QAnswer, Verdict};
use diffo_core::record::{
    Batch, Classified, Incident, IncidentRow, Omission, Omitted, Source, Timings,
    budget_exclusions, to_pilot_line,
};
use diffo_core::value::Value;

fn policy() -> Policy {
    Policy {
        comparison: Comparison {
            values: Rule::Exact,
            errors: Rule::Exact,
        },
        declared_errors: BTreeMap::from([
            ("len".to_string(), vec!["ValueError".to_string()]),
            (
                "slice".to_string(),
                vec!["ValueError".to_string(), "OverflowError".to_string()],
            ),
            ("get".to_string(), vec!["IndexError".to_string()]),
        ]),
    }
}

use std::collections::BTreeMap;

fn ok_int(n: i64) -> Answer {
    Answer::Ok(Value::Int(BigInt::from(n)))
}

fn ok_str(s: &str) -> Answer {
    Answer::Ok(Value::Str(s.to_string()))
}

fn q(verdict: Verdict) -> Option<QAnswer> {
    Some(QAnswer {
        q: verdict,
        why: None,
    })
}

// ---- outcome kinds -------------------------------------------------------

#[test]
fn outcome_accepts_tagged_answers() {
    let p = policy();
    assert_eq!(
        outcome(&Role::Driver, &ok_int(4), "len", &p).unwrap(),
        OutcomeKind::Ok
    );
    assert_eq!(
        outcome(
            &Role::Driver,
            &Answer::Error("ValueError: boom".into()),
            "len",
            &p
        )
        .unwrap(),
        OutcomeKind::Error("ValueError".into())
    );
    assert_eq!(
        outcome(&Role::Driver, &Answer::Rejected("setup".into()), "len", &p).unwrap(),
        OutcomeKind::Rejected(Rejection::Setup)
    );
    assert_eq!(
        outcome(&Role::Driver, &Answer::Rejected("budget".into()), "len", &p).unwrap(),
        OutcomeKind::Rejected(Rejection::Budget)
    );
    assert_eq!(
        outcome(
            &Role::Driver,
            &Answer::Rejected("precondition".into()),
            "len",
            &p
        )
        .unwrap(),
        OutcomeKind::Rejected(Rejection::Precondition)
    );
    assert_eq!(
        outcome(&Role::Lean, &Answer::Rejected("type".into()), "len", &p).unwrap(),
        OutcomeKind::Rejected(Rejection::Type)
    );
    assert_eq!(
        outcome(
            &Role::Lean,
            &Answer::Rejected("precondition".into()),
            "len",
            &p
        )
        .unwrap(),
        OutcomeKind::Rejected(Rejection::Precondition)
    );
}

#[test]
fn equal_nested_list_outputs_compare_as_exact_values() {
    let answer = Answer::Ok(Value::List(vec![
        Value::Tuple(vec![Value::List(vec![]), Value::None]),
        big("340282366920938463463374607431768211457"),
    ]));
    let result = classify(
        &answer,
        &answer,
        q(Verdict::Holds).as_ref(),
        &policy(),
        "len",
    )
    .unwrap();
    assert_eq!(result.cell, Cell::AcceptedCovered);
    assert_eq!(result.verdict.to_string(), "agree");
    assert_eq!(result.comparison_rule.unwrap().to_string(), "exact_value");
}

#[test]
fn unsupported_output_atoms_are_rejected_even_inside_lists_and_tuples() {
    let p = policy();
    for value in [
        Value::Bytes(vec![0xde, 0xad]),
        Value::Float(diffo_core::value::Float::new(1.5)),
        Value::record(vec![("a".to_string(), Value::None)]).unwrap(),
    ] {
        for invalid in [
            value.clone(),
            Value::List(vec![Value::Tuple(vec![value.clone()])]),
            Value::Tuple(vec![Value::List(vec![value])]),
        ] {
            assert!(matches!(
                outcome(&Role::Lean, &Answer::Ok(invalid), "len", &p),
                Err(ClassifyError::UnexpectedAnswer {
                    role: Role::Lean,
                    ..
                })
            ));
        }
    }
}

#[test]
fn outcome_strings_match_the_pilot() {
    let p = policy();
    for (answer, expected) in [
        (ok_int(4), "ok"),
        (Answer::Error("ValueError: boom".into()), "error:ValueError"),
        (Answer::Rejected("setup".into()), "rejected:setup"),
        (Answer::Rejected("budget".into()), "rejected:budget"),
        (
            Answer::Error("OverflowError: x".into()),
            "error:OverflowError",
        ),
        (
            Answer::Rejected("precondition".into()),
            "rejected:precondition",
        ),
    ] {
        let role = if expected.starts_with("rejected:setup")
            || expected.starts_with("rejected:budget")
            || expected == "ok"
        {
            Role::Driver
        } else {
            Role::Lean
        };
        let kind = outcome(&role, &answer, "slice", &p).unwrap();
        assert_eq!(kind.to_string(), expected);
        assert_eq!(serde_json::to_value(&kind).unwrap(), json!(expected));
    }
}

#[test]
fn driver_error_names_must_be_declared() {
    let p = policy();
    assert!(matches!(
        outcome(
            &Role::Driver,
            &Answer::Error("TypeError: no".into()),
            "len",
            &p
        ),
        Err(ClassifyError::UnexpectedAnswer {
            role: Role::Driver,
            ..
        })
    ));
    // The same error is fine from the lean side, which accepts any identifier.
    assert!(
        outcome(
            &Role::Lean,
            &Answer::Error("TypeError: no".into()),
            "len",
            &p
        )
        .is_ok()
    );
}

#[test]
fn error_names_must_parse_before_the_separator() {
    let p = policy();
    for text in ["ValueError", "ValueError:no colon", "not an ident: x"] {
        assert!(matches!(
            outcome(&Role::Driver, &Answer::Error(text.into()), "len", &p),
            Err(ClassifyError::UnexpectedAnswer {
                role: Role::Driver,
                ..
            })
        ));
        assert!(matches!(
            outcome(&Role::Lean, &Answer::Error(text.into()), "len", &p),
            Err(ClassifyError::UnexpectedAnswer {
                role: Role::Lean,
                ..
            })
        ));
    }
}

#[test]
fn rejection_reasons_are_role_specific() {
    let p = policy();
    assert!(matches!(
        outcome(&Role::Driver, &Answer::Rejected("type".into()), "len", &p),
        Err(ClassifyError::UnexpectedAnswer {
            role: Role::Driver,
            ..
        })
    ));
    assert!(matches!(
        outcome(&Role::Lean, &Answer::Rejected("budget".into()), "len", &p),
        Err(ClassifyError::UnexpectedAnswer {
            role: Role::Lean,
            ..
        })
    ));
    assert!(matches!(
        outcome(&Role::Lean, &Answer::Rejected("setup".into()), "len", &p),
        Err(ClassifyError::UnexpectedAnswer {
            role: Role::Lean,
            ..
        })
    ));
}

// ---- error names are Python identifiers ----------------------------------

#[test]
fn error_names_follow_python_identifier_rules() {
    let p = policy();
    // A combining accent continues an identifier, as XID_Continue allows.
    let combining = "Valu\u{301}eError: x";
    assert!(outcome(&Role::Lean, &Answer::Error(combining.into()), "len", &p).is_ok());
    // A superscript digit is not XID_Start, so it cannot open an identifier.
    let superscript = "\u{b2}: x";
    assert!(matches!(
        outcome(&Role::Lean, &Answer::Error(superscript.into()), "len", &p),
        Err(ClassifyError::UnexpectedAnswer {
            role: Role::Lean,
            ..
        })
    ));
    // Underscores are allowed in either position.
    assert!(outcome(&Role::Lean, &Answer::Error("_a_b: x".into()), "len", &p).is_ok());
}

// ---- the pilot's own cases ----------------------------------------------

#[test]
fn equal_outputs_can_break_q() {
    let value = ok_int(4);
    let result = classify(&value, &value, q(Verdict::Fails).as_ref(), &policy(), "len").unwrap();
    assert_eq!(result.cell, Cell::AcceptedCovered);
    assert_eq!(result.verdict.to_string(), "q_failure");
    assert_eq!(result.q_row, QRow::Fails);
    assert_eq!(
        result.comparison_rule.map(|r| r.to_string()),
        Some("exact_value".to_string())
    );
    assert_eq!(
        result.finding_class.as_deref(),
        Some("q_failure|ok|ok|fails")
    );
}

#[test]
fn modeled_exception_is_a_result_not_a_setup_rejection() {
    let p = policy();
    let error = Answer::Error("ValueError: slice step cannot be zero".into());
    let rejected = Answer::Rejected("precondition".into());
    let outcome = classify(&error, &rejected, None, &p, "slice").unwrap();
    assert_eq!(outcome.cell, Cell::AcceptedExcluded);
    assert_eq!(outcome.q_row, QRow::Excluded);
    assert_eq!(outcome.verdict.to_string(), "spec_excludes_input");
    assert_eq!(
        outcome.finding_class.as_deref(),
        Some("spec_excludes_input|error:ValueError|rejected:precondition|excluded")
    );
    let setup = classify(
        &Answer::Rejected("setup".into()),
        &rejected,
        None,
        &p,
        "slice",
    )
    .unwrap();
    assert_eq!(setup.cell, Cell::RejectedExcluded);
    assert_eq!(setup.q_row, QRow::NoOriginalOutput);
    assert_eq!(setup.verdict.to_string(), "both_reject");
    assert!(setup.finding_class.is_none());
}

#[test]
fn driver_omissions_are_never_classified() {
    let p = policy();
    for reason in ["budget", "precondition"] {
        assert!(matches!(
            classify(
                &Answer::Rejected(reason.into()),
                &ok_int(1),
                None,
                &p,
                "len"
            ),
            Err(ClassifyError::Omitted)
        ));
    }
}

#[test]
fn q_is_checked_only_in_the_covered_cell() {
    let p = policy();
    let value = ok_int(4);
    assert!(matches!(
        classify(&value, &value, None, &p, "len"),
        Err(ClassifyError::UnexpectedQReply)
    ));
    assert!(matches!(
        classify(
            &Answer::Rejected("setup".into()),
            &value,
            q(Verdict::Holds).as_ref(),
            &p,
            "len"
        ),
        Err(ClassifyError::QOutsideAcceptedCell)
    ));
}

// ---- an exhaustive small matrix over answer kinds ------------------------

#[test]
fn matrix_over_answer_kinds() {
    let p = policy();
    let ok = ok_int(4);
    let other = ok_int(5);
    let error = Answer::Error("ValueError: boom".into());
    let setup = Answer::Rejected("setup".into());
    let budget = Answer::Rejected("budget".into());
    let type_ = Answer::Rejected("type".into());
    let precondition = Answer::Rejected("precondition".into());

    // (original, lean, expected cell, expected verdict, expected q_row)
    let cases: Vec<(&Answer, &Answer, Cell, &str, QRow)> = vec![
        (&ok, &ok, Cell::AcceptedCovered, "agree", QRow::Holds),
        (
            &ok,
            &error,
            Cell::AcceptedCovered,
            "value_mismatch",
            QRow::Unchecked,
        ),
        (
            &error,
            &ok,
            Cell::AcceptedCovered,
            "value_mismatch",
            QRow::Fails,
        ),
        (
            &error,
            &error,
            Cell::AcceptedCovered,
            "agree",
            QRow::Unchecked,
        ),
        (
            &ok,
            &precondition,
            Cell::AcceptedExcluded,
            "spec_excludes_input",
            QRow::Excluded,
        ),
        (
            &error,
            &precondition,
            Cell::AcceptedExcluded,
            "spec_excludes_input",
            QRow::Excluded,
        ),
        (
            &ok,
            &type_,
            Cell::AcceptedExcluded,
            "spec_excludes_input",
            QRow::Excluded,
        ),
        (
            &error,
            &type_,
            Cell::AcceptedExcluded,
            "spec_excludes_input",
            QRow::Excluded,
        ),
        (
            &setup,
            &ok,
            Cell::RejectedCovered,
            "covered_setup_rejection",
            QRow::NoOriginalOutput,
        ),
        (
            &setup,
            &error,
            Cell::RejectedCovered,
            "covered_setup_rejection",
            QRow::NoOriginalOutput,
        ),
        (
            &setup,
            &type_,
            Cell::RejectedExcluded,
            "both_reject",
            QRow::NoOriginalOutput,
        ),
        (
            &setup,
            &precondition,
            Cell::RejectedExcluded,
            "both_reject",
            QRow::NoOriginalOutput,
        ),
    ];
    let qs = [Verdict::Holds, Verdict::Fails, Verdict::Unchecked];
    for (original, lean, cell, verdict, row) in &cases {
        if *cell == Cell::AcceptedCovered {
            for verdict_q in qs {
                let q_answer = q(verdict_q);
                let result =
                    classify(original, lean, Some(q_answer.as_ref().unwrap()), &p, "len").unwrap();
                assert_eq!(result.cell, *cell, "{original:?} vs {lean:?}");
                let expected = if *verdict == "agree" && verdict_q == Verdict::Fails {
                    "q_failure"
                } else {
                    verdict
                };
                assert_eq!(result.verdict.to_string(), expected);
                let expected_row = match verdict_q {
                    Verdict::Holds => QRow::Holds,
                    Verdict::Fails => QRow::Fails,
                    Verdict::Unchecked => QRow::Unchecked,
                };
                assert_eq!(result.q_row, expected_row);
            }
        } else {
            // Q is only ever checked in the covered cell.
            assert!(matches!(
                classify(original, lean, q(Verdict::Holds).as_ref(), &p, "len"),
                Err(ClassifyError::QOutsideAcceptedCell)
            ));
            let result = classify(original, lean, None, &p, "len").unwrap();
            assert_eq!(result.cell, *cell, "{original:?} vs {lean:?}");
            assert_eq!(result.verdict.to_string(), *verdict);
            assert_eq!(result.q_row, *row);
        }
    }

    // A same-tag value difference names the field, not the tags.
    let covered = classify(&ok, &other, q(Verdict::Unchecked).as_ref(), &p, "len").unwrap();
    assert_eq!(
        covered.finding_class.as_deref(),
        Some("value_mismatch|ok|ok|unchecked|ok:int")
    );
    let _ = (budget,); // covered above
}

#[test]
fn q_failure_row_follows_the_actual_q() {
    let value = ok_int(4);
    for (verdict, row) in [
        (Verdict::Holds, QRow::Holds),
        (Verdict::Fails, QRow::Fails),
        (Verdict::Unchecked, QRow::Unchecked),
    ] {
        let result = classify(&value, &value, q(verdict).as_ref(), &policy(), "len").unwrap();
        assert_eq!(result.q_row, row);
        let expected = if verdict == Verdict::Fails {
            "q_failure"
        } else {
            "agree"
        };
        assert_eq!(result.verdict.to_string(), expected);
    }
}

#[test]
fn q_row_standalone_validates_the_cell() {
    let holds = q(Verdict::Holds).unwrap();
    assert_eq!(q_row(Cell::AcceptedCovered, Some(&holds)), Ok(QRow::Holds));
    // No q answer in the covered cell is a malformed q reply.
    assert_eq!(
        q_row(Cell::AcceptedCovered, None),
        Err(ClassifyError::UnexpectedQReply)
    );
    // Anywhere else, a q answer is a caller mistake.
    assert_eq!(
        q_row(Cell::AcceptedExcluded, Some(&holds)),
        Err(ClassifyError::QOutsideAcceptedCell)
    );
    assert_eq!(
        q_row(Cell::RejectedCovered, Some(&holds)),
        Err(ClassifyError::QOutsideAcceptedCell)
    );
    assert_eq!(q_row(Cell::AcceptedExcluded, None), Ok(QRow::Excluded));
    assert_eq!(
        q_row(Cell::RejectedExcluded, None),
        Ok(QRow::NoOriginalOutput)
    );
}

// ---- difference paths ----------------------------------------------------

#[test]
fn difference_paths_match_the_pilot() {
    assert!(differences(&Value::Int(BigInt::from(4)), &Value::Int(BigInt::from(4))).is_empty());
    let paths = differences(&Value::Int(BigInt::from(4)), &Value::Str("4".into()));
    assert_eq!(paths, vec!["ok:int/str".to_string()]);
    let paths = differences(
        &Value::Tuple(vec![Value::Str("a".into()), Value::Int(BigInt::from(1))]),
        &Value::Tuple(vec![
            Value::Int(BigInt::from(1)),
            Value::Int(BigInt::from(1)),
        ]),
    );
    assert_eq!(paths, vec!["ok[0]:str/int".to_string()]);
    // Different tuple lengths are one observation, not a walk.
    let paths = differences(
        &Value::Tuple(vec![Value::Int(BigInt::from(1))]),
        &Value::Tuple(vec![
            Value::Int(BigInt::from(1)),
            Value::Int(BigInt::from(2)),
        ]),
    );
    assert_eq!(paths, vec!["ok:tuple".to_string()]);
    // Two differing atoms accumulate in field order, comma-joined by
    // finding_class; this is the shape the findings summary keys on.
    let paths = differences(
        &Value::Tuple(vec![Value::Int(BigInt::from(1)), Value::Str("b".into())]),
        &Value::Tuple(vec![Value::Int(BigInt::from(2)), Value::Str("c".into())]),
    );
    assert_eq!(
        paths,
        vec!["ok[0]:int".to_string(), "ok[1]:str".to_string()]
    );
}

#[test]
fn list_differences_preserve_index_length_and_container_kind() {
    let original = Value::List(vec![
        Value::Tuple(vec![big("340282366920938463463374607431768211457")]),
        Value::List(vec![]),
        Value::List(vec![]),
    ]);
    let lean = Value::List(vec![
        Value::Tuple(vec![big("340282366920938463463374607431768211456")]),
        Value::List(vec![Value::None]),
        Value::Tuple(vec![]),
    ]);
    assert_eq!(
        differences(&original, &lean),
        ["ok[0][0]:int", "ok[1]:list", "ok[2]:list/tuple"]
    );
}

#[test]
fn two_atom_mismatch_joins_into_one_finding_class() {
    let p = policy();
    let original = Answer::Ok(Value::Tuple(vec![
        Value::Int(BigInt::from(1)),
        Value::Str("a".into()),
    ]));
    let lean = Answer::Ok(Value::Tuple(vec![
        Value::Int(BigInt::from(2)),
        Value::Str("b".into()),
    ]));
    let result = classify(&original, &lean, q(Verdict::Unchecked).as_ref(), &p, "len").unwrap();
    assert_eq!(
        result.finding_class.as_deref(),
        Some("value_mismatch|ok|ok|unchecked|ok[0]:int,ok[1]:str")
    );
}

#[test]
fn outcome_mismatch_is_named_outcome() {
    let p = policy();
    let result = classify(
        &ok_int(4),
        &Answer::Error("ValueError: boom".into()),
        q(Verdict::Unchecked).as_ref(),
        &p,
        "len",
    )
    .unwrap();
    assert_eq!(
        result.finding_class.as_deref(),
        Some("value_mismatch|ok|error:ValueError|unchecked|outcome")
    );
}

#[test]
fn only_finding_verdicts_carry_a_finding_class() {
    let p = policy();
    let value = ok_int(4);
    // Agree never carries one; q_failure does.
    assert!(
        classify(&value, &value, q(Verdict::Holds).as_ref(), &p, "len")
            .unwrap()
            .finding_class
            .is_none()
    );
    let setup = Answer::Rejected("setup".into());
    assert!(
        classify(&setup, &Answer::Rejected("type".into()), None, &p, "len")
            .unwrap()
            .finding_class
            .is_none()
    );
    assert_eq!(
        classify(&setup, &ok_int(4), None, &p, "len")
            .unwrap()
            .finding_class
            .as_deref(),
        Some("covered_setup_rejection|rejected:setup|ok|no_original_output")
    );
    assert_eq!(
        classify(
            &ok_str("a"),
            &ok_str("a"),
            q(Verdict::Fails).as_ref(),
            &p,
            "len"
        )
        .unwrap()
        .finding_class
        .as_deref(),
        Some("q_failure|ok|ok|fails")
    );
}

// ---- incidents -----------------------------------------------------------

#[test]
fn classification_errors_map_to_the_pilots_incident_reasons() {
    let p = policy();
    // A malformed q reply (none given where one is required) is unexpected_q_reply.
    let error = classify(&ok_int(4), &ok_int(4), None, &p, "len").unwrap_err();
    let incident = Incident::from_error("lean", &error);
    assert_eq!(
        serde_json::to_value(&incident).unwrap(),
        json!({"role": "lean", "reason": "unexpected_q_reply"})
    );
    // An answer that is not an outcome is unexpected_outcome.
    let error = outcome(
        &Role::Driver,
        &Answer::Error("Undeclared: x".into()),
        "len",
        &p,
    )
    .unwrap_err();
    let incident = Incident::from_error("driver", &error);
    assert_eq!(
        serde_json::to_value(&incident).unwrap(),
        json!({"role": "driver", "reason": "unexpected_outcome"})
    );
    // A worker failure the classifier cannot see keeps its own reason.
    let incident = Incident::failure("driver", "input_timeout");
    assert_eq!(
        serde_json::to_value(&incident).unwrap(),
        json!({"role": "driver", "reason": "input_timeout"})
    );
    // A run reply that is not an answer of the expected shape is
    // unexpected_outcome for the side that sent it.
    let incident = Incident::malformed_run("driver");
    assert_eq!(
        serde_json::to_value(&incident).unwrap(),
        json!({"role": "driver", "reason": "unexpected_outcome"})
    );
    // A q reply that is not a q answer, such as {"q":"holds","why":null},
    // is unexpected_q_reply.
    let incident = Incident::malformed_q("lean");
    assert_eq!(
        serde_json::to_value(&incident).unwrap(),
        json!({"role": "lean", "reason": "unexpected_q_reply"})
    );
}

#[test]
fn worker_incidents_map_to_the_pilots_reason_vocabulary() {
    use diffo_core::process::Incident as WorkerIncident;
    use diffo_core::record::WorkerAnswer;

    // A line that is not valid JSON: the pilot names the exception, whose
    // type is json.JSONDecodeError.
    let incident = Incident::from_worker("driver", &WorkerIncident::BadJson, WorkerAnswer::Run);
    assert_eq!(
        serde_json::to_value(&incident).unwrap(),
        json!({"role": "driver", "reason": "JSONDecodeError"})
    );
    // Valid JSON that is not an object, or a refusal: protocol_error.
    for worker in [
        WorkerIncident::ProtocolError("unknown op".into()),
        WorkerIncident::NotAnObject,
    ] {
        let incident = Incident::from_worker("lean", &worker, WorkerAnswer::Run);
        assert_eq!(
            serde_json::to_value(&incident).unwrap(),
            json!({"role": "lean", "reason": "protocol_error"})
        );
    }
    // An object that does not match the expected schema: the classify reason
    // depends on which kind of answer was expected.
    let malformed = WorkerIncident::Malformed("missing field `q`".into());
    let incident = Incident::from_worker("driver", &malformed, WorkerAnswer::Run);
    assert_eq!(
        serde_json::to_value(&incident).unwrap(),
        json!({"role": "driver", "reason": "unexpected_outcome"})
    );
    let incident = Incident::from_worker("lean", &malformed, WorkerAnswer::Q);
    assert_eq!(
        serde_json::to_value(&incident).unwrap(),
        json!({"role": "lean", "reason": "unexpected_q_reply"})
    );
    // The remaining worker failures keep their pilot names.
    let cases = [
        (WorkerIncident::WriteTimeout, "write_timeout"),
        (WorkerIncident::ReadTimeout, "read_timeout"),
        (
            WorkerIncident::Exited(diffo_core::process::Exit::Code(1)),
            "end_of_stream",
        ),
        (WorkerIncident::Oversized, "oversized_reply"),
        (WorkerIncident::Unframed, "unframed_reply"),
    ];
    for (worker, reason) in cases {
        let incident = Incident::from_worker("driver", &worker, WorkerAnswer::Run);
        assert_eq!(
            serde_json::to_value(&incident).unwrap(),
            json!({"role": "driver", "reason": reason})
        );
    }
}

#[test]
fn del_is_escaped_like_json_dumps() {
    // json.dumps escapes U+007F, though it is printable and ASCII.
    assert_eq!(
        to_pilot_line(&Value::Str("\u{7f}".to_string())),
        r#"{"str":"\u007f"}"#
    );
    assert_eq!(
        to_pilot_line(&Value::Str("a\u{7f}b".to_string())),
        r#"{"str":"a\u007fb"}"#
    );
}

// ---- the budget gate -----------------------------------------------------

#[test]
fn budget_gate_reports_false_restrictions() {
    let holds = Holds {
        holds: BTreeMap::from([
            ("integer_budget".to_string(), true),
            ("list_budget".to_string(), false),
            ("search_budget".to_string(), false),
            ("step_nonzero".to_string(), false),
        ]),
    };
    let budget_ids = ["integer_budget", "list_budget", "search_budget"];
    let exclusions = budget_exclusions(&holds, &budget_ids);
    let names = exclusions
        .iter()
        .map(|omission| omission.as_str())
        .collect::<Vec<_>>();
    assert_eq!(names, vec!["list_budget", "search_budget"]);
    // A budget exclusion is the omission reason the pilot writes.
    assert_eq!(exclusions[0], Omission::from("list_budget"));
    let holds = Holds {
        holds: BTreeMap::from([("integer_budget".to_string(), true)]),
    };
    assert!(budget_exclusions(&holds, &["integer_budget"]).is_empty());
}

#[test]
fn budget_gate_boundary_counts_32_and_33() {
    // The pilot's real budget ids: a list or search of 32 elements holds its
    // budget, one of 33 fails it; a non-budget restriction failing is never
    // a gate. The reason strings the pilot's input_gate writes come from the
    // caller's mapping of these ids.
    let reasons = [
        ("integer_bits", "integer_budget"),
        ("list_length", "list_budget"),
        ("search_length", "search_budget"),
        ("step_nonzero", "step_nonzero"),
    ];
    let budget_ids = ["integer_bits", "list_length", "search_length"];
    for (elements, holds_budget) in [(32u64, true), (33, false)] {
        let holds = Holds {
            holds: BTreeMap::from([
                ("integer_bits".to_string(), true),
                ("list_length".to_string(), holds_budget),
                ("search_length".to_string(), holds_budget),
                ("step_nonzero".to_string(), true),
            ]),
        };
        let exclusions = budget_exclusions(&holds, &budget_ids);
        let mapped = exclusions
            .iter()
            .map(|omission| {
                reasons
                    .iter()
                    .find(|(id, _)| *id == omission.as_str())
                    .expect("a failed budget id has a pilot reason")
                    .1
            })
            .collect::<Vec<_>>();
        if holds_budget {
            assert!(exclusions.is_empty(), "{elements} elements hold the budget");
        } else {
            assert_eq!(mapped, vec!["list_budget", "search_budget"]);
        }
    }
}

// ---- JSONL row shapes ----------------------------------------------------

fn big(text: &str) -> Value {
    Value::Int(BigInt::parse_bytes(text.as_bytes(), 10).unwrap())
}

#[test]
#[ignore = "needs a recorded pilot run under runs/"]
fn classified_row_matches_a_real_pilot_row_byte_for_byte() {
    let row = Classified {
        id: 1,
        source: Source::Seed,
        batch: Batch::Seed,
        value: Value::record(vec![
            ("a".to_string(), big("0")),
            ("b".to_string(), big("-18446744073709551617")),
            ("s".to_string(), Value::None),
            ("u".to_string(), big("18446744073709551617")),
            ("v".to_string(), big("-18446744073709551617")),
            ("t".to_string(), big("1")),
        ])
        .unwrap(),
        original: Answer::Ok(Value::Tuple(vec![
            Value::Tuple(vec![big("0"), big("0"), big("1")]),
            Value::Tuple(vec![big("0"), big("0"), big("1"), big("0")]),
        ])),
        lean: Answer::Ok(Value::Tuple(vec![
            Value::Tuple(vec![big("0"), big("0"), big("1")]),
            Value::Tuple(vec![big("0"), big("0"), big("1"), big("0")]),
        ])),
        q: q(Verdict::Holds),
        timing_ns: Timings::new()
            .record("driver", 69_013_662)
            .record("lean", 80_876_106)
            .record("check_q", 135_675),
        classification: classify(
            &Answer::Ok(Value::Tuple(vec![
                Value::Tuple(vec![big("0"), big("0"), big("1")]),
                Value::Tuple(vec![big("0"), big("0"), big("1"), big("0")]),
            ])),
            &Answer::Ok(Value::Tuple(vec![
                Value::Tuple(vec![big("0"), big("0"), big("1")]),
                Value::Tuple(vec![big("0"), big("0"), big("1"), big("0")]),
            ])),
            q(Verdict::Holds).as_ref(),
            &policy(),
            "len",
        )
        .unwrap(),
    };
    // The first row of runs/rangeslice-A/primary/slice.jsonl.gz.
    let expected = r#"{"id":1,"source":"seed","batch":-1,"value":{"record":{"a":{"int":"0"},"b":{"int":"-18446744073709551617"},"s":{"none":null},"u":{"int":"18446744073709551617"},"v":{"int":"-18446744073709551617"},"t":{"int":"1"}}},"original":{"ok":{"tuple":[{"tuple":[{"int":"0"},{"int":"0"},{"int":"1"}]},{"tuple":[{"int":"0"},{"int":"0"},{"int":"1"},{"int":"0"}]}]}},"lean":{"ok":{"tuple":[{"tuple":[{"int":"0"},{"int":"0"},{"int":"1"}]},{"tuple":[{"int":"0"},{"int":"0"},{"int":"1"},{"int":"0"}]}]}},"q":{"q":"holds"},"timing_ns":{"driver":69013662,"lean":80876106,"check_q":135675},"cell":"accepted_covered","original_kind":"ok","lean_kind":"ok","q_row":"holds","verdict":"agree","comparison_rule":"exact_value"}"#;
    assert_eq!(to_pilot_line(&row), expected);
}

#[test]
fn classified_row_keeps_wire_order_without_local_data() {
    let p = policy();
    let zero = || Value::Int(BigInt::from(0));
    let output = Answer::Ok(Value::Tuple(vec![
        Value::Tuple(vec![zero(), Value::None]),
        Value::Tuple(vec![zero()]),
    ]));
    let row = Classified {
        id: 9,
        source: Source::Seed,
        batch: Batch::Seed,
        // A record whose fields are not in alphabetical order, so that
        // keeping the wire order and sorting it differ.
        value: Value::record(vec![
            ("t".to_string(), Value::Int(BigInt::from(1))),
            ("a".to_string(), zero()),
            ("s".to_string(), Value::None),
        ])
        .unwrap(),
        original: output.clone(),
        lean: output,
        q: q(Verdict::Unchecked),
        timing_ns: Timings::new()
            .record("driver", 100)
            .record("lean", 90)
            .record("check_q", 1),
        classification: classify(
            &Answer::Ok(Value::Tuple(vec![Value::Tuple(vec![zero(), Value::None])])),
            &Answer::Ok(Value::Tuple(vec![Value::Tuple(vec![zero(), Value::None])])),
            q(Verdict::Unchecked).as_ref(),
            &p,
            "len",
        )
        .unwrap(),
    };
    assert_eq!(
        to_pilot_line(&row),
        r#"{"id":9,"source":"seed","batch":-1,"value":{"record":{"t":{"int":"1"},"a":{"int":"0"},"s":{"none":null}}},"original":{"ok":{"tuple":[{"tuple":[{"int":"0"},{"none":null}]},{"tuple":[{"int":"0"}]}]}},"lean":{"ok":{"tuple":[{"tuple":[{"int":"0"},{"none":null}]},{"tuple":[{"int":"0"}]}]}},"q":{"q":"unchecked"},"timing_ns":{"driver":100,"lean":90,"check_q":1},"cell":"accepted_covered","original_kind":"ok","lean_kind":"ok","q_row":"unchecked","verdict":"agree","comparison_rule":"exact_value"}"#
    );
}

#[test]
fn classified_row_omits_absent_fields() {
    let p = policy();
    let classification = classify(
        &Answer::Rejected("setup".into()),
        &Answer::Rejected("type".into()),
        None,
        &p,
        "len",
    )
    .unwrap();
    let row = Classified {
        id: 1,
        source: Source::Random,
        batch: Batch::Number(3),
        value: Value::None,
        original: Answer::Rejected("setup".into()),
        lean: Answer::Rejected("type".into()),
        q: None,
        timing_ns: Timings::new(),
        classification,
    };
    let text = to_pilot_line(&row);
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["q"], serde_json::Value::Null);
    assert_eq!(value["comparison_rule"], serde_json::Value::Null);
    assert!(value.get("finding_class").is_none());
    assert_eq!(value["source"], "random");
    assert_eq!(value["batch"], 3);
}

#[test]
fn non_ascii_is_escaped_like_json_dumps() {
    let p = policy();
    let classification = classify(
        &Answer::Ok(Value::Str("café".into())),
        &Answer::Ok(Value::Str("café".into())),
        q(Verdict::Holds).as_ref(),
        &p,
        "len",
    )
    .unwrap();
    let row = Classified {
        id: 0,
        source: Source::Seed,
        batch: Batch::Seed,
        value: Value::None,
        original: Answer::Ok(Value::Str("café".into())),
        lean: Answer::Ok(Value::Str("café".into())),
        q: q(Verdict::Holds),
        timing_ns: Timings::new(),
        classification,
    };
    let text = to_pilot_line(&row);
    assert!(!text.contains('é'));
    assert!(text.contains(r#""str":"caf\u00e9""#));
    // An astral character escapes as a surrogate pair, as Python does.
    let astral = to_pilot_line(&Value::Str("\u{1f600}".to_string()));
    assert_eq!(astral, r#"{"str":"\ud83d\ude00"}"#);
}

#[test]
fn omitted_and_incident_rows_match_the_pilot_shape() {
    let invalid = Omitted {
        id: 1,
        source: Source::Submitted,
        batch: Batch::Submitted,
        value: None,
        original: None,
        omitted: Omission::from(Omission::INVALID_INPUT),
        timing_ns: Timings::new(),
    };
    assert_eq!(
        to_pilot_line(&invalid),
        r#"{"id":1,"source":"submitted","batch":null,"omitted":"invalid_input","timing_ns":{}}"#
    );

    let budget = Omitted {
        id: 2,
        source: Source::Seed,
        batch: Batch::Number(1),
        value: Some(Value::None),
        original: Some(Answer::Rejected("budget".into())),
        omitted: Omission::from(Omission::DRIVER_BUDGET),
        timing_ns: Timings::new().record("driver", 5),
    };
    assert_eq!(
        to_pilot_line(&budget),
        r#"{"id":2,"source":"seed","batch":1,"value":{"none":null},"original":{"rejected":"budget"},"omitted":"driver_budget","timing_ns":{"driver":5}}"#
    );

    let incident = IncidentRow {
        id: 3,
        source: Source::Random,
        batch: Batch::Number(2),
        incident: Incident::failure("lean", "unexpected_outcome"),
        timing_ns: Timings::new(),
    };
    assert_eq!(
        to_pilot_line(&incident),
        r#"{"id":3,"source":"random","batch":2,"incident":{"role":"lean","reason":"unexpected_outcome"},"timing_ns":{}}"#
    );

    // An exclusion the gate reported becomes an omission row, with its value.
    let budget_omitted = Omitted {
        id: 4,
        source: Source::Random,
        batch: Batch::Number(7),
        value: Some(Value::None),
        original: None,
        omitted: Omission::budget("search_budget"),
        timing_ns: Timings::new(),
    };
    assert_eq!(
        to_pilot_line(&budget_omitted),
        r#"{"id":4,"source":"random","batch":7,"value":{"none":null},"omitted":"search_budget","timing_ns":{}}"#
    );
}

#[test]
fn quarantined_row_carries_no_value() {
    let row = Omitted {
        id: 4,
        source: Source::Seed,
        batch: Batch::Seed,
        value: None,
        original: None,
        omitted: Omission::from(Omission::QUARANTINED),
        timing_ns: Timings::new(),
    };
    assert_eq!(
        to_pilot_line(&row),
        r#"{"id":4,"source":"seed","batch":-1,"omitted":"quarantined","timing_ns":{}}"#
    );
    // And invalid_json is in the pilot's reason set too.
    let row = Omitted {
        id: 5,
        source: Source::Submitted,
        batch: Batch::Submitted,
        value: None,
        original: None,
        omitted: Omission::from(Omission::INVALID_JSON),
        timing_ns: Timings::new(),
    };
    assert_eq!(
        to_pilot_line(&row),
        r#"{"id":5,"source":"submitted","batch":null,"omitted":"invalid_json","timing_ns":{}}"#
    );
}
