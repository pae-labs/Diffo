//! One JSONL row per input, serialized deterministically across runs.
//!
//! Field order is construction order, `batch` is `-1` for seeds and absent
//! (`null`) for submitted and fuzz inputs, non-ASCII is `\uXXXX`-escaped, and
//! the timing map keeps the order its labels were recorded in.

use serde::ser::SerializeMap;
use serde::{Serialize, Serializer};

use crate::classify::{Classification, ClassifyError};
use crate::message::{Answer, QAnswer};
use crate::value::Value;

/// Where an input came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Seed,
    Random,
    Submitted,
    /// One fuzz execution whose bytes drew a value: the mutated
    /// corpus entries. The seeds the fuzzer started from are `Seed`.
    Fuzz,
}

/// Which random batch an input belonged to. The pilot writes `-1` for seeds
/// and `null` for submitted inputs, and the batch number for a random draw.
/// A fuzz row has no batch: fuzzing draws no batches, so it writes `null`
/// like a submitted input does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Batch {
    Seed,
    Submitted,
    Fuzz,
    Number(u64),
}

impl Serialize for Batch {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Batch::Seed => serializer.serialize_i64(-1),
            Batch::Submitted | Batch::Fuzz => serializer.serialize_none(),
            Batch::Number(n) => serializer.serialize_u64(*n),
        }
    }
}

/// Worker timings, in the order their labels were recorded. The pilot's JSON
/// objects keep construction order, so a sorted map would not diff cleanly.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Timings(Vec<(String, u64)>);

impl Timings {
    pub fn new() -> Self {
        Self(Vec::new())
    }

    /// Records how long one call took, once per label, in call order.
    pub fn record(mut self, label: &str, nanoseconds: u64) -> Self {
        self.0.push((label.to_string(), nanoseconds));
        self
    }
}

impl Serialize for Timings {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (label, nanoseconds) in &self.0 {
            map.serialize_entry(label, nanoseconds)?;
        }
        map.end()
    }
}

/// What the tool did with one input.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Classified {
    pub id: u64,
    pub source: Source,
    pub batch: Batch,
    pub value: Value,
    pub original: Answer,
    pub lean: Answer,
    /// The tool's normalized copy of the q answer, always written as `q` then
    /// `why` (omitted when there is none). Real adapters emit `q, why` in
    /// that order and the pilot's recorded rows use it, so this normalization
    /// never diverges from a real row on disk.
    pub q: Option<QAnswer>,
    pub timing_ns: Timings,
    #[serde(flatten)]
    pub classification: Classification,
}

/// Why an input produced no classification.
///
/// A reason is whatever the target chose to call it; the pilot's set is
/// available as constants. A budget id from [`budget_exclusions`] is itself
/// the reason, so that `integer_budget` and friends travel as the target
/// named them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Omission(String);

impl Omission {
    /// The reason as the pilot writes it.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The line was not a value in the message format at all.
    pub const INVALID_JSON: &'static str = "invalid_json";
    /// The input was not a value the unit can accept.
    pub const INVALID_INPUT: &'static str = "invalid_input";
    /// A worker failed on this input once; it is not tried again.
    pub const QUARANTINED: &'static str = "quarantined";
    /// The original hit a budget we chose; not a semantic observation.
    pub const DRIVER_BUDGET: &'static str = "driver_budget";
    /// The input breaks a documented precondition that the original's
    /// driver checks; it is counted, not compared.
    pub const DRIVER_PRECONDITION: &'static str = "driver_precondition";

    /// The omission an original's refusal stands for, if it is one.
    pub fn of_driver(answer: &Answer) -> Option<&'static str> {
        match answer {
            Answer::Rejected(reason) if reason == "budget" => Some(Self::DRIVER_BUDGET),
            Answer::Rejected(reason) if reason == "precondition" => Some(Self::DRIVER_PRECONDITION),
            _ => None,
        }
    }

    /// The reason a budget exclusion names, such as `search_budget`.
    pub fn budget(id: &str) -> Self {
        Self(id.to_string())
    }
}

impl From<&'static str> for Omission {
    fn from(reason: &'static str) -> Self {
        Self(reason.to_string())
    }
}

/// An input that was skipped, with the reason. The value is present unless
/// nothing was received or retained (`invalid_input`, `invalid_json`,
/// `quarantined`), and `original` only when the original answered
/// (`driver_budget`, `driver_precondition`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Omitted {
    pub id: u64,
    pub source: Source,
    pub batch: Batch,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub original: Option<Answer>,
    pub omitted: Omission,
    pub timing_ns: Timings,
}

/// A worker failed to deliver one complete reply; not a semantic result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct IncidentRow {
    pub id: u64,
    pub source: Source,
    pub batch: Batch,
    pub incident: Incident,
    pub timing_ns: Timings,
}

/// Who failed, and why. Built only from a real failure reason: a
/// classification error, or a worker failing to deliver a reply.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Incident {
    role: String,
    reason: String,
}

impl Incident {
    /// The role as the pilot names it: the side that failed.
    pub fn role(&self) -> &str {
        &self.role
    }

    /// The reason as the pilot names it.
    pub fn reason(&self) -> &str {
        &self.reason
    }

    /// The incident a classification error is: an answer that was not an
    /// outcome, or a q reply that was not a q answer.
    pub fn from_error(role: &str, error: &ClassifyError) -> Self {
        Self {
            role: role.to_string(),
            reason: reason_of(error).to_string(),
        }
    }

    /// A worker failure the classifier cannot see, such as a timeout.
    pub fn failure(role: &str, reason: &str) -> Self {
        Self {
            role: role.to_string(),
            reason: reason.to_string(),
        }
    }

    /// A run reply that decoded but is not an answer of the expected shape;
    /// an incident on the side that sent it. The decode failure itself is not
    /// retained, exactly as the pilot does not retain it.
    pub fn malformed_run(role: &str) -> Self {
        Self::failure(role, "unexpected_outcome")
    }

    /// A check_q reply that decoded but is not a q answer, such as
    /// `{"q":"holds","why":null}`.
    pub fn malformed_q(role: &str) -> Self {
        Self::failure(role, "unexpected_q_reply")
    }

    /// A worker failure, named as the pilot names it. The reason depends on
    /// which kind of answer the worker was expected to give: a schema
    /// mismatch is `unexpected_outcome` for a run or generator answer,
    /// `unexpected_q_reply` for a q answer.
    pub fn from_worker(
        role: &str,
        incident: &crate::process::Incident,
        kind: WorkerAnswer,
    ) -> Self {
        use crate::process::Incident as Worker;
        let reason = match incident {
            Worker::BadJson => "JSONDecodeError",
            Worker::NotAnObject | Worker::ProtocolError(_) => "protocol_error",
            Worker::Malformed(_) => match kind {
                WorkerAnswer::Run => "unexpected_outcome",
                WorkerAnswer::Q => "unexpected_q_reply",
            },
            Worker::WriteTimeout => "write_timeout",
            Worker::ReadTimeout => "read_timeout",
            Worker::Exited(_) | Worker::Closed => "end_of_stream",
            Worker::Oversized => "oversized_reply",
            Worker::Unframed => "unframed_reply",
            // The pilot's except clause names OSError, ValueError and
            // RecursionError by type; a pipe error is the OSError case, and
            // a JSONDecodeError name wins because json.loads raises it.
            Worker::Unsolicited => "unsolicited",
            Worker::Io(_) => "OSError",
        };
        Self::failure(role, reason)
    }
}

/// Which kind of answer a worker was expected to give.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkerAnswer {
    /// A `run`, `seeds`, `generate`, `check` or `describe` answer.
    Run,
    /// A `check_q` answer.
    Q,
}

/// The pilot's incident reason for a classification error.
pub fn reason_of(error: &ClassifyError) -> &'static str {
    match error {
        ClassifyError::UnexpectedAnswer { .. } => "unexpected_outcome",
        ClassifyError::UnexpectedQReply => "unexpected_q_reply",
        // The other two are caller mistakes, not worker incidents; the pilot
        // raises them as plain errors, and an incident row is not built.
        ClassifyError::Omitted | ClassifyError::QOutsideAcceptedCell => {
            unreachable!("a caller error is not an incident")
        }
    }
}

/// Which of the budget-kind restrictions failed to hold of a value.
///
/// A budget is a limit on inputs we chose, so a failed one omits the input;
/// restrictions of any other kind are preconditions of the theorem and are
/// not gates. Target-agnostic: the caller supplies the budget ids, and the
/// returned ids are the failed budgets themselves — the reason string written
/// to the row is the caller's mapping (for example mapping
/// `search_length` to `search_budget` and `list_length` to `list_budget`).
pub fn budget_exclusions(holds: &crate::message::Holds, budget_ids: &[&str]) -> Vec<Omission> {
    budget_ids
        .iter()
        .filter(|id| holds.holds.get(**id) == Some(&false))
        .map(|id| Omission::budget(id))
        .collect()
}

/// Encodes one JSONL row the way the pilot writes it: compact, and with
/// every non-ASCII character `\uXXXX`-escaped, as `json.dumps` does.
pub fn to_pilot_line<T: Serialize>(row: &T) -> String {
    let mut buffer = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(&mut buffer, AsciiEscaping);
    serde::Serialize::serialize(row, &mut serializer)
        .expect("a row has no maps with non-string keys");
    String::from_utf8(buffer).expect("JSON output is UTF-8")
}

/// `serde_json`'s compact formatter, with `json.dumps`'s ASCII escaping.
struct AsciiEscaping;

impl serde_json::ser::Formatter for AsciiEscaping {
    // Text the serializer hands over is already free of quotes and control
    // characters; only non-ASCII needs escaping here.
    fn write_string_fragment<W: ?Sized + std::io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> std::io::Result<()> {
        for character in fragment.chars() {
            let code = character as u32;
            // json.dumps escapes DEL too, though it is printable ASCII.
            if code < 0x80 && code != 0x7f {
                std::io::Write::write_all(writer, &[code as u8])?;
            } else if code <= 0xffff {
                write!(writer, "\\u{:04x}", code)?;
            } else {
                let offset = code - 0x1_0000;
                write!(writer, "\\u{:04x}", 0xd800 + (offset >> 10))?;
                write!(writer, "\\u{:04x}", 0xdc00 + (offset & 0x3ff))?;
            }
        }
        Ok(())
    }
}
