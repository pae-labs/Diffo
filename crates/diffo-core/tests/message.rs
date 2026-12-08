//! Requests and answers, checked against lines the pilot's workers really exchange.

use std::collections::BTreeMap;

use diffo_core::message::{
    Answer, Description, GeneratorRequest, Holds, QAnswer, Request, RestrictionKind, Samples,
    Verdict,
};
use diffo_core::value::Value;
use proptest::prelude::*;

const THEOREM: &str = "PyLean.RangeSlice.rangeNewLength_proven";
const INPUT: &str = r#"{"record":{"a":{"int":"0"},"b":{"int":"3"},"s":{"none":null}}}"#;
const OUTPUT: &str = r#"{"ok":{"tuple":[{"int":"0"},{"int":"3"},{"int":"1"},{"int":"3"}]}}"#;

fn input() -> Value {
    Value::from_json(INPUT).unwrap()
}

fn line<T: serde::Serialize>(message: &T) -> String {
    serde_json::to_string(message).unwrap()
}

fn read<T: serde::de::DeserializeOwned>(text: &str) -> Result<T, String> {
    serde_json::from_str(text).map_err(|e| e.to_string())
}

#[test]
fn writes_run_as_the_pilot_runner_does() {
    let value = input();
    let request = Request::Run {
        theorem: THEOREM,
        value: &value,
    };
    assert_eq!(
        line(&request),
        format!(r#"{{"op":"run","theorem":"{THEOREM}","value":{INPUT}}}"#)
    );
}

#[test]
fn check_q_sends_the_original_s_whole_answer() {
    let value = input();
    let output: Answer = read(OUTPUT).unwrap();
    let request = Request::CheckQ {
        theorem: THEOREM,
        value: &value,
        output: &output,
    };
    assert_eq!(
        line(&request),
        format!(r#"{{"op":"check_q","theorem":"{THEOREM}","value":{INPUT},"output":{OUTPUT}}}"#)
    );
}

#[test]
fn reads_the_three_answers_of_a_side() {
    let fields = ["0", "3", "1", "3"]
        .map(|n| Value::Int(n.parse().unwrap()))
        .to_vec();
    assert_eq!(read(OUTPUT), Ok(Answer::Ok(Value::Tuple(fields))));
    assert_eq!(
        read(r#"{"error":"ValueError: range() arg 3 must not be zero"}"#),
        Ok(Answer::Error(
            "ValueError: range() arg 3 must not be zero".to_string()
        ))
    );
    assert_eq!(
        read(r#"{"rejected":"setup"}"#),
        Ok(Answer::Rejected("setup".to_string()))
    );
    assert_eq!(
        read(r#"{"rejected":"precondition"}"#),
        Ok(Answer::Rejected("precondition".to_string()))
    );
}

#[test]
fn rejects_an_answer_that_is_not_exactly_one_of_the_three() {
    for text in [
        r#"{}"#,
        r#"{"ok":{"int":"1"},"error":"ValueError: x"}"#,
        r#"{"ok":{"int":"1"},"ok":{"int":"1"}}"#,
        r#"{"ok":{"int":1}}"#,
        r#"{"ok":3}"#,
        r#"{"ok":null}"#,
        r#"{"error":{"str":"ValueError"}}"#,
        r#"{"error":null}"#,
        r#"{"rejected":true}"#,
        r#"{"crash":"segv"}"#,
        r#"{"protocol_error":"unknown op"}"#,
        r#""ok""#,
        r#"[]"#,
    ] {
        assert!(read::<Answer>(text).is_err(), "accepted {text}");
    }
}

#[test]
fn reads_the_three_verdicts_on_q() {
    assert_eq!(
        read(r#"{"q":"holds"}"#),
        Ok(QAnswer {
            q: Verdict::Holds,
            why: None
        })
    );
    assert_eq!(
        read(r#"{"q":"fails"}"#),
        Ok(QAnswer {
            q: Verdict::Fails,
            why: None
        })
    );
    assert_eq!(
        read(r#"{"q":"unchecked","why":"length above ssizeMax"}"#),
        Ok(QAnswer {
            q: Verdict::Unchecked,
            why: Some("length above ssizeMax".to_string())
        })
    );
}

#[test]
fn rejects_a_verdict_with_anything_unexpected_in_it() {
    for text in [
        r#"{}"#,
        r#"{"q":"maybe"}"#,
        r#"{"q":true}"#,
        r#"{"q":"holds","why":null}"#,
        r#"{"q":"holds","why":3}"#,
        r#"{"q":"holds","because":"x"}"#,
        r#"{"q":"holds","q":"fails"}"#,
        r#"{"why":"x"}"#,
    ] {
        assert!(read::<QAnswer>(text).is_err(), "accepted {text}");
    }
}

#[test]
fn writes_generator_requests_as_the_pilot_runner_does() {
    let value = input();
    let cases = [
        (
            GeneratorRequest::Describe { unit: "new" },
            r#"{"op":"describe","unit":"new"}"#.to_string(),
        ),
        (
            GeneratorRequest::Seeds { unit: "new" },
            r#"{"op":"seeds","unit":"new"}"#.to_string(),
        ),
        (
            // The pilot draws 64-bit batch seeds, which a float cannot hold.
            GeneratorRequest::Generate {
                unit: "new",
                seed: u64::MAX,
                count: 500,
            },
            r#"{"op":"generate","unit":"new","seed":18446744073709551615,"count":500}"#.to_string(),
        ),
        (
            GeneratorRequest::Check {
                unit: "new",
                value: &value,
            },
            format!(r#"{{"op":"check","unit":"new","value":{INPUT}}}"#),
        ),
    ];
    for (request, text) in cases {
        assert_eq!(line(&request), text);
    }
}

#[test]
fn reads_a_batch_of_samples() {
    let text = format!(r#"{{"samples":[{INPUT},{INPUT}]}}"#);
    assert_eq!(
        read(&text),
        Ok(Samples {
            samples: vec![input(), input()]
        })
    );
    assert!(read::<Samples>(r#"{"samples":[{"int":1}]}"#).is_err());
    assert!(read::<Samples>(r#"{"samples":[],"more":true}"#).is_err());
    assert!(read::<Samples>(r#"{}"#).is_err());
}

#[test]
fn reads_which_restrictions_hold() {
    let expected = BTreeMap::from([
        ("integer_bits".to_string(), true),
        ("range_step_nonzero".to_string(), false),
    ]);
    assert_eq!(
        read(r#"{"holds":{"integer_bits":true,"range_step_nonzero":false}}"#),
        Ok(Holds { holds: expected })
    );
    assert!(read::<Holds>(r#"{"holds":{"integer_bits":1}}"#).is_err());
    assert!(read::<Holds>(r#"{"holds":{"a":true,"a":true}}"#).is_err());
}

#[test]
fn reads_a_generator_s_description_and_keeps_what_it_does_not_interpret() {
    let text = r#"{"domain":"Exact integer fields","fields":"abs","distribution":"pools",
        "restrictions":[
          {"id":"integer_bits","kind":"budget","source":"pilot sampling policy",
           "quote":"Each integer field has at most 256 significant bits.","units":["new","len"]},
          {"id":"range_step_nonzero","kind":"checked","source":"Objects/rangeobject.c:validate_step",
           "quote":"range() arg 3 must not be zero","units":["new"]},
          {"id":"documented_one","kind":"documented","source":"Doc/library/stdtypes.rst:1"}]}"#;
    let description: Description = read(text).unwrap();
    let kinds: Vec<_> = description
        .restrictions
        .iter()
        .map(|r| (r.id.as_str(), r.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            ("integer_bits", RestrictionKind::Budget),
            ("range_step_nonzero", RestrictionKind::Checked),
            ("documented_one", RestrictionKind::Documented),
        ]
    );
    assert_eq!(
        description.restrictions[1].source,
        "Objects/rangeobject.c:validate_step"
    );
    assert_eq!(
        description.restrictions[1].quote.as_deref(),
        Some("range() arg 3 must not be zero")
    );
    assert_eq!(
        description.restrictions[0].units,
        Some(vec!["new".to_string(), "len".to_string()])
    );
    assert_eq!(description.restrictions[2].units, None);
    assert_eq!(description.other["domain"], "Exact integer fields");
    assert_eq!(description.other.len(), 3);
}

#[test]
fn rejects_a_description_with_an_unknown_kind_of_restriction() {
    for text in [
        r#"{"restrictions":[{"id":"x","kind":"assumed","source":"s"}]}"#,
        r#"{"restrictions":[{"kind":"checked","source":"s"}]}"#,
        r#"{"restrictions":{"id":"x"}}"#,
        r#"{"domain":"no restrictions listed"}"#,
    ] {
        assert!(read::<Description>(text).is_err(), "accepted {text}");
    }
}

proptest! {
    // check_q sends an answer back out, so an answer must survive the trip.
    #[test]
    fn an_answer_survives_being_sent_on(text in any::<String>(), which in 0..3) {
        let answer = match which {
            0 => Answer::Ok(Value::Str(text)),
            1 => Answer::Error(text),
            _ => Answer::Rejected(text),
        };
        prop_assert_eq!(read::<Answer>(&line(&answer)), Ok(answer));
    }
}
