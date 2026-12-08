//! Value shrinking: structural test-case reduction over tagged values,
//! with the acceptance predicate left to the caller.
//!
//! The split is the pilot's, minus the I/O. This module walks a value's atoms
//! and produces one candidate at a time; the caller decides, with its
//! workers, whether a candidate is kept. Nothing here blocks on a process.
//! The pilot's `try_atom` asks the generator's `check`, both sides' `run`,
//! `check_q` where the table wants it, and `classify`; the shrinker only
//! hears `accept`, `reject`, or `incident`.
//!
//! # The caller's predicate
//!
//! Before shrinking, the caller settles the pilot's statuses that never
//! enter the loop, from data only it has:
//!
//! - `quarantined`: the original's fingerprint is in the caller's quarantine
//!   set (the pilot hashes the row's JSON; the caller may hash anything).
//! - `infrastructure`: the generator's `check` of the original failed to
//!   answer — a worker failure, not a result about the theorem.
//! - `outside_restrictions`: a restriction of kind `documented` or `budget`
//!   does not hold of the original. Ids and kinds come from the generator's
//!   `describe`, restricted to the unit.
//! - `not_a_public_output`: the original's verdict is
//!   `covered_setup_rejection` — the original refused the input at setup, so
//!   there is no public output whose reduction could mean anything.
//!
//! Then, for each candidate [`Shrinker::next_candidate`] produces, the
//! pilot's acceptance test, in its order:
//!
//! ```text
//! Before any worker request: skip the candidate when it fails the caller's
//!   input gate or is in the caller's quarantine set — the pilot's try_atom
//!   returns there, before counting anything. Answer reject.
//! GeneratorRequest::Check { unit, value }
//!   -> a Holds reply whose key set is not exactly the applicable
//!      restriction ids is not an answer but the pilot's incident
//!      (invalid_restriction_check), which aborts the whole shrink;
//!   -> otherwise the bits must equal the original's exactly: every
//!      applicable restriction id, true and false alike.
//! Request::Run to the original and to Lean;
//!   Request::CheckQ when neither side rejected.
//! classify(...) -> keep the candidate only when (finding_class, q)
//!   equals the original's.
//! ```
//!
//! The shrinker needs none of that: [`Shrinker::accept`] and
//! [`Shrinker::reject`] are its whole vocabulary, plus
//! [`Shrinker::incident`]. A worker failure at any point aborts the shrink
//! the way the pilot's does — the loop stops and reports what it had
//! reached, an [`Outcome::Interrupted`], with no verdict about the theorem.
//!
//! # Candidate order
//!
//! Within one pass, fields are visited in the caller's order (the pilot's
//! `FIELDS[unit]`), each field's atom offering its own moves; the record's
//! own field order on the wire is kept when a candidate is built, as the
//! pilot's dict update keeps it. For an integer atom, exactly the pilot's
//! order: `none` first when the field is optional, then `0`, then the
//! powers-of-two descent — subtract `2^shift` from the magnitude, starting
//! at the magnitude's top bit and walking down; each acceptance re-bases the
//! magnitude on the accepted value and the descent keeps walking smaller
//! shifts, so a large magnitude moves toward zero while still reaching a
//! boundary such as `2^63` rather than stopping at `2^64`. A `none` atom,
//! a `bool`, or a `float` offers nothing (for a `bool` no smaller value is
//! named by any recorded target; `0.0` versus `-0.0` is not a smaller
//! answer). These are extensions for atoms the pilot's targets never
//! produce, designed by the same rules: a list or tuple tries dropping the
//! last element, then keeps the first half of what remains — the ladder
//! re-based on each acceptance, stepped down on each rejection — and then
//! the empty collection; text and bytes try the empty value first, then the
//! same halving ladder over prefixes. A nested record is not descended
//! into: no recorded input has one.
//!
//! When a pass ends and something was kept, the pass restarts from the
//! first field against the updated best — the pilot's `while changed`
//! loop — and the shrink stops after the first pass that keeps nothing.
//!
//! # Attempts
//!
//! [`Shrinker::attempts`] counts the candidates produced — one per answer a
//! [`Shrinker::next_candidate`] call owes. The pilot's `attempts` counts a
//! candidate only from the point its workers see it: `try_atom` checks the
//! input gate and the quarantine set first and returns before
//! `attempts += 1`, so a candidate the caller skips at its gate is not a
//! pilot attempt, though this shrinker counts it. Moves the shrinker never
//! emits — a descent step past the magnitude's top bit, the pilot's
//! `k > 0` guard — are not attempts in either. For target A's recorded
//! units the two counts agree, because shrinking never raises an integer's
//! magnitude and so no candidate can newly violate the 256-bit budget; a
//! caller whose gate can still fire (the `search` budget can, through a
//! stop moved past the start) keeps its own count of gated candidates to
//! reproduce a pilot attempt count exactly.
//!
//! # Statuses
//!
//! [`Outcome`] names the two statuses the pilot's loop itself can reach:
//! `reduced` and `interrupted`. The other pilot statuses are caller-side
//! decisions, listed above; the shrinker exposes what they need —
//! [`Shrinker::best`] is the witness reached so far, and the original's
//! restriction bits and verdict come from the caller's own `check` and
//! observation of the original.

use std::collections::BTreeSet;

use num_bigint::{BigInt, BigUint, Sign};

use crate::value::Value;

/// A resumable candidate generator for one value's shrink.
///
/// Constructed with the original value, the order to visit a record's
/// fields in, and which of those fields may be `{"none": null}`; the field
/// list must name exactly the record's fields, once each. A non-record
/// value shrinks as one atom, with no field list. See the [module](self)
/// documentation for the caller's protocol and the pilot's statuses.
pub struct Shrinker {
    best: Value,
    /// Where each visited atom lives: a record field by name, or the value
    /// itself.
    slots: Vec<Slot>,
    optional: BTreeSet<String>,
    /// Where the walk stands.
    at: At,
    /// A candidate was kept in the current pass, so the pass restarts.
    changed: bool,
    attempts: u64,
    /// The candidate `next_candidate` produced, until it is answered.
    candidate: Option<Value>,
    /// The walk ended without an incident: the value is fully shrunk.
    finished: bool,
    /// The caller reported an incident: the shrink stopped where it stood.
    aborted: bool,
}

struct Slot {
    /// A record field's name, or `None` for a bare value.
    name: Option<String>,
}

/// Where the walk stands: about to enter a slot, inside a slot's moves, or
/// done.
enum At {
    Entry(usize),
    Stage(usize, Stage),
    Done,
}

/// One move within a slot's visit.
#[derive(Clone)]
enum Stage {
    /// The field is optional: try `none` first, as the pilot does.
    OptionalNone,
    /// An integer: try zero before the descent, as the pilot does.
    IntZero,
    /// An integer's powers-of-two descent: subtract `1 << shift` from the
    /// magnitude, from the top bit down, re-based on each acceptance.
    IntDescent {
        magnitude: BigUint,
        negative: bool,
        shift: u64,
    },
    /// A list or tuple: drop the last element.
    DropLast,
    /// A list, tuple, string, or bytes: keep the first `take` items or
    /// characters — the halving ladder.
    HalvePrefix { take: usize },
    /// An empty collection: `[]`, `""`, or empty bytes.
    Empty,
}

/// What the shrink made of the value, in the pilot's words.
///
/// The pilot's other statuses — `quarantined`, `infrastructure`,
/// `outside_restrictions`, `not_a_public_output` — are decided by the caller
/// before shrinking; see the [module](self) documentation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// No candidate kept the signature, and the best value survives.
    Reduced {
        attempts: u64,
        /// The smallest value that still produces the original's verdict.
        witness: Value,
    },
    /// A worker failed mid-shrink. This says nothing about the theorem.
    Interrupted {
        attempts: u64,
        /// The best value reached before the incident.
        witness_so_far: Value,
    },
}

impl Shrinker {
    /// Starts a shrink from `initial`.
    ///
    /// `fields` is the order to visit a record's fields in — the pilot's
    /// `FIELDS[unit]` — and must name exactly the record's fields, once
    /// each; `optional` names the fields that may hold `{"none": null}` (the
    /// pilot's `OPTIONAL`; names the value does not have are ignored, as the
    /// pilot's one `OPTIONAL` set spans every unit). A non-record value
    /// shrinks as one atom and takes an empty `fields`.
    pub fn new(initial: Value, fields: &[&str], optional: &[&str]) -> Result<Shrinker, String> {
        let optional: BTreeSet<String> = optional.iter().map(|name| name.to_string()).collect();
        let slots = match &initial {
            Value::Record(record_fields) => {
                if fields.len() != record_fields.len() {
                    return Err(format!(
                        "the field list names {} fields, the record has {}",
                        fields.len(),
                        record_fields.len(),
                    ));
                }
                let mut slots = Vec::with_capacity(fields.len());
                for &name in fields {
                    if slots
                        .iter()
                        .any(|slot: &Slot| slot.name.as_deref() == Some(name))
                    {
                        return Err(format!("the field list repeats {name:?}"));
                    }
                    if !record_fields.iter().any(|(key, _)| key == name) {
                        return Err(format!("the record has no field {name:?}"));
                    }
                    slots.push(Slot {
                        name: Some(name.to_string()),
                    });
                }
                slots
            }
            _ => {
                if !fields.is_empty() {
                    return Err(
                        "a non-record value shrinks as one atom: the field list must be empty"
                            .to_string(),
                    );
                }
                vec![Slot { name: None }]
            }
        };
        Ok(Shrinker {
            best: initial,
            slots,
            optional,
            at: At::Entry(0),
            changed: false,
            attempts: 0,
            candidate: None,
            finished: false,
            aborted: false,
        })
    }

    /// The next candidate to put to the predicate, or `None` when the value
    /// is fully shrunk. Counts one attempt.
    ///
    /// The candidate is a value in the message format, built from the best
    /// value so far; the caller answers with [`Shrinker::accept`],
    /// [`Shrinker::reject`], or — on a worker failure —
    /// [`Shrinker::incident`].
    pub fn next_candidate(&mut self) -> Option<&Value> {
        debug_assert!(
            self.candidate.is_none(),
            "answer the pending candidate before asking for the next one"
        );
        if self.finished || self.aborted {
            return None;
        }
        loop {
            let (index, stage) = match &self.at {
                At::Done => {
                    self.finished = true;
                    return None;
                }
                At::Entry(index) => (*index, None),
                At::Stage(index, stage) => (*index, Some(stage.clone())),
            };
            if stage.is_none() && index == self.slots.len() {
                // The pass is over: restart it if something was kept, else stop.
                if self.changed {
                    self.changed = false;
                    self.at = At::Entry(0);
                } else {
                    self.at = At::Done;
                }
                continue;
            }
            let atom = atom_of(&self.best, &self.slots[index]);
            let Some(stage) =
                stage.or_else(|| entry_stage(atom, &self.optional, &self.slots[index]))
            else {
                self.at = At::Entry(index + 1);
                continue;
            };
            match candidate_for(atom, &stage) {
                Some(candidate) => {
                    self.at = At::Stage(index, stage);
                    self.candidate = Some(self.rebuild(index, candidate));
                    self.attempts += 1;
                    return Some(self.candidate.as_ref().expect("just stored"));
                }
                None => {
                    // A move with no candidate here — a descent step past the
                    // magnitude's top bit — is skipped without an attempt,
                    // exactly as the pilot's `k > 0` guard skips it.
                    self.at = reject_stage(atom, index, stage);
                }
            }
        }
    }

    /// The candidate just produced kept the original's verdict.
    pub fn accept(&mut self) {
        let candidate = self
            .candidate
            .take()
            .expect("accept without a candidate to answer");
        self.best = candidate;
        self.changed = true;
        let (index, stage) = self.take_stage();
        self.at = match stage {
            Stage::IntDescent { shift, .. } => {
                // Re-base the descent on the accepted value and keep walking
                // smaller shifts within the same visit, as the pilot does.
                let accepted = atom_of(&self.best, &self.slots[index]);
                let Value::Int(k) = accepted else {
                    unreachable!("an accepted descent candidate is an integer");
                };
                let magnitude = k.magnitude().clone();
                let negative = k.sign() == Sign::Minus;
                if shift == 0 {
                    At::Entry(index + 1)
                } else {
                    At::Stage(
                        index,
                        Stage::IntDescent {
                            magnitude,
                            negative,
                            shift: shift - 1,
                        },
                    )
                }
            }
            Stage::HalvePrefix { take } => {
                after_halve(atom_of(&self.best, &self.slots[index]), index, take)
            }
            // `none`, zero, a dropped tail, and the empty collection are each
            // single moves; the next move comes with the next field, or with
            // the restarted pass.
            _ => At::Entry(index + 1),
        };
    }

    /// The candidate just produced did not keep the original's verdict.
    pub fn reject(&mut self) {
        self.candidate = None;
        let (index, stage) = self.take_stage();
        let atom = atom_of(&self.best, &self.slots[index]);
        self.at = reject_stage(atom, index, stage);
    }

    /// A worker failed on the candidate just produced. The shrink stops
    /// where it stood, an [`Outcome::Interrupted`], like the pilot's.
    pub fn incident(&mut self) {
        self.candidate = None;
        self.aborted = true;
    }

    /// The best value so far: the original until a candidate is accepted.
    pub fn best(&self) -> &Value {
        &self.best
    }

    /// How many candidates the predicate was asked about.
    pub fn attempts(&self) -> u64 {
        self.attempts
    }

    /// What the shrink reached, once [`Shrinker::next_candidate`] has said
    /// the walk is over or [`Shrinker::incident`] has aborted it.
    pub fn outcome(&self) -> Option<Outcome> {
        if self.aborted {
            Some(Outcome::Interrupted {
                attempts: self.attempts,
                witness_so_far: self.best.clone(),
            })
        } else if self.finished {
            Some(Outcome::Reduced {
                attempts: self.attempts,
                witness: self.best.clone(),
            })
        } else {
            None
        }
    }

    /// Takes the stage out, leaving `Done` until the caller's answer is
    /// applied.
    fn take_stage(&mut self) -> (usize, Stage) {
        match std::mem::replace(&mut self.at, At::Done) {
            At::Stage(index, stage) => (index, stage),
            _ => unreachable!("answering a candidate implies a visit in progress"),
        }
    }

    /// Builds the full candidate value: the atom, or the record with the
    /// atom in its field, in the record's own wire order.
    fn rebuild(&self, index: usize, atom: Value) -> Value {
        let Some(name) = &self.slots[index].name else {
            return atom;
        };
        let Value::Record(fields) = &self.best else {
            unreachable!("a named slot implies a record");
        };
        let rebuilt = fields
            .iter()
            .map(|(key, value)| {
                let value = if key == name.as_str() {
                    atom.clone()
                } else {
                    value.clone()
                };
                (key.to_string(), value)
            })
            .collect();
        Value::record(rebuilt).expect("rebuilding keeps the unique keys")
    }
}

/// The atom a slot's visit looks at: a record field's value, or the whole
/// value itself.
fn atom_of<'a>(best: &'a Value, slot: &'a Slot) -> &'a Value {
    match &slot.name {
        Some(name) => match best {
            Value::Record(fields) => fields
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, atom)| atom)
                .expect("the field list named only record fields"),
            _ => unreachable!("a named slot implies a record"),
        },
        None => best,
    }
}

/// What shape an atom is, for choosing its moves.
#[derive(Clone)]
enum Shape {
    None_,
    Bool,
    Float,
    Record,
    IntZero,
    /// A nonzero integer: magnitude and sign, for the descent.
    Int {
        magnitude: BigUint,
        negative: bool,
    },
    /// A list or tuple, with its length.
    Items(usize),
    /// Text, with its length in characters.
    Text(usize),
    /// Bytes, with its length.
    Bytes(usize),
}

impl Shape {
    fn of(atom: &Value) -> Shape {
        match atom {
            Value::None => Shape::None_,
            Value::Bool(_) => Shape::Bool,
            Value::Float(_) => Shape::Float,
            Value::Record(_) => Shape::Record,
            Value::Int(n) if n.sign() == Sign::NoSign => Shape::IntZero,
            Value::Int(n) => Shape::Int {
                magnitude: n.magnitude().clone(),
                negative: n.sign() == Sign::Minus,
            },
            Value::List(items) => Shape::Items(items.len()),
            Value::Tuple(items) => Shape::Items(items.len()),
            Value::Str(text) => Shape::Text(text.chars().count()),
            Value::Bytes(bytes) => Shape::Bytes(bytes.len()),
        }
    }
}

/// A slot's first move: `none` when the field is optional, then the atom's
/// own moves. `None` when the atom has nothing smaller.
fn entry_stage(atom: &Value, optional: &BTreeSet<String>, slot: &Slot) -> Option<Stage> {
    let shape_optional = slot
        .name
        .as_ref()
        .is_some_and(|name| optional.contains(name));
    if shape_optional && !matches!(atom, Value::None) {
        return Some(Stage::OptionalNone);
    }
    plain_stage(&Shape::of(atom))
}

/// The moves an atom has besides the optional `none`: the pilot asks for
/// ints only, its targets having no other atoms.
fn plain_stage(shape: &Shape) -> Option<Stage> {
    match shape {
        Shape::Int { .. } => Some(Stage::IntZero),
        Shape::Items(len) if *len >= 2 => Some(Stage::DropLast),
        Shape::Items(1) => Some(Stage::Empty),
        Shape::Text(len) | Shape::Bytes(len) if *len >= 1 => Some(Stage::Empty),
        _ => None,
    }
}

/// The candidate a move produces, or `None` for a move with no candidate
/// here (a descent step past the magnitude's top bit).
fn candidate_for(atom: &Value, stage: &Stage) -> Option<Value> {
    match stage {
        Stage::OptionalNone => Some(Value::None),
        Stage::IntZero => Some(Value::Int(BigInt::from(0))),
        Stage::IntDescent {
            magnitude,
            negative,
            shift,
        } => {
            // The pilot's guard: `k = mag - (1 << shift)` is asked only when
            // it is still positive.
            if *shift >= magnitude.bits() {
                return None;
            }
            let k = magnitude - (BigUint::from(1u8) << *shift);
            if k.bits() == 0 {
                return None;
            }
            let sign = if *negative { Sign::Minus } else { Sign::Plus };
            Some(Value::Int(BigInt::from_biguint(sign, k)))
        }
        Stage::DropLast => match atom {
            Value::List(items) => Some(Value::List(items[..items.len() - 1].to_vec())),
            Value::Tuple(items) => Some(Value::Tuple(items[..items.len() - 1].to_vec())),
            _ => unreachable!("DropLast follows a list or tuple"),
        },
        Stage::HalvePrefix { take } => match atom {
            Value::List(items) => Some(Value::List(items[..*take].to_vec())),
            Value::Tuple(items) => Some(Value::Tuple(items[..*take].to_vec())),
            Value::Str(text) => Some(Value::Str(text.chars().take(*take).collect())),
            Value::Bytes(bytes) => Some(Value::Bytes(bytes[..*take].to_vec())),
            _ => unreachable!("HalvePrefix follows a sequence, text, or bytes"),
        },
        Stage::Empty => match atom {
            Value::List(_) => Some(Value::List(Vec::new())),
            Value::Tuple(_) => Some(Value::Tuple(Vec::new())),
            Value::Str(_) => Some(Value::Str(String::new())),
            Value::Bytes(_) => Some(Value::Bytes(Vec::new())),
            _ => unreachable!("Empty follows a sequence, text, or bytes"),
        },
    }
}

/// Where the halving ladder goes next: down another halving, or — when it
/// has run out — to the next field. A list or tuple still owes the empty
/// collection after its ladder; text and bytes tried empty before theirs.
fn after_halve(atom: &Value, index: usize, take: usize) -> At {
    let shorter = take.div_ceil(2);
    if shorter == take {
        match Shape::of(atom) {
            Shape::Items(_) => At::Stage(index, Stage::Empty),
            _ => At::Entry(index + 1),
        }
    } else {
        At::Stage(index, Stage::HalvePrefix { take: shorter })
    }
}

/// The next position after a rejected candidate — or after a move that has
/// no candidate here: the next move within the visit, or the next field.
fn reject_stage(atom: &Value, index: usize, stage: Stage) -> At {
    let next_slot = || At::Entry(index + 1);
    let shape = Shape::of(atom);
    match stage {
        Stage::OptionalNone => {
            plain_stage(&shape).map_or(next_slot(), |stage| At::Stage(index, stage))
        }
        Stage::IntZero => match shape {
            Shape::Int {
                magnitude,
                negative,
            } => {
                let shift = magnitude.bits() - 1;
                At::Stage(
                    index,
                    Stage::IntDescent {
                        magnitude,
                        negative,
                        shift,
                    },
                )
            }
            _ => unreachable!("IntZero follows a nonzero integer"),
        },
        Stage::IntDescent {
            magnitude,
            negative,
            shift,
        } => {
            if shift == 0 {
                next_slot()
            } else {
                At::Stage(
                    index,
                    Stage::IntDescent {
                        magnitude,
                        negative,
                        shift: shift - 1,
                    },
                )
            }
        }
        Stage::DropLast => {
            // One below the halving ladder keeps a prefix the ladder cannot
            // name for short collections, so the ladder starts at four.
            match shape {
                Shape::Items(len) if len >= 4 => At::Stage(
                    index,
                    Stage::HalvePrefix {
                        take: len.div_ceil(2),
                    },
                ),
                _ => At::Stage(index, Stage::Empty),
            }
        }
        Stage::HalvePrefix { take } => after_halve(atom, index, take),
        Stage::Empty => match shape {
            // Text tries empty first, so the halving ladder follows it.
            Shape::Text(len) | Shape::Bytes(len) if len >= 2 => At::Stage(
                index,
                Stage::HalvePrefix {
                    take: len.div_ceil(2),
                },
            ),
            _ => next_slot(),
        },
    }
}
