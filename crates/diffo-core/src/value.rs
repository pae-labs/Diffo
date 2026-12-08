//! Tagged values: what a generator produces and what each side answers with.
//!
//! Every value is a JSON object with exactly one tag, so that each language
//! decodes it the same way:
//!
//! ```text
//! {"int": "-9223372036854775809"}     {"bool": true}        {"none": null}
//! {"bytes": "789c4b4c"}               {"str": "héllo"}      {"float": "0x1.8p+1"}
//! {"list": [ ... ]}                   {"tuple": [ ... ]}    {"record": {"lo": ..., "hi": ...}}
//! ```
//!
//! Decoding is strict. A worker that sends an integer as a JSON number, two
//! tags, or a repeated record field has not sent a value, and the caller must
//! not guess which value it meant.
//!
//! Equality and hashing ignore a record's field order, but the encoding does
//! not: it keeps the order the worker sent the fields in, for byte parity
//! with the pilot's JSONL rows. So two equal values can have different
//! encodings when their record fields arrived in different orders — the same
//! dict and `json.dumps` behavior the pilot has.

use std::fmt;

use num_bigint::{BigInt, BigUint};
use serde::de::{self, Deserialize, Deserializer, IgnoredAny, MapAccess, Visitor};
use serde::ser::{Serialize, SerializeMap, Serializer};

/// One value in the message format.
///
/// Equality compares what travelled on the wire, except that a record's
/// field order does not matter to it — while the encoding keeps that order.
/// A list is not a tuple, `0.0` is not `-0.0`, and two equal records with
/// their fields in different orders can encode differently.
///
/// `Str` holds Unicode scalar values only. A Python `str` with a lone
/// surrogate cannot be sent as a `str`; a driver has to send it as `bytes`.
#[derive(Clone, Debug)]
pub enum Value {
    /// An integer of any size. Travels as canonical decimal text, because a
    /// JSON number loses precision past 2^53.
    Int(BigInt),
    Bool(bool),
    None,
    /// Travels as lowercase hexadecimal, two digits per byte.
    Bytes(Vec<u8>),
    Str(String),
    /// Travels as exact hexadecimal, so that nothing is rounded in transit.
    Float(Float),
    List(Vec<Value>),
    Tuple(Vec<Value>),
    /// Fields in the order the worker sent them; the order is kept on the
    /// wire, while equality ignores it.
    ///
    /// A record's keys are unique: decode refuses a repeated key and
    /// [`Value::record`] refuses one, so that equal records always agree on
    /// their field sets and equality cannot become intransitive. Equality
    /// and hashing ignore record field order; serialization preserves the
    /// wire order for pilot row byte parity, so equal values can have
    /// different encodings when their record field order differs — exactly
    /// like the pilot's dicts and `json.dumps`.
    Record(RecordFields),
}

impl Value {
    /// Builds a record keeping the field order it was given, or names the
    /// repeated key.
    pub fn record(fields: Vec<(String, Value)>) -> Result<Value, String> {
        RecordFields::new(fields).map(Value::Record)
    }
}

/// A record's fields: unique keys, in wire order.
///
/// The vector is private so that a record can only be built through the
/// checked constructors. Pattern matching on [`Value::Record`] gives one of
/// these; read the fields through [`RecordFields::iter`].
#[derive(Clone, Debug)]
pub struct RecordFields(Vec<(String, Value)>);

impl RecordFields {
    pub(crate) fn new(fields: Vec<(String, Value)>) -> Result<Self, String> {
        for (index, (name, _)) in fields.iter().enumerate() {
            if fields[..index].iter().any(|(seen, _)| seen == name) {
                return Err(format!("record field {name:?} appears twice"));
            }
        }
        Ok(Self(fields))
    }

    /// The fields, in the order the worker sent them.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(name, value)| (name.as_str(), value))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl Serialize for RecordFields {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for (name, value) in &self.0 {
            map.serialize_entry(name, value)?;
        }
        map.end()
    }
}

/// Two values are equal when their encodings name the same things: a record's
/// field order does not matter, everything else compares by position.
impl PartialEq for Value {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Value::Record(a), Value::Record(b)) => {
                a.len() == b.len()
                    && a.iter().all(|(name, value)| {
                        b.iter().any(|(other_name, other_value)| {
                            name == other_name && value == other_value
                        })
                    })
            }
            (Value::Int(a), Value::Int(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            (Value::None, Value::None) => true,
            (Value::Bytes(a), Value::Bytes(b)) => a == b,
            (Value::Str(a), Value::Str(b)) => a == b,
            (Value::Float(a), Value::Float(b)) => a == b,
            (Value::List(a), Value::List(b)) => a == b,
            (Value::Tuple(a), Value::Tuple(b)) => a == b,
            _ => false,
        }
    }
}

impl Eq for Value {}

/// Hashes a record's fields in key order, so that records that are equal hash
/// equally.
impl std::hash::Hash for Value {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::mem::discriminant(self).hash(state);
        match self {
            Value::Record(fields) => {
                let mut names = fields.iter().collect::<Vec<_>>();
                names.sort_by(|a, b| a.0.cmp(b.0));
                for (name, value) in names {
                    name.hash(state);
                    value.hash(state);
                }
            }
            Value::Int(n) => n.hash(state),
            Value::Bool(b) => b.hash(state),
            Value::None => {}
            Value::Bytes(bytes) => bytes.hash(state),
            Value::Str(text) => text.hash(state),
            Value::Float(x) => x.hash(state),
            Value::List(items) | Value::Tuple(items) => items.hash(state),
        }
    }
}

const TAGS: &[&str] = &[
    "int", "bool", "none", "bytes", "str", "float", "list", "tuple", "record",
];

impl Value {
    /// The tag this value travels under.
    pub fn tag_name(&self) -> &'static str {
        match self {
            Value::Int(_) => "int",
            Value::Bool(_) => "bool",
            Value::None => "none",
            Value::Bytes(_) => "bytes",
            Value::Str(_) => "str",
            Value::Float(_) => "float",
            Value::List(_) => "list",
            Value::Tuple(_) => "tuple",
            Value::Record(_) => "record",
        }
    }
    /// Decodes one value. The whole text must be the value.
    pub fn from_json(text: &str) -> Result<Value, serde_json::Error> {
        serde_json::from_str(text)
    }

    /// Encodes the value on one line, with record fields in the order the
    /// worker sent them.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).expect("a tagged value has text keys and no JSON numbers")
    }
}

impl Serialize for Value {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(1))?;
        match self {
            Value::Int(n) => map.serialize_entry("int", &n.to_string())?,
            Value::Bool(b) => map.serialize_entry("bool", b)?,
            Value::None => map.serialize_entry("none", &())?,
            Value::Bytes(bytes) => map.serialize_entry("bytes", &bytes_to_hex(bytes))?,
            Value::Str(text) => map.serialize_entry("str", text)?,
            Value::Float(x) => map.serialize_entry("float", &x.to_hex())?,
            Value::List(items) => map.serialize_entry("list", items)?,
            Value::Tuple(items) => map.serialize_entry("tuple", items)?,
            Value::Record(fields) => map.serialize_entry("record", fields)?,
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(ValueVisitor)
    }
}

struct ValueVisitor;

impl<'de> Visitor<'de> for ValueVisitor {
    type Value = Value;

    fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str("an object with exactly one tag")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Value, A::Error> {
        let Some(tag) = map.next_key::<String>()? else {
            return Err(de::Error::custom("a tagged value has no tag"));
        };
        let value = match tag.as_str() {
            "int" => {
                let text: String = map.next_value()?;
                if !is_canonical_decimal(&text) {
                    return Err(de::Error::custom(format!(
                        "{text:?} is not canonical decimal"
                    )));
                }
                Value::Int(text.parse().map_err(de::Error::custom)?)
            }
            "bool" => Value::Bool(map.next_value()?),
            "none" => {
                map.next_value::<()>()?;
                Value::None
            }
            "bytes" => {
                let text: String = map.next_value()?;
                let bytes = bytes_from_hex(&text).ok_or_else(|| {
                    de::Error::custom(format!("{text:?} is not lowercase hexadecimal bytes"))
                })?;
                Value::Bytes(bytes)
            }
            "str" => Value::Str(map.next_value()?),
            "float" => {
                let text: String = map.next_value()?;
                let x = Float::from_hex(&text).ok_or_else(|| {
                    de::Error::custom(format!("{text:?} is not an exact hexadecimal float"))
                })?;
                Value::Float(x)
            }
            "list" => Value::List(map.next_value()?),
            "tuple" => Value::Tuple(map.next_value()?),
            "record" => Value::Record(map.next_value::<RecordFields>()?),
            other => return Err(de::Error::unknown_field(other, TAGS)),
        };
        if map.next_key::<IgnoredAny>()?.is_some() {
            return Err(de::Error::custom("a tagged value has more than one tag"));
        }
        Ok(value)
    }
}

/// A record's fields, in the order the worker sent them. JSON allows a
/// repeated key; a record does not.
impl<'de> Deserialize<'de> for RecordFields {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct FieldsVisitor;

        impl<'de> Visitor<'de> for FieldsVisitor {
            type Value = RecordFields;

            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object of tagged values")
            }

            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RecordFields, A::Error> {
                let mut fields = Vec::new();
                while let Some(name) = map.next_key::<String>()? {
                    let value = map.next_value()?;
                    if fields.iter().any(|(seen, _)| seen == &name) {
                        return Err(de::Error::custom(format!(
                            "record field {name:?} appears twice"
                        )));
                    }
                    fields.push((name, value));
                }
                RecordFields::new(fields).map_err(de::Error::custom)
            }
        }

        deserializer.deserialize_map(FieldsVisitor)
    }
}

/// `0`, or an optional minus sign and digits with no leading zero. This is
/// what `str(int)` gives in Python and what the pilot's workers accept.
fn is_canonical_decimal(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    match digits.as_bytes() {
        [] => false,
        [b'0'] => text == "0",
        [b'0', ..] => false,
        all => all.iter().all(u8::is_ascii_digit),
    }
}

fn bytes_to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn is_lower_hex(text: &str) -> bool {
    text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn bytes_from_hex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !is_lower_hex(text) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

/// A 64-bit float compared by its bits, with a single NaN.
///
/// The encoding has one spelling for NaN, so a NaN's sign and payload do not
/// travel. `new` drops them, which keeps equal values and equal encodings the
/// same thing.
#[derive(Clone, Copy, Debug)]
pub struct Float(f64);

const FRACTION_BITS: u32 = 52;
const FRACTION_MASK: u64 = (1 << FRACTION_BITS) - 1;
const MAX_EXPONENT_FIELD: u64 = 0x7ff;
const MIN_NORMAL_EXPONENT: i64 = -1022;
const MAX_EXPONENT: i64 = 1023;
/// The exponent of the lowest bit a float can hold: the smallest subnormal is 2^-1074.
const MIN_BIT_EXPONENT: i64 = -1074;

impl Float {
    pub fn new(x: f64) -> Self {
        Float(if x.is_nan() { f64::NAN } else { x })
    }

    pub fn get(self) -> f64 {
        self.0
    }

    /// The shortest exact hexadecimal spelling, as C's `%a` writes it:
    /// `0x1.8p+1`, `-0x0p+0`, `0x0.0000000000001p-1022`, `inf`, `nan`.
    fn to_hex(self) -> String {
        let bits = self.0.to_bits();
        let sign = if self.0.is_sign_negative() { "-" } else { "" };
        let exponent = (bits >> FRACTION_BITS) & MAX_EXPONENT_FIELD;
        let fraction = bits & FRACTION_MASK;
        if exponent == MAX_EXPONENT_FIELD {
            return if fraction == 0 {
                format!("{sign}inf")
            } else {
                "nan".to_string()
            };
        }
        if exponent == 0 && fraction == 0 {
            return format!("{sign}0x0p+0");
        }
        let (lead, exponent) = if exponent == 0 {
            (0, MIN_NORMAL_EXPONENT)
        } else {
            (1, exponent as i64 - MAX_EXPONENT)
        };
        let digits = format!("{fraction:013x}");
        let digits = digits.trim_end_matches('0');
        let point = if digits.is_empty() { "" } else { "." };
        format!("{sign}0x{lead}{point}{digits}p{exponent:+}")
    }

    /// Reads `[-]0x<hex>[.<hex>]p[+-]<decimal>`, `inf`, `-inf`, or `nan`.
    /// Returns `None` unless the text names a float exactly: nothing is rounded.
    fn from_hex(text: &str) -> Option<Float> {
        match text {
            "inf" => return Some(Float(f64::INFINITY)),
            "-inf" => return Some(Float(f64::NEG_INFINITY)),
            "nan" => return Some(Float(f64::NAN)),
            _ => {}
        }
        let (negative, unsigned) = match text.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, text),
        };
        let (mantissa, exponent) = unsigned.strip_prefix("0x")?.split_once('p')?;
        let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, ""));
        let digits = [whole, fraction].concat();
        let exponent_digits = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
        if digits.is_empty()
            || !is_lower_hex(&digits)
            || exponent_digits.is_empty()
            || !exponent_digits.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let sign_bit = (negative as u64) << 63;
        let mut mantissa = BigUint::parse_bytes(digits.as_bytes(), 16)?;
        let Some(trailing_zeros) = mantissa.trailing_zeros() else {
            return Some(Float(f64::from_bits(sign_bit))); // zero, whatever the exponent
        };

        // The value is mantissa * 2^low, with mantissa odd after the shift.
        // An exponent too long for i64 cannot be undone by any mantissa that
        // fits in a message, so it is out of range.
        mantissa >>= trailing_zeros;
        let low = exponent
            .parse::<i64>()
            .ok()?
            .checked_sub(4 * fraction.len() as i64)?
            .checked_add(trailing_zeros as i64)?;
        let width = mantissa.bits();
        if width > FRACTION_BITS as u64 + 1 {
            return None;
        }
        let mantissa = mantissa.iter_u64_digits().next()?;
        let high = low.checked_add(width as i64 - 1)?;
        if high > MAX_EXPONENT || low < MIN_BIT_EXPONENT {
            return None;
        }
        let bits = if high >= MIN_NORMAL_EXPONENT {
            let fraction = (mantissa << (FRACTION_BITS as u64 + 1 - width)) & FRACTION_MASK;
            ((high + MAX_EXPONENT) as u64) << FRACTION_BITS | fraction
        } else {
            mantissa << (low - MIN_BIT_EXPONENT)
        };
        Some(Float(f64::from_bits(sign_bit | bits)))
    }
}

impl PartialEq for Float {
    fn eq(&self, other: &Self) -> bool {
        self.0.to_bits() == other.0.to_bits()
    }
}

impl Eq for Float {}

impl std::hash::Hash for Float {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.0.to_bits().hash(state);
    }
}
