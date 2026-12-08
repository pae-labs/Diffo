/-
The message format's tagged values on the Lean side: one encoding per value,
and a decoder that refuses anything else instead of guessing
(docs/system-design.md, "The message format"). Integers travel as decimal
strings because JSON numbers lose precision past 2^53.
-/
import Lean.Data.Json

namespace Diffo

open Lean

/-- Tagged values exchanged by the Lean worker. Lists and tuples have distinct tags. -/
inductive Value where
  | integer (x : Int)
  | boolean (x : Bool)
  | text (s : String)
  | nilValue
  | list (xs : List Value)
  | tuple (xs : List Value)
  | record (fields : List (String × Value))
  deriving Inhabited, BEq, Repr

/-- One step of the worker protocol: the error text is the reply's
`protocol_error`. -/
abbrev Protocol := Except String

/-- `{"key": value}` — exactly one tag per value. -/
def tagged (key : String) (value : Json) : Json := Json.mkObj [(key, value)]

/-- The single entry of a one-key object; anything else is refused. -/
def oneField (j : Json) : Protocol (String × Json) := do
  let obj ← j.getObj?
  let [entry] := obj.toList | throw "expected a single-key object"
  return entry

/-- Decode one tagged value.

Canonical decimal integers only: a JSON number is refused, and so is any
spelling a re-encoded integer would not reproduce. A tagged value has exactly
one tag, `none` is null, and an unknown tag is a protocol error naming it.
Matches the wire validation rules of `diffo-core`. -/
partial def decode (j : Json) : Protocol Value := do
  let (key, v) ← oneField j
  match key with
  | "int" =>
    let s ← v.getStr?
    let some x := s.toInt? | throw "expected a decimal integer string"
    unless toString x == s do throw "noncanonical decimal integer"
    return .integer x
  | "bool" => return .boolean (← v.getBool?)
  | "str" => return .text (← v.getStr?)
  | "none" =>
    unless v == Json.null do throw "expected null for none"
    return .nilValue
  | "list" => return .list (← (← v.getArr?).toList.mapM decode)
  | "tuple" => return .tuple (← (← v.getArr?).toList.mapM decode)
  | "record" =>
    let fields ← (← v.getObj?).toList.mapM fun (k, val) => do return (k, ← decode val)
    return .record fields
  | _ => throw s!"unknown value tag: {key}"

mutual
/-- Encode one tagged value. -/
def encode : Value → Json
  | .integer x => tagged "int" (.str (toString x))
  | .boolean x => tagged "bool" (.bool x)
  | .text x => tagged "str" (.str x)
  | .nilValue => tagged "none" .null
  | .list xs => tagged "list" (.arr ((xs.map encode).toArray))
  | .tuple xs => tagged "tuple" (.arr ((xs.map encode).toArray))
  | .record fields => tagged "record" (Json.mkObj (encodeFields fields))

/-- The record's fields, encoded. A record field is a pair, so the recursion
over its value needs a second equation to stay structural (and reducible by
the kernel in proofs). -/
def encodeFields : List (String × Value) → List (String × Json)
  | [] => []
  | (key, v) :: rest => (key, encode v) :: encodeFields rest
end

end Diffo
