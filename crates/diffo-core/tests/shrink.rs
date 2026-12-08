//! The shrinker's pure logic: candidate order per atom, the accept/reject
//! driving, incident abort, and an in-memory reproduction of the pilot's
//! zero-slice-step reduction — the recorded witness in
//! `targets/pyform-range/findings/zero-slice-step/finding.json`.
//!
//! The predicate below stands in for the workers. The real predicate —
//! generator `check`, both sides' `run`, `check_q`, `classify` — is
//! documented on [`diffo_core::shrink`] and exercised against the pinned
//! builds by `shrink_pilot.rs`.

use std::cell::RefCell;
use std::collections::BTreeMap;

use num_bigint::{BigInt, BigUint, Sign};

use diffo_core::message::QAnswer;
use diffo_core::record::to_pilot_line;
use diffo_core::shrink::{Outcome, Shrinker};
use diffo_core::value::Value;

const FIELDS: [&str; 6] = ["a", "b", "s", "u", "v", "t"];
const OPTIONAL: [&str; 4] = ["s", "u", "v", "t"];

/// The pilot's finding class for the zero-slice-step finding.
const FINDING_CLASS: &str = "spec_excludes_input|error:ValueError|rejected:precondition|excluded";

fn big(text: &str) -> Value {
    Value::Int(text.parse().expect("a decimal integer"))
}

fn zero() -> Value {
    Value::Int(BigInt::from(0))
}

fn record(atoms: [Value; 6]) -> Value {
    let fields: Vec<(String, Value)> = FIELDS
        .iter()
        .map(|name| name.to_string())
        .zip(atoms)
        .collect();
    Value::record(fields).expect("the field names are unique")
}

fn field<'a>(value: &'a Value, name: &str) -> &'a Value {
    match value {
        Value::Record(fields) => fields
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, atom)| atom)
            .expect("the field exists"),
        _ => panic!("not a record"),
    }
}

fn as_int(atom: &Value) -> Option<&BigInt> {
    match atom {
        Value::Int(n) => Some(n),
        _ => None,
    }
}

/// A record's fields with their atoms, in wire order.
fn atoms(value: &Value) -> Vec<(String, Value)> {
    match value {
        Value::Record(fields) => fields
            .iter()
            .map(|(name, atom)| (name.to_string(), atom.clone()))
            .collect(),
        _ => panic!("not a record"),
    }
}

fn is_odd(atom: Option<&BigInt>) -> bool {
    atom.is_some_and(|n| (n.magnitude() & BigUint::from(1u8)) == BigUint::from(1u8))
}

/// What the pilot's workers report for a `slice` input, in memory: the
/// restrictions of `targets/pyform-range/gen/protocol.py` for unit `slice`,
/// and the finding class the driver and adapter produce for it.
///
/// The driver builds `range(a, b)` (or `range(a, b, s)`) and answers
/// `range(a, b, s)[slice(u, v, t)]`. The `ValueError` — and with it the
/// finding — is driven by a zero slice step `t`, and the range step `s` must
/// stay nonzero for the range to construct at all; anything else loses the
/// finding class. A finding is `accepted_excluded`, so `q` is never asked.
fn observe(value: &Value) -> (Option<String>, Option<QAnswer>, BTreeMap<String, bool>) {
    let atom_of = |name: &str| as_int(field(value, name));
    let nonzero = |name: &str| atom_of(name).is_none_or(|n| n.sign() != Sign::NoSign);

    let mut bits = BTreeMap::new();
    bits.insert(
        "integer_bits".to_string(),
        FIELDS
            .iter()
            .all(|name| atom_of(name).is_none_or(|n| n.bits() <= 256)),
    );
    bits.insert("range_step_nonzero".to_string(), nonzero("s"));
    // protocol.py: `r["s"] == 0 or r.get("n", 0) < 0 or r["t"] != 0`; this
    // unit has no `n`.
    bits.insert(
        "slice_step_nonzero".to_string(),
        atom_of("s").is_some_and(|n| n.sign() == Sign::NoSign) || nonzero("t"),
    );

    let class = (bits["range_step_nonzero"] && !bits["slice_step_nonzero"])
        .then(|| FINDING_CLASS.to_string());
    (class, None, bits)
}

/// The pilot's `try_atom`, with the workers replaced by [`observe`]: the
/// restriction bits must be exactly the original's, and the
/// (finding class, q) signature must be unchanged.
struct Signature {
    class: Option<String>,
    q: Option<QAnswer>,
    bits: BTreeMap<String, bool>,
}

impl Signature {
    fn of(value: &Value) -> Signature {
        let (class, q, bits) = observe(value);
        Signature { class, q, bits }
    }

    fn keeps(&self, value: &Value) -> bool {
        let (class, q, bits) = observe(value);
        bits == self.bits && class == self.class && q == self.q
    }
}

/// Drives the shrinker the way a caller with workers does: one candidate at a
/// time, one verdict each, an error standing in for a worker incident.
fn drive(
    shrinker: &mut Shrinker,
    mut verdict: impl FnMut(&Value) -> Result<bool, &'static str>,
) -> Outcome {
    while let Some(candidate) = shrinker.next_candidate() {
        match verdict(candidate) {
            Ok(true) => shrinker.accept(),
            Ok(false) => shrinker.reject(),
            Err(_why) => {
                shrinker.incident();
                return shrinker
                    .outcome()
                    .expect("an aborted shrink has an outcome");
            }
        }
    }
    shrinker
        .outcome()
        .expect("a finished shrink has an outcome")
}

/// The recorded reduction: from a larger witness of the same finding, the
/// shrinker lands exactly on `finding.json`'s input, in the pilot's order of
/// moves, and stops.
///
/// The start value mirrors the recorded finding row (the first row in
/// `runs/rangeslice-A/primary/slice.jsonl.gz` carrying the class), with every
/// integer field taken far past 64 bits. The slice step `t` starts at zero —
/// it is what drives the finding, so the start could not keep the class
/// without it.
#[test]
fn zero_slice_step_shrinks_to_the_recorded_witness() {
    let start = record([
        big("1180591620717411303424"), // 2^70
        big("590295810358705651712"),  // 2^69
        big("36893488147419103232"),   // 2^65
        big("295147905179352825856"),  // 2^68
        big("147573952589676412928"),  // 2^67
        zero(),                        // the slice step: what drives the finding
    ]);
    let signature = Signature::of(&start);
    assert_eq!(signature.class.as_deref(), Some(FINDING_CLASS));

    let mut shrinker = Shrinker::new(start.clone(), &FIELDS, &OPTIONAL).expect("a slice record");
    let outcome = drive(&mut shrinker, |value| Ok(signature.keeps(value)));

    let witness = record([
        zero(),
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    let Outcome::Reduced {
        attempts,
        witness: reduced,
    } = outcome
    else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    assert_eq!(reduced, witness);
    assert_eq!(
        to_pilot_line(&reduced),
        to_pilot_line(&witness),
        "the witness keeps the record's wire order",
    );
    // a:0, b:0, s:none, u:none, v:none accepted in the first pass; t:none
    // rejected once per pass (it would lose the zero step).
    assert_eq!(attempts, 7);
    assert_eq!(shrinker.attempts(), 7);
}

/// The pilot's integer descent: subtract successively smaller powers of two,
/// re-based on each acceptance, so a large odd magnitude walks down to 1
/// without ever passing through an even step.
#[test]
fn integer_descent_subtracts_shrinking_powers_of_two_rebased_on_each_success() {
    let start = record([
        big("1770887431076116955137"), // 2^70 + 2^69 + 1, odd
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    let kept = |value: &Value| -> Result<bool, &'static str> {
        Ok(is_odd(as_int(field(value, "a"))) && matches!(field(value, "t"), Value::Int(_)))
    };

    let mut shrinker = Shrinker::new(start, &FIELDS, &OPTIONAL).expect("a slice record");
    let outcome = drive(&mut shrinker, kept);

    let Outcome::Reduced { attempts, witness } = outcome else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    // 2^70 + 2^69 + 1 - 2^70 = 2^69 + 1 (odd, kept), then - 2^69 = 1 (odd,
    // kept), rebased; the zero candidate loses the finding up front.
    assert_eq!(as_int(field(&witness, "a")), Some(&BigInt::from(1)));
    assert_eq!(field(&witness, "t"), &Value::Int(BigInt::from(0)));
    assert_eq!(attempts, 6);
}

/// A negative magnitude descends toward zero by the same powers of two,
/// keeping its sign: `-8 → skip → -4 → -2 → -1`, never crossing into 0 or a
/// positive value.
#[test]
fn negative_descent_keeps_the_sign_and_never_reaches_zero() {
    let start = record([
        big("-1125899906842625"), // -(2^70 + 1), odd
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    // The finding signature needs a negative, odd `a`; anything else loses it.
    let kept = |value: &Value| -> Result<bool, &'static str> {
        Ok(
            matches!(field(value, "a"), Value::Int(n) if n.sign() == Sign::Minus
            && n.magnitude().bit(0)),
        )
    };

    let mut shrinker = Shrinker::new(start, &FIELDS, &OPTIONAL).expect("a slice record");
    let outcome = drive(&mut shrinker, kept);

    let Outcome::Reduced { attempts, witness } = outcome else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    // Pass 1: a:0 rejected (1), descent lands on -1 ((2^70+1) - 2^70 = 1)
    // and is kept (2); then t:{none} is tried on the optional, now-zero t
    // and kept (3) because the signature only guards `a`. Pass 2 retries
    // a:0 once (4) and keeps nothing else. A negative magnitude is never
    // driven through zero.
    assert_eq!(field(&witness, "a"), &big("-1"));
    assert_eq!(field(&witness, "t"), &Value::None);
    assert_eq!(attempts, 4);
}

/// An optional field tries `none` before `0`, and the pass restarts from the
/// first field until a whole pass keeps nothing.
#[test]
fn optional_none_is_tried_before_zero_and_passes_restart_until_stable() {
    let start = record([zero(), zero(), big("2"), Value::None, Value::None, big("4")]);
    let kept = |value: &Value| -> Result<bool, &'static str> {
        let (class, _, _) = observe(value);
        Ok(class.is_some())
    };

    let mut shrinker = Shrinker::new(start, &FIELDS, &OPTIONAL).expect("a slice record");
    let outcome = drive(&mut shrinker, kept);

    let witness = record([
        zero(),
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    let Outcome::Reduced {
        attempts,
        witness: reduced,
    } = outcome
    else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    assert_eq!(reduced, witness);
    // First pass: s:none, s:0, s:1 all lose the class while t is 4; t:none
    // loses it, t:0 keeps it. Second pass: s:none now keeps it. Third pass:
    // nothing does.
    assert_eq!(attempts, 8);
}

/// The first incident stops the whole shrink, returning what was reached.
#[test]
fn an_incident_aborts_with_the_witness_so_far() {
    let start = record([
        big("8"),
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    let mut asked = 0usize;
    let mut shrinker = Shrinker::new(start.clone(), &FIELDS, &OPTIONAL).expect("a slice record");
    let outcome = drive(&mut shrinker, |_value| {
        asked += 1;
        if asked == 1 {
            Err("the driver did not answer in time")
        } else {
            unreachable!("the shrink stops at the first incident");
        }
    });

    let Outcome::Interrupted {
        attempts,
        witness_so_far,
    } = outcome
    else {
        panic!("expected an interrupted shrink, got {outcome:?}");
    };
    assert_eq!(attempts, 1);
    assert_eq!(witness_so_far, start);
}

/// An incident after an acceptance keeps the acceptance.
#[test]
fn an_incident_after_an_acceptance_keeps_what_was_reached() {
    let start = record([
        big("8"),
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    let kept = |value: &Value| -> bool {
        matches!(field(value, "a"), Value::Int(n) if n.sign() == Sign::NoSign)
            && matches!(field(value, "t"), Value::Int(_))
    };
    let mut asked = 0usize;
    let mut shrinker = Shrinker::new(start, &FIELDS, &OPTIONAL).expect("a slice record");
    let outcome = drive(&mut shrinker, |value| {
        asked += 1;
        match asked {
            1 => Ok(kept(value)), // a:0 keeps the finding
            2 => Ok(kept(value)), // t:none loses it
            3 => Err("the lean adapter was killed by a signal"),
            _ => unreachable!("the shrink stops at the first incident"),
        }
    });

    let Outcome::Interrupted {
        attempts,
        witness_so_far,
    } = outcome
    else {
        panic!("expected an interrupted shrink, got {outcome:?}");
    };
    assert_eq!(attempts, 3);
    assert_eq!(field(&witness_so_far, "a"), &Value::Int(BigInt::from(0)));
}

/// A witness that is already minimal asks one pass and stops: termination
/// without any acceptance.
#[test]
fn a_minimal_witness_stops_after_one_unchanged_pass() {
    let start = record([
        zero(),
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    let signature = Signature::of(&start);

    let mut shrinker = Shrinker::new(start.clone(), &FIELDS, &OPTIONAL).expect("a slice record");
    let outcome = drive(&mut shrinker, |value| Ok(signature.keeps(value)));

    let Outcome::Reduced { attempts, witness } = outcome else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    assert_eq!(witness, start);
    // One pass, one candidate: t:none, which would lose the zero step.
    assert_eq!(attempts, 1);
}

/// A bare integer shrinks as one atom, outside any record.
#[test]
fn a_bare_integer_shrinks_as_one_atom() {
    let start = Value::Int("1180591620717411303425".parse().expect("2^70 + 1"));
    let odd = |value: &Value| -> Result<bool, &'static str> {
        Ok(
            matches!(value, Value::Int(n) if (n.magnitude() & BigUint::from(1u8)) == BigUint::from(1u8)),
        )
    };

    let mut shrinker = Shrinker::new(start.clone(), &[], &[]).expect("no fields for a bare value");
    let outcome = drive(&mut shrinker, odd);

    let Outcome::Reduced { attempts, witness } = outcome else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    assert_eq!(witness, Value::Int(BigInt::from(1)));
    assert_eq!(attempts, 3);
}

/// Atoms with no smaller candidate ask no candidates at all.
#[test]
fn atoms_with_no_smaller_candidate_ask_nothing() {
    for start in [Value::None, Value::Bool(true), big("0")] {
        let mut shrinker =
            Shrinker::new(start.clone(), &[], &[]).expect("no fields for a bare value");
        let outcome = drive(&mut shrinker, |_| Ok(true));
        assert_eq!(
            outcome,
            Outcome::Reduced {
                attempts: 0,
                witness: start.clone()
            },
            "nothing to ask of {start:?}",
        );
    }
}

/// List atoms: drop the last element, then the halving ladder, then empty.
#[test]
fn list_atoms_drop_the_tail_halve_then_empty() {
    let start = Value::List((1..=6).map(|n| Value::Int(BigInt::from(n))).collect());
    let kept = |value: &Value| -> Result<bool, &'static str> {
        Ok(matches!(value, Value::List(items) if items.len() == 2))
    };

    let mut shrinker = Shrinker::new(start.clone(), &[], &[]).expect("no fields for a bare value");
    let outcome = drive(&mut shrinker, kept);

    let expected = Value::List(vec![
        Value::Int(BigInt::from(1)),
        Value::Int(BigInt::from(2)),
    ]);
    let Outcome::Reduced { attempts, witness } = outcome else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    assert_eq!(witness, expected);
    // First pass: drop-last (5), halve (3), halve (2, kept), halve (1),
    // empty; second pass: drop-last (1), empty.
    assert_eq!(attempts, 7);
    assert_ne!(witness, start);
}

/// Text atoms: empty first, then the halving ladder over prefixes.
#[test]
fn text_atoms_try_empty_then_halving_prefixes() {
    let start = Value::Str("abcdef".to_string());
    let kept = |value: &Value| -> Result<bool, &'static str> {
        Ok(matches!(value, Value::Str(text)
            if (1..=2).contains(&text.chars().count())))
    };

    let mut shrinker = Shrinker::new(start.clone(), &[], &[]).expect("no fields for a bare value");
    let outcome = drive(&mut shrinker, kept);

    let Outcome::Reduced { attempts, witness } = outcome else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    assert_eq!(witness, Value::Str("a".to_string()));
    // First pass: empty, "abc", "ab" (kept), "a" (kept); second pass: empty.
    assert_eq!(attempts, 5);
}

/// Bytes atoms shrink like text, over byte prefixes.
#[test]
fn bytes_atoms_try_empty_then_halving_prefixes() {
    let start = Value::Bytes(vec![0xde, 0xad, 0xbe, 0xef, 0x01, 0x02]);
    let kept = |value: &Value| -> Result<bool, &'static str> {
        Ok(matches!(value, Value::Bytes(bytes) if (1..=2).contains(&bytes.len())))
    };

    let mut shrinker = Shrinker::new(start.clone(), &[], &[]).expect("no fields for a bare value");
    let outcome = drive(&mut shrinker, kept);

    let Outcome::Reduced { attempts, witness } = outcome else {
        panic!("expected a reduced witness, got {outcome:?}");
    };
    assert_eq!(witness, Value::Bytes(vec![0xde]));
    assert_eq!(attempts, 5);
}

/// The field list must name exactly the record's fields, once each, and a
/// non-record value takes no fields at all.
#[test]
fn the_field_list_must_match_the_value() {
    let slice = record([
        zero(),
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    assert!(Shrinker::new(slice.clone(), &FIELDS, &OPTIONAL).is_ok());
    assert!(Shrinker::new(slice.clone(), &["a", "b"], &OPTIONAL).is_err());
    assert!(Shrinker::new(slice, &["a", "b", "s", "u", "v", "a"], &OPTIONAL).is_err());
    assert!(Shrinker::new(Value::Bool(true), &["a"], &[]).is_err());
    assert!(Shrinker::new(Value::Bool(true), &[], &[]).is_ok());
}

/// A record's unknown optional names are ignored, as the pilot's `OPTIONAL`
/// set spans every unit while each unit names its own fields.
#[test]
fn unknown_optional_names_are_ignored() {
    let slice = record([
        zero(),
        zero(),
        Value::None,
        Value::None,
        Value::None,
        zero(),
    ]);
    let signature = Signature::of(&slice);
    let mut shrinker = Shrinker::new(slice.clone(), &FIELDS, &["s", "u", "v", "t", "n"])
        .expect("unknown optional names are ignored");
    let outcome = drive(&mut shrinker, |value| Ok(signature.keeps(value)));
    assert_eq!(
        outcome,
        Outcome::Reduced {
            attempts: 1,
            witness: slice
        },
        "only t:none is asked, and it loses the zero step",
    );
}

/// The candidate sequence follows the caller's field order — the pilot
/// iterates `FIELDS[unit]` — while each candidate keeps the record's own
/// wire order.
#[test]
fn candidates_follow_the_callers_order_not_the_wire_order() {
    // Same finding, same atoms as the recorded reduction, but the record's
    // wire order is t, a, s, u, v, b; the traversal stays a, b, s, u, v, t.
    let wire = ["t", "a", "s", "u", "v", "b"];
    let values = [
        zero(),                        // t: the slice step driving the finding
        big("1180591620717411303424"), // a: 2^70
        big("36893488147419103232"),   // s: 2^65
        big("295147905179352825856"),  // u: 2^68
        big("147573952589676412928"),  // v: 2^67
        big("590295810358705651712"),  // b: 2^69
    ];
    let start = Value::record(
        wire.iter()
            .map(|name| name.to_string())
            .zip(values)
            .collect(),
    )
    .expect("unique field names");
    let signature = Signature::of(&start);
    assert_eq!(signature.class.as_deref(), Some(FINDING_CLASS));

    let asked: RefCell<Vec<String>> = RefCell::default();
    let mut shrinker = Shrinker::new(start.clone(), &FIELDS, &OPTIONAL).expect("a slice record");
    let mut before = atoms(shrinker.best());
    while let Some(candidate) = shrinker.next_candidate() {
        let candidate_atoms = atoms(candidate);
        let kept = signature.keeps(candidate);
        if kept {
            shrinker.accept();
        } else {
            shrinker.reject();
        }
        let changed = FIELDS
            .iter()
            .copied()
            .find(|name| {
                let (_, atom) = candidate_atoms
                    .iter()
                    .find(|(key, _)| key == name)
                    .expect("the field exists");
                let (_, previous) = before
                    .iter()
                    .find(|(key, _)| key == name)
                    .expect("the field exists");
                atom != previous
            })
            .expect("each candidate changes exactly one field");
        asked.borrow_mut().push(changed.to_string());
        before = atoms(shrinker.best());
    }
    let Outcome::Reduced { attempts, witness } = shrinker.outcome().expect("a finished shrink")
    else {
        unreachable!("the shrink was not interrupted");
    };
    // a, b, s, u, v kept in the caller's order; t:none loses the zero step
    // and is asked once per pass — in the caller's order, whatever the wire
    // order says.
    assert_eq!(asked.into_inner(), ["a", "b", "s", "u", "v", "t", "t"]);
    assert_eq!(attempts, 7);
    let witness_expected = Value::record(
        wire.iter()
            .map(|name| name.to_string())
            .zip([
                zero(),
                zero(),
                Value::None,
                Value::None,
                Value::None,
                zero(),
            ])
            .collect(),
    )
    .expect("unique field names");
    assert_eq!(witness, witness_expected);
    assert_eq!(
        to_pilot_line(&witness),
        to_pilot_line(&witness_expected),
        "the witness keeps the record's wire order: {}",
        to_pilot_line(&witness),
    );
}
