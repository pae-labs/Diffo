//! The four-case acceptance table: whether an input was accepted, whether the
//! Lean side covered it, and what each disagreement means for the theorem.

use serde::Serialize;

use crate::config::{Policy, is_identifier};
use crate::message::{Answer, QAnswer, Verdict as QVerdict};
use crate::value::Value;

/// Which side of the comparison an answer or incident belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Driver,
    Lean,
}

/// Why a side did not take an input.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rejection {
    Setup,
    Budget,
    Type,
    Precondition,
}

impl Rejection {
    fn name(self) -> &'static str {
        match self {
            Rejection::Setup => "setup",
            Rejection::Budget => "budget",
            Rejection::Type => "type",
            Rejection::Precondition => "precondition",
        }
    }
}

/// What a side did with an input, as the pilot spells it: `ok`,
/// `error:ValueError`, `rejected:setup`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OutcomeKind {
    Ok,
    Error(String),
    Rejected(Rejection),
}

impl OutcomeKind {
    fn kind(&self) -> String {
        match self {
            OutcomeKind::Ok => "ok".to_string(),
            OutcomeKind::Error(name) => format!("error:{name}"),
            OutcomeKind::Rejected(reason) => format!("rejected:{}", reason.name()),
        }
    }
}

impl std::fmt::Display for OutcomeKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.kind())
    }
}

impl Serialize for OutcomeKind {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.kind())
    }
}

/// Which cell of the four-case table an input lands in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    AcceptedCovered,
    AcceptedExcluded,
    RejectedCovered,
    RejectedExcluded,
}

impl Cell {
    /// Whether the original took the input.
    fn accepted(self) -> bool {
        matches!(self, Cell::AcceptedCovered | Cell::AcceptedExcluded)
    }

    /// Whether the Lean side took the input.
    fn covered(self) -> bool {
        matches!(self, Cell::AcceptedCovered | Cell::RejectedCovered)
    }
}

impl std::fmt::Display for Cell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Cell::AcceptedCovered => "accepted_covered",
            Cell::AcceptedExcluded => "accepted_excluded",
            Cell::RejectedCovered => "rejected_covered",
            Cell::RejectedExcluded => "rejected_excluded",
        })
    }
}

impl Serialize for Cell {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// What part 2 says about the original under Q, or why it says nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QRow {
    Holds,
    Fails,
    Unchecked,
    Excluded,
    NoOriginalOutput,
}

impl std::fmt::Display for QRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            QRow::Holds => "holds",
            QRow::Fails => "fails",
            QRow::Unchecked => "unchecked",
            QRow::Excluded => "excluded",
            QRow::NoOriginalOutput => "no_original_output",
        })
    }
}

impl Serialize for QRow {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// Part 2's row for an input: the actual Q verdict where Q was checked, and a
/// reason it was not, elsewhere.
///
/// A q answer is only valid in the accepted, covered cell, and it is required
/// there; passing one anywhere else is an error, as is omitting it in the
/// covered cell.
pub fn q_row(cell: Cell, q: Option<&QAnswer>) -> Result<QRow, ClassifyError> {
    if cell.accepted() && cell.covered() {
        let Some(q) = q else {
            return Err(ClassifyError::UnexpectedQReply);
        };
        Ok(match q.q {
            QVerdict::Holds => QRow::Holds,
            QVerdict::Fails => QRow::Fails,
            QVerdict::Unchecked => QRow::Unchecked,
        })
    } else if q.is_some() {
        Err(ClassifyError::QOutsideAcceptedCell)
    } else if cell.accepted() {
        Ok(QRow::Excluded)
    } else {
        Ok(QRow::NoOriginalOutput)
    }
}

/// How the two sides' answers were compared.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ComparisonRule {
    ExactError,
    ExactValue,
}

impl std::fmt::Display for ComparisonRule {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            ComparisonRule::ExactError => "exact_error",
            ComparisonRule::ExactValue => "exact_value",
        })
    }
}

impl Serialize for ComparisonRule {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

/// What a classification says about the theorem under test.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Agree,
    QFailure,
    ValueMismatch,
    SpecExcludesInput,
    CoveredSetupRejection,
    BothReject,
}

impl Verdict {
    fn name(self) -> &'static str {
        match self {
            Verdict::Agree => "agree",
            Verdict::QFailure => "q_failure",
            Verdict::ValueMismatch => "value_mismatch",
            Verdict::SpecExcludesInput => "spec_excludes_input",
            Verdict::CoveredSetupRejection => "covered_setup_rejection",
            Verdict::BothReject => "both_reject",
        }
    }

    /// The four verdicts that name a finding.
    fn is_finding(self) -> bool {
        matches!(
            self,
            Verdict::SpecExcludesInput
                | Verdict::ValueMismatch
                | Verdict::QFailure
                | Verdict::CoveredSetupRejection
        )
    }
}

impl std::fmt::Display for Verdict {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

impl Serialize for Verdict {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.name())
    }
}

/// Why an input could not be classified. An incident is a worker failing, not
/// a result about the theorem.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClassifyError {
    /// A side answered something outside the message format's meanings.
    UnexpectedAnswer { role: Role, reason: &'static str },
    /// The Lean side's answer to `check_q` was not a q answer.
    UnexpectedQReply,
    /// The original answered `rejected:budget` or `rejected:precondition`:
    /// a limit we chose, or a documented precondition that its driver
    /// checks. Neither is compared; the caller omits such inputs first.
    Omitted,
    /// Q was answered outside the one cell where it is asked.
    QOutsideAcceptedCell,
}

impl std::fmt::Display for ClassifyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ClassifyError::UnexpectedAnswer { role, reason } => {
                write!(f, "{role:?}: {reason}")
            }
            ClassifyError::UnexpectedQReply => f.write_str("lean: unexpected_q_reply"),
            ClassifyError::Omitted => {
                f.write_str("an input the original refused at a budget or a precondition is omitted, not classified")
            }
            ClassifyError::QOutsideAcceptedCell => {
                f.write_str("Q must not be checked outside the accepted, covered cell")
            }
        }
    }
}

impl std::error::Error for ClassifyError {}

/// What a side did with an input, or why its answer is not an answer at all.
pub fn outcome(
    role: &Role,
    reply: &Answer,
    unit: &str,
    policy: &Policy,
) -> Result<OutcomeKind, ClassifyError> {
    let unexpected = || ClassifyError::UnexpectedAnswer {
        role: *role,
        reason: "unexpected_outcome",
    };
    match reply {
        Answer::Ok(value) => {
            if !is_tagged(value) {
                return Err(unexpected());
            }
            Ok(OutcomeKind::Ok)
        }
        Answer::Error(text) => {
            let Some((name, _)) = text.split_once(": ") else {
                return Err(unexpected());
            };
            if !is_identifier(name) {
                return Err(unexpected());
            }
            if matches!(role, Role::Driver) && !policy.driver_declares(unit, name) {
                return Err(unexpected());
            }
            Ok(OutcomeKind::Error(name.to_string()))
        }
        Answer::Rejected(reason) => match (role, reason.as_str()) {
            (Role::Driver, "setup") => Ok(OutcomeKind::Rejected(Rejection::Setup)),
            (Role::Driver, "budget") => Ok(OutcomeKind::Rejected(Rejection::Budget)),
            (Role::Driver, "precondition") => Ok(OutcomeKind::Rejected(Rejection::Precondition)),
            (Role::Lean, "type") => Ok(OutcomeKind::Rejected(Rejection::Type)),
            (Role::Lean, "precondition") => Ok(OutcomeKind::Rejected(Rejection::Precondition)),
            _ => Err(unexpected()),
        },
    }
}

/// Whether the value is a supported output, including every nested element.
pub(crate) fn is_tagged(value: &Value) -> bool {
    match value {
        Value::Int(_) | Value::Str(_) | Value::Bool(_) | Value::None => true,
        Value::List(items) | Value::Tuple(items) => items.iter().all(is_tagged),
        Value::Bytes(_) | Value::Float(_) | Value::Record(_) => false,
    }
}

/// The distinct observations where two values differ, as the pilot names them:
/// a path into the value, and the tags found there.
pub fn differences(left: &Value, right: &Value) -> Vec<String> {
    let mut out = Vec::new();
    walk_differences(left, right, &mut Vec::new(), &mut out);
    out
}

fn walk_differences(left: &Value, right: &Value, path: &mut Vec<usize>, out: &mut Vec<String>) {
    use std::fmt::Write;

    match (left, right) {
        (Value::List(lv), Value::List(rv)) | (Value::Tuple(lv), Value::Tuple(rv))
            if lv.len() == rv.len() =>
        {
            for (index, (a, b)) in lv.iter().zip(rv).enumerate() {
                path.push(index);
                walk_differences(a, b, path, out);
                path.pop();
            }
            return;
        }
        _ if left == right => return,
        _ => {}
    }
    let mut finding = String::from("ok");
    for index in path.iter() {
        write!(finding, "[{index}]").unwrap();
    }
    let (lt, rt) = (left.tag_name(), right.tag_name());
    finding.push(':');
    finding.push_str(lt);
    if lt != rt {
        finding.push('/');
        finding.push_str(rt);
    }
    out.push(finding);
}

/// One input's place in the acceptance table, and what it bears on.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Classification {
    pub cell: Cell,
    pub original_kind: OutcomeKind,
    pub lean_kind: OutcomeKind,
    pub q_row: QRow,
    pub verdict: Verdict,
    pub comparison_rule: Option<ComparisonRule>,
    /// `verdict|original_kind|lean_kind|q_row[|mismatch]` for findings only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub finding_class: Option<String>,
}

/// Classify two run answers and the actual `check_q` answer, if there was one.
///
/// An original `rejected:budget` or `rejected:precondition` must be omitted by
/// the caller before this is called; neither input is compared.
pub fn classify(
    original: &Answer,
    lean: &Answer,
    q: Option<&QAnswer>,
    policy: &Policy,
    unit: &str,
) -> Result<Classification, ClassifyError> {
    let okind = outcome(&Role::Driver, original, unit, policy)?;
    let lkind = outcome(&Role::Lean, lean, unit, policy)?;
    if matches!(
        okind,
        OutcomeKind::Rejected(Rejection::Budget | Rejection::Precondition)
    ) {
        return Err(ClassifyError::Omitted);
    }
    let accepted = !matches!(original, Answer::Rejected(_));
    let covered = !matches!(lean, Answer::Rejected(_));
    let cell = if accepted {
        if covered {
            Cell::AcceptedCovered
        } else {
            Cell::AcceptedExcluded
        }
    } else if covered {
        Cell::RejectedCovered
    } else {
        Cell::RejectedExcluded
    };

    let (verdict, comparison_rule, mismatch);
    let row = q_row(cell, q)?;
    if cell == Cell::AcceptedCovered {
        // A strictly decoded `QAnswer` already carries exactly `q` and an
        // optional `why`; here it only has to exist.
        let q_answer = q.expect("q_row required a q answer in the covered cell");
        if original == lean {
            comparison_rule = Some(if matches!(original, Answer::Error(_)) {
                ComparisonRule::ExactError
            } else {
                ComparisonRule::ExactValue
            });
            verdict = if q_answer.q == QVerdict::Fails {
                Verdict::QFailure
            } else {
                Verdict::Agree
            };
            mismatch = None;
        } else {
            verdict = Verdict::ValueMismatch;
            comparison_rule = None;
            mismatch = Some(
                if let (Answer::Ok(left), Answer::Ok(right)) = (original, lean) {
                    differences(left, right).join(",")
                } else {
                    "outcome".to_string()
                },
            );
        }
    } else {
        comparison_rule = None;
        mismatch = None;
        verdict = if accepted {
            Verdict::SpecExcludesInput
        } else if covered {
            Verdict::CoveredSetupRejection
        } else {
            Verdict::BothReject
        };
    }

    let finding_class = if verdict.is_finding() {
        let mut parts = vec![
            verdict.name().to_string(),
            okind.kind(),
            lkind.kind(),
            row.to_string(),
        ];
        if let Some(mismatch) = mismatch {
            parts.push(mismatch);
        }
        Some(parts.join("|"))
    } else {
        None
    };

    Ok(Classification {
        cell,
        original_kind: okind,
        lean_kind: lkind,
        q_row: row,
        verdict,
        comparison_rule,
        finding_class,
    })
}
