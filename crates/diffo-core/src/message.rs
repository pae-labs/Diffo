//! Requests the tool sends and the answers it accepts, one JSON object per line.
//!
//! The shapes match the worker protocol (`targets/pyform-range/gen/protocol.py`
//! and `diffo_hypothesis`). Answers are decoded strictly: an
//! object with a field the tool does not know is not an answer. Whether an
//! answer is one the policy allows, for example which errors a unit declares,
//! is decided where results are classified, not here.

use std::collections::BTreeMap;

use serde::{Deserialize, Deserializer, Serialize};

use crate::value::Value;

/// What the tool asks of a side. Only the Lean side answers `check_q`.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request<'a> {
    Run {
        theorem: &'a str,
        value: &'a Value,
    },
    /// Asks whether the theorem's conclusion holds of the original's answer.
    /// `output` is that whole answer, so that an error can be a result.
    CheckQ {
        theorem: &'a str,
        value: &'a Value,
        output: &'a Answer,
    },
}

/// A side's answer to `run`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Ok(Value),
    /// An error the side models as a result, such as `ValueError: ...`.
    Error(String),
    /// The side did not take the input. The text says why: for Lean, `type`
    /// or `precondition`; for the original's driver, `setup`, `budget` or
    /// `precondition`.
    Rejected(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Holds,
    Fails,
    Unchecked,
}

/// The Lean side's answer to `check_q`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QAnswer {
    pub q: Verdict,
    #[serde(
        default,
        deserialize_with = "present",
        skip_serializing_if = "Option::is_none"
    )]
    pub why: Option<String>,
}

/// The `fuzz` request's bytes: lowercase hexadecimal, two digits per byte,
/// the encoding `diffo_hypothesis.protocol` reads back with `bytes.fromhex`.
fn hex_lower<S: serde::Serializer>(data: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    let mut hex = String::with_capacity(data.len() * 2);
    for byte in data {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    serializer.serialize_str(&hex)
}

/// Whether a `protocol_error` text is the generator's defined no-sample
/// refusal for `unit` — the one answer `diffo_hypothesis` gives when the
/// fuzzer's bytes draw no value (`diffo_hypothesis.generator.
/// fuzz_one_input` returns `None` on a Hypothesis overrun or a failed
/// restriction filter, and `diffo_hypothesis.protocol.handle_request`
/// answers it with `ProtocolError(f"no sample for {unit} in
/// {len(data) // 2} bytes")`). Exactly this shape — and no other
/// `protocol_error`, an unknown op or a broken worker's — is the expected
/// outcome `Worker::request_refusing` tolerates.
pub fn is_overrun_refusal(unit: &str, text: &str) -> bool {
    let Some(rest) = text.strip_prefix("no sample for ") else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(unit) else {
        return false;
    };
    let Some(rest) = rest.strip_prefix(" in ") else {
        return false;
    };
    let Some(rest) = rest.strip_suffix(" bytes") else {
        return false;
    };
    !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit())
}

/// What the tool asks of a generator. A generator names units by the short
/// names of `diffo.toml`, not by theorem.
#[derive(Clone, Copy, Debug, Serialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum GeneratorRequest<'a> {
    Describe {
        unit: &'a str,
    },
    /// The fixed boundary values, which are not random draws.
    Seeds {
        unit: &'a str,
    },
    Generate {
        unit: &'a str,
        seed: u64,
        count: usize,
    },
    /// Which restrictions hold of a value. Used while shrinking.
    Check {
        unit: &'a str,
        value: &'a Value,
    },
    /// Asks for one input that breaks exactly the named restriction and
    /// meets every other restriction the generator declares for the unit —
    /// the witness vocabulary of `check-restrictions`. The reply is
    /// [`Samples`] with exactly one sample.
    /// Whether the original really enforces the restriction is decided by
    /// running the driver on the witness, never by the generator's word.
    Violate {
        unit: &'a str,
        restriction: &'a str,
    },
    /// The fuzzer's request (`diffo-fuzz`): one corpus entry's raw bytes, from
    /// which the generator's `fuzz_one_input` draws at most one value. The
    /// bytes travel in lowercase hexadecimal. The reply is [`Sample`].
    ///
    /// A buffer can draw nothing — Hypothesis overruns it — and the
    /// generator then refuses with `{"protocol_error": ...}` while staying
    /// up: [`Worker::request_refusing`] turns that refusal into `Ok(None)`
    /// instead of an incident, because "these bytes yield no input" is an
    /// expected outcome of fuzzing, not a worker failure.
    Fuzz {
        unit: &'a str,
        #[serde(serialize_with = "hex_lower")]
        data: &'a [u8],
    },
}

/// The answer to `seeds` and `generate`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Samples {
    pub samples: Vec<Value>,
}

/// The answer to `fuzz`: the one value the generator drew from the fuzzer's
/// bytes, wire-encoded. A buffer that draws nothing is answered with a
/// `protocol_error` refusal, never with this shape.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    pub sample: Value,
}

/// The answer to `check`: each restriction's id, and whether it holds.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Holds {
    #[serde(deserialize_with = "distinct_keys")]
    pub holds: BTreeMap<String, bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RestrictionKind {
    /// The original rejects values that break it; `check-restrictions` tests that.
    Checked,
    /// The original's documentation states it, at the cited place.
    Documented,
    /// A limit on resources that we chose. It says nothing about either side.
    Budget,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Restriction {
    pub id: String,
    pub kind: RestrictionKind,
    pub source: String,
    #[serde(default, deserialize_with = "present")]
    pub quote: Option<String>,
    /// The units it applies to. Absent means the unit that was asked about.
    #[serde(default, deserialize_with = "present")]
    pub units: Option<Vec<String>>,
}

impl Restriction {
    /// Whether the restriction applies to the unit: absent `units` means
    /// the unit that was asked about.
    pub fn applies_to(&self, unit: &str) -> bool {
        self.units
            .as_ref()
            .is_none_or(|units| units.iter().any(|u| u == unit))
    }
}

/// The answer to `describe`.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Description {
    pub restrictions: Vec<Restriction>,
    /// Whatever else the generator says about itself. Recorded, not interpreted.
    #[serde(flatten)]
    pub other: BTreeMap<String, serde_json::Value>,
}

/// Why a describe reply is not a description the tool accepts. The pilot
/// names every one of these rejections `invalid_description`; the message
/// names what failed, for tests and logs.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DescribeError(pub String);

impl std::fmt::Display for DescribeError {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl Description {
    /// Decodes a describe reply as strictly as the pilot reads it: the
    /// reply's `restrictions` must be a list of objects with a string `id`
    /// and a known `kind`, and the whole reply must then decode into the
    /// typed shape. Every rejection is one [`DescribeError`]; the caller
    /// names it its own incident.
    pub fn decode(raw: &serde_json::Value) -> Result<Description, DescribeError> {
        const INVALID: &str = "invalid_description";
        let valid = raw
            .get("restrictions")
            .and_then(|list| list.as_array())
            .is_some_and(|list| {
                list.iter().all(|r| {
                    r.is_object()
                        && r.get("id").and_then(|id| id.as_str()).is_some()
                        && r.get("kind")
                            .and_then(|kind| kind.as_str())
                            .is_some_and(|kind| matches!(kind, "checked" | "documented" | "budget"))
                })
            });
        if !valid {
            return Err(DescribeError(INVALID.to_string()));
        }
        serde_json::from_value(raw.clone()).map_err(|_| DescribeError(INVALID.to_string()))
    }
}

/// An optional field that, when present, must hold a value and not `null`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

/// A map in which a repeated key is an error, not a silent overwrite.
fn distinct_keys<'de, D: Deserializer<'de>, T: Deserialize<'de>>(
    deserializer: D,
) -> Result<BTreeMap<String, T>, D::Error> {
    struct Distinct<T>(std::marker::PhantomData<T>);

    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Distinct<T> {
        type Value = BTreeMap<String, T>;

        fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
            f.write_str("an object with distinct keys")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(
            self,
            mut map: A,
        ) -> Result<Self::Value, A::Error> {
            let mut entries = BTreeMap::new();
            while let Some(key) = map.next_key::<String>()? {
                let value = map.next_value()?;
                if entries.insert(key.clone(), value).is_some() {
                    return Err(serde::de::Error::custom(format!(
                        "key {key:?} appears twice"
                    )));
                }
            }
            Ok(entries)
        }
    }

    deserializer.deserialize_map(Distinct(std::marker::PhantomData))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_rejects_a_bad_kind_and_accepts_a_good_description() {
        // A restriction whose kind the pilot does not know: one rejection,
        // the same word the campaign and the checks both record.
        let bad = serde_json::json!({
            "restrictions": [
                {"id": "x", "kind": "checkedd", "source": "objects.c:1"}
            ]
        });
        assert_eq!(
            Description::decode(&bad),
            Err(DescribeError("invalid_description".into()))
        );
        // A missing id, and a non-list restrictions entry, reject too.
        let no_id = serde_json::json!({"restrictions": [{"kind": "checked"}]});
        assert_eq!(
            Description::decode(&no_id),
            Err(DescribeError("invalid_description".into()))
        );
        let not_a_list = serde_json::json!({"restrictions": {}});
        assert_eq!(
            Description::decode(&not_a_list),
            Err(DescribeError("invalid_description".into()))
        );
        // A good reply decodes, extra metadata included.
        let good = serde_json::json!({
            "restrictions": [
                {"id": "x", "kind": "checked", "source": "objects.c:1",
                 "quote": "x >= 0", "units": ["u"]},
                {"id": "budget", "kind": "budget", "source": "policy"}
            ],
            "domain": "integers"
        });
        let described = Description::decode(&good).expect("a good description");
        assert_eq!(described.restrictions.len(), 2);
        assert!(described.restrictions[0].applies_to("u"));
        assert!(!described.restrictions[0].applies_to("v"));
        assert!(described.restrictions[1].applies_to("anything"));
        assert_eq!(described.other["domain"], "integers");
    }

    #[test]
    fn the_fuzz_request_sends_lowercase_hex() {
        let request = GeneratorRequest::Fuzz {
            unit: "new",
            data: &[0x78, 0x9c, 0x4b, 0x4c],
        };
        assert_eq!(
            serde_json::to_string(&request).expect("a request serializes"),
            r#"{"op":"fuzz","unit":"new","data":"789c4b4c"}"#
        );
        // The empty buffer is legal: the generator refuses it, hex-encoded
        // as the empty text.
        let empty = GeneratorRequest::Fuzz {
            unit: "slice",
            data: &[],
        };
        assert_eq!(
            serde_json::to_string(&empty).expect("a request serializes"),
            r#"{"op":"fuzz","unit":"slice","data":""}"#
        );
        // A `fuzz` answer decodes strictly; an unknown field refuses.
        let sample: Sample =
            serde_json::from_str(r#"{"sample": {"record": {"lo": {"int": "0"}}}}"#)
                .expect("a sample");
        assert_eq!(
            serde_json::to_string(&sample.sample).expect("a value serializes"),
            r#"{"record":{"lo":{"int":"0"}}}"#
        );
        assert!(serde_json::from_str::<Sample>(r#"{"sample":{"none":null},"x":1}"#).is_err());
    }

    #[test]
    fn only_the_defined_no_sample_refusal_is_the_overrun() {
        // The exact text `diffo_hypothesis.protocol` produces, for the
        // empty buffer and for a three-byte overrun.
        assert!(is_overrun_refusal("u", "no sample for u in 0 bytes"));
        assert!(is_overrun_refusal(
            "slice",
            "no sample for slice in 3 bytes"
        ));
        // Every other protocol_error is a bug, not an overrun: an unknown
        // op, an unknown unit, malformed hex, and the overrun of another
        // unit.
        assert!(!is_overrun_refusal("u", "unknown op"));
        assert!(!is_overrun_refusal("u", "unknown or missing unit"));
        assert!(!is_overrun_refusal(
            "u",
            "fuzz requires lowercase hexadecimal data"
        ));
        assert!(!is_overrun_refusal(
            "u",
            "fuzz requires two hexadecimal digits per byte"
        ));
        assert!(!is_overrun_refusal("u", "no sample for slice in 3 bytes"));
        // A near miss with the wrong shape, and a non-numeric count.
        assert!(!is_overrun_refusal("u", "no sample"));
        assert!(!is_overrun_refusal("u", "no sample for u in bytes"));
        assert!(!is_overrun_refusal("u", "no sample for u in many bytes"));
    }
}
