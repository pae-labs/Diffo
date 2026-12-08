//! The tagged value format of `docs/system-design.md`, as the pilot's workers speak it.

use diffo_core::value::{Float, Value};
use num_bigint::BigInt;
use proptest::prelude::*;

fn int(text: &str) -> Value {
    Value::Int(text.parse::<BigInt>().unwrap())
}

fn float(x: f64) -> Value {
    Value::Float(Float::new(x))
}

fn decode(text: &str) -> Result<Value, String> {
    Value::from_json(text).map_err(|e| e.to_string())
}

#[test]
fn encodes_every_kind_as_the_design_writes_it() {
    let record = Value::record(vec![
        ("lo".to_string(), int("1")),
        ("hi".to_string(), Value::None),
    ])
    .unwrap();
    let cases = [
        (
            int("-9223372036854775809"),
            r#"{"int":"-9223372036854775809"}"#,
        ),
        (Value::Bool(true), r#"{"bool":true}"#),
        (Value::None, r#"{"none":null}"#),
        (
            Value::Bytes(vec![0x78, 0x9c, 0x4b, 0x4c]),
            r#"{"bytes":"789c4b4c"}"#,
        ),
        (Value::Str("héllo".to_string()), r#"{"str":"héllo"}"#),
        (float(3.0), r#"{"float":"0x1.8p+1"}"#),
        (
            Value::List(vec![int("0"), Value::None]),
            r#"{"list":[{"int":"0"},{"none":null}]}"#,
        ),
        (Value::Tuple(vec![]), r#"{"tuple":[]}"#),
        // The encoding keeps the order the fields were sent in.
        (
            record,
            r#"{"record":{"lo":{"int":"1"},"hi":{"none":null}}}"#,
        ),
    ];
    for (value, text) in cases {
        assert_eq!(value.to_json(), text);
        assert_eq!(decode(text), Ok(value));
    }
}

#[test]
fn decodes_a_pilot_input_whatever_the_field_order() {
    let text = r#"{"record": {"s": {"none": null}, "a": {"int": "0"}, "b": {"int": "0"}}}"#;
    let expected = Value::record(vec![
        ("s".to_string(), Value::None),
        ("a".to_string(), int("0")),
        ("b".to_string(), int("0")),
    ])
    .unwrap();
    assert_eq!(decode(text), Ok(expected));
}

#[test]
fn a_record_constructor_enforces_unique_keys() {
    let fields = vec![("a".to_string(), int("0")), ("a".to_string(), int("1"))];
    assert!(Value::record(fields).is_err());
    let fields = vec![("t".to_string(), int("1")), ("a".to_string(), int("0"))];
    let record = Value::record(fields).unwrap();
    // Wire order is kept, whatever the key order.
    assert_eq!(
        record.to_json(),
        r#"{"record":{"t":{"int":"1"},"a":{"int":"0"}}}"#
    );
}

#[test]
fn decoding_rejects_a_repeated_record_key() {
    // json.loads would keep the last one; the format refuses it, so a
    // refactor of the visitor must not turn this into last-wins semantics.
    assert!(decode(r#"{"record":{"a":{"int":"0"},"a":{"int":"1"}}}"#).is_err());
}

#[test]
fn rejects_an_integer_that_is_not_canonical_decimal() {
    // The pilot's rule: 0, or an optional minus and no leading zero.
    for text in [
        "-0", "+1", "01", "", "1.0", " 1", "1 ", "1e3", "0x10", "١", "--1", "-",
    ] {
        let message = format!(r#"{{"int":"{text}"}}"#);
        assert!(decode(&message).is_err(), "accepted {message}");
    }
    assert!(
        decode(r#"{"int":5}"#).is_err(),
        "a JSON number loses precision past 2^53"
    );
}

#[test]
fn rejects_anything_but_exactly_one_known_tag() {
    for text in [
        r#"{}"#,
        r#"{"int":"1","bool":true}"#,
        r#"{"int":"1","int":"1"}"#,
        r#"{"integer":"1"}"#,
        r#"{"none":0}"#,
        r#"{"bool":1}"#,
        r#"{"str":1}"#,
        r#"{"list":{"int":"1"}}"#,
        r#"{"list":[1]}"#,
        r#"{"record":[]}"#,
        r#"{"record":{"a":{"int":"1"},"a":{"int":"1"}}}"#,
        r#"[{"int":"1"}]"#,
        r#""int""#,
        r#"1"#,
        r#"null"#,
        r#"{"int":"1"} {"int":"2"}"#,
    ] {
        assert!(decode(text).is_err(), "accepted {text}");
    }
}

#[test]
fn rejects_bytes_that_are_not_lowercase_hex_pairs() {
    for text in ["789", "789C", "zz", "0x78", " 78"] {
        let message = format!(r#"{{"bytes":"{text}"}}"#);
        assert!(decode(&message).is_err(), "accepted {message}");
    }
}

#[test]
fn writes_floats_as_shortest_exact_hexadecimal() {
    let cases = [
        (1.0, "0x1p+0"),
        (-2.5, "-0x1.4p+1"),
        (0.1, "0x1.999999999999ap-4"),
        (0.0, "0x0p+0"),
        (-0.0, "-0x0p+0"),
        (f64::MAX, "0x1.fffffffffffffp+1023"),
        (f64::MIN_POSITIVE, "0x1p-1022"),
        (f64::from_bits(1), "0x0.0000000000001p-1022"),
        (
            f64::from_bits(0x000f_ffff_ffff_ffff),
            "0x0.fffffffffffffp-1022",
        ),
        (f64::INFINITY, "inf"),
        (f64::NEG_INFINITY, "-inf"),
        (f64::NAN, "nan"),
    ];
    for (x, text) in cases {
        let message = format!(r#"{{"float":"{text}"}}"#);
        assert_eq!(float(x).to_json(), message);
        assert_eq!(decode(&message), Ok(float(x)));
    }
}

#[test]
fn reads_other_exact_spellings_of_a_float() {
    let cases = [
        ("0x1.8000000000000p+1", 3.0), // Python's float.hex()
        ("0x0.0p+0", 0.0),
        ("-0x0.0p+0", -0.0),
        ("0x3p+0", 3.0),
        ("0x.8p+2", 2.0),
        ("0x18p-3", 3.0),
        ("0x1p-1074", f64::from_bits(1)),
        ("0x0.0000000000001p-1022", f64::from_bits(1)),
        ("0x0p+99999999999999999999999", 0.0),
    ];
    for (text, x) in cases {
        assert_eq!(
            decode(&format!(r#"{{"float":"{text}"}}"#)),
            Ok(float(x)),
            "{text}"
        );
    }
}

#[test]
fn rejects_a_float_that_would_need_rounding() {
    for text in [
        "1.5",                   // decimal
        "0x1.00000000000001p+0", // 57 significant bits
        "0x1p+1024",             // too large
        "0x1p-1075",             // below the smallest subnormal
        "0x1.8p-1074",           // half a subnormal step
        "0x1p+99999999999999999999999",
        "0x",
        "0x.p+0",
        "0x1p",
        "0x1p+",
        "0X1P+0",
        "+0x1p+0",
        "0x1p+0 ",
        "infinity",
        "NaN",
        "-nan",
        "",
    ] {
        let message = format!(r#"{{"float":"{text}"}}"#);
        assert!(decode(&message).is_err(), "accepted {message}");
    }
    assert!(decode(r#"{"float":1.5}"#).is_err());
}

#[test]
fn equal_values_are_exactly_those_with_equal_encodings() {
    assert_ne!(float(0.0), float(-0.0));
    assert_eq!(float(f64::NAN), float(-f64::NAN));
    assert_eq!(
        float(f64::NAN),
        float(f64::from_bits(0x7ff0_0000_0000_0001))
    );
    assert_ne!(Value::List(vec![]), Value::Tuple(vec![]));
    assert_ne!(Value::Bool(false), int("0"));
}

#[test]
fn rejects_nesting_deep_enough_to_exhaust_the_stack() {
    let depth = 100_000;
    let text = format!(
        "{}{}{}",
        r#"{"list":["#.repeat(depth),
        r#"{"none":null}"#,
        "]}".repeat(depth)
    );
    assert!(decode(&text).is_err());
}

fn any_int() -> impl Strategy<Value = BigInt> {
    // Up to 320 bits: far past both 2^53 and 2^64.
    (
        any::<bool>(),
        proptest::collection::vec(any::<u32>(), 0..10),
    )
        .prop_map(|(negative, digits)| {
            let sign = if negative {
                num_bigint::Sign::Minus
            } else {
                num_bigint::Sign::Plus
            };
            BigInt::from_slice(sign, &digits)
        })
}

/// Keeps the first value for each key, so that a generated record is one a
/// worker could have sent.
fn unique_keys(fields: Vec<(String, Value)>) -> Vec<(String, Value)> {
    let mut seen = Vec::new();
    for pair in fields {
        if !seen.iter().any(|(name, _)| name == &pair.0) {
            seen.push(pair);
        }
    }
    seen
}

fn any_value() -> impl Strategy<Value = Value> {
    let leaf = prop_oneof![
        any_int().prop_map(Value::Int),
        any::<bool>().prop_map(Value::Bool),
        Just(Value::None),
        proptest::collection::vec(any::<u8>(), 0..16).prop_map(Value::Bytes),
        // Any Unicode scalar values, including controls and astral characters.
        any::<String>().prop_map(Value::Str),
        // Every bit pattern: subnormals, infinities, and every NaN payload.
        any::<u64>().prop_map(|bits| Value::Float(Float::new(f64::from_bits(bits)))),
    ];
    leaf.prop_recursive(4, 48, 6, |inner| {
        prop_oneof![
            proptest::collection::vec(inner.clone(), 0..6).prop_map(Value::List),
            proptest::collection::vec(inner.clone(), 0..6).prop_map(Value::Tuple),
            // Random key orders, not only sorted: round-trip, equality and
            // hash all have to hold across orders.
            proptest::collection::vec((any::<String>(), inner), 0..6)
                .prop_map(unique_keys)
                .prop_shuffle()
                .prop_map(|fields| Value::record(fields).unwrap()),
        ]
    })
}

proptest! {
    #[test]
    fn record_permutations_are_equal_and_hash_equal(
        fields in proptest::collection::vec((any::<String>(), any_value()), 2..6)
            .prop_map(unique_keys)
            .prop_filter("two distinct keys", |fields| fields.len() >= 2),
    ) {
        let original = Value::record(fields.clone()).unwrap();
        let mut shuffled = fields;
        shuffled.reverse();
        let other = Value::record(shuffled).unwrap();
        // Equality ignores record field order.
        prop_assert_eq!(&original, &other);
        // Hashing ignores it too.
        use std::hash::{Hash, Hasher};
        let mut left = std::collections::hash_map::DefaultHasher::new();
        let mut right = std::collections::hash_map::DefaultHasher::new();
        original.hash(&mut left);
        other.hash(&mut right);
        prop_assert_eq!(left.finish(), right.finish());
        // Serialization keeps the wire order, so equal records can encode
        // differently.
        prop_assert_ne!(original.to_json(), other.to_json());
    }

    #[test]
    fn decoding_an_encoding_returns_the_same_value(value in any_value()) {
        let text = value.to_json();
        prop_assert!(!text.contains('\n'), "one message is one line");
        let decoded = Value::from_json(&text).map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert_eq!(&decoded, &value);
        prop_assert_eq!(decoded.to_json(), text);
    }

    #[test]
    fn a_float_keeps_every_bit(bits in any::<u64>()) {
        let x = f64::from_bits(bits);
        let text = Value::Float(Float::new(x)).to_json();
        let Value::Float(back) = Value::from_json(&text).unwrap() else { panic!("not a float") };
        if x.is_nan() {
            prop_assert!(back.get().is_nan());
        } else {
            prop_assert_eq!(back.get().to_bits(), bits);
        }
    }

    #[test]
    fn python_reads_our_integers_and_we_read_python_s(n in any_int()) {
        // str(int) in Python and BigInt's Display agree on canonical decimal.
        let text = n.to_string();
        let message = format!(r#"{{"int":"{}"}}"#, text);
        prop_assert_eq!(Value::from_json(&message).unwrap(), Value::Int(n));
    }
}
