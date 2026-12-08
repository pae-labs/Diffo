import Lean.Data.Json
import PyLean.RangeSlice.Index
import PyLean.RangeSlice.RangeMisc
import PyLean.RangeSlice.Search
import PyLean.RangeSlice.Slice

namespace DiffoAdapter

open Lean PyLean PyLean.RangeSlice

inductive Value where
  | integer (x : Int)
  | boolean (x : Bool)
  | text (s : String)
  | nilValue
  | tuple (xs : List Value)
  | record (fields : List (String × Value))
  deriving Inhabited

abbrev Protocol := Except String

private def tagged (key : String) (value : Json) : Json := Json.mkObj [(key, value)]

private def oneField (j : Json) : Protocol (String × Json) := do
  let obj ← j.getObj?
  let [entry] := obj.toList | throw "expected a single-key object"
  return entry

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
  | "tuple" => return .tuple (← (← v.getArr?).toList.mapM decode)
  | "record" =>
    let fields ← (← v.getObj?).toList.mapM fun (k, val) => do return (k, ← decode val)
    return .record fields
  | _ => throw s!"unknown value tag: {key}"

partial def encode : Value → Json
  | .integer x => tagged "int" (.str (toString x))
  | .boolean x => tagged "bool" (.bool x)
  | .text x => tagged "str" (.str x)
  | .nilValue => tagged "none" .null
  | .tuple xs => tagged "tuple" (.arr ((xs.map encode).toArray))
  | .record fields => tagged "record" (Json.mkObj (fields.map fun (k, x) => (k, encode x)))

inductive Operation where
  | newRange | length | truth | get | search | slice | errors
  deriving BEq

private def operation : String → Protocol Operation
  | "PyLean.RangeSlice.rangeNewLength_proven" => .ok .newRange
  | "PyLean.RangeSlice.lenOverflow_proven" => .ok .length
  | "PyLean.RangeSlice.rangeBoolNonEmpty_proven" => .ok .truth
  | "PyLean.RangeSlice.getItemSeq_proven" => .ok .get
  | "PyLean.RangeSlice.searchTwin_proven" => .ok .search
  | "PyLean.RangeSlice.rangeSliceSeq_proven" => .ok .slice
  | "PyLean.RangeSlice.sliceErrors_proven" => .ok .errors
  | name => .error s!"unknown theorem: {name}"

inductive Call where
  | newRange | length | truth | get (i : Int) | search (x : Int)
  | slice (s : Slice) | errors (s : Slice) (n : Int)

structure Input where
  a : Int
  b : Int
  step : Option Int
  call : Call

private def asInt : Value → Option Int
  | .integer i => some i
  | _ => none

private def asOptInt : Value → Option (Option Int)
  | .integer i => some (some i)
  | .nilValue => some none
  | _ => none

-- A malformed tag is a protocol error. An otherwise valid tagged value outside the
-- input type is a type rejection. A wrong set of argument names is a schema error.
private def inputOf (op : Operation) (value : Value) : Protocol (Option Input) := do
  let .record fields := value | return none
  let extras := match op with
    | .get => ["i"] | .search => ["x"] | .slice => ["u", "v", "t"]
    | .errors => ["u", "v", "t", "n"] | _ => []
  let keys := ["a", "b", "s"] ++ extras
  unless keys.length == fields.length && keys.all (fun k => fields.lookup k |>.isSome) do
    throw "incorrect argument fields"
  return (do
    let intAt := fun k => (fields.lookup k).bind asInt
    let optAt := fun k => (fields.lookup k).bind asOptInt
    let sliceAt := fun () => do return (⟨← optAt "u", ← optAt "v", ← optAt "t"⟩ : Slice)
    let a ← intAt "a"
    let b ← intAt "b"
    let step ← optAt "s"
    let call ← match op with
      | .newRange => pure .newRange | .length => pure .length | .truth => pure .truth
      | .get => Call.get <$> intAt "i"
      | .search => Call.search <$> intAt "x"
      | .slice => Call.slice <$> sliceAt ()
      | .errors => Call.errors <$> sliceAt () <*> intAt "n"
    return ⟨a, b, step, call⟩ : Option Input)

private def excText (e : PyExc) : String := e.className ++ ": " ++ e.message

private def rangeValue (r : Range) : Value :=
  .tuple [.integer r.start, .integer r.stop, .integer r.step,
    if r.length ≤ ssizeMax then .integer r.length else .nilValue]

private def tripleValue : Int × Int × Int → Value
  | (a, b, c) => .tuple [.integer a, .integer b, .integer c]

private def nested (f : α → Value) : Py α → Value
  | .error e => .text (excText e)
  | .ok x => f x

private def result : Py Value → Json
  | .ok v => tagged "ok" (encode v)
  | .error e => tagged "error" (.str (excText e))

private def subclass (x : Int) : Obj := .intSub x "IntSubclass"

private def searchValues (r : Range) (x : Int) (o : Obj) : Py (List Value) := do
  let hook := eqHook x
  let contains ← (rangeContainsObj r o hook ()).1
  let count ← (rangeCountObj r o hook ()).1
  return [.boolean contains, .integer count, nested .integer (rangeIndexObj r o hook ()).1]

-- `r.Len L` is quantified, but has a unique executable witness for nonzero step
-- (`slow_isLen`, `isLen_unique`). Check WF separately, as the statements require.
private def wf (r : Range) : Bool :=
  decide (r.step ≠ 0 ∧ r.length = computeRangeLength r.start r.stop r.step)

private def lengthWitness (r : Range) : Int := computeRangeLengthSlow r.start r.stop r.step

private def admitted (r : Range) (call : Call) : Bool :=
  match call with
  | .newRange | .errors .. => true
  | .truth => wf r
  | .length | .get _ => wf r && r.length == lengthWitness r
  | .search x => wf r && r.length == lengthWitness r && (subclass x).exactIntOrBool.isNone
  | .slice s => wf r && r.length == lengthWitness r && s.step != some 0

-- Run the pinned operations, not the theorem RHS or upstream differential harness.
private def runOn (r : Range) : Call → Py Value
  | .newRange => .ok (rangeValue r)
  | .length => (rangeLength r).map .integer
  | .truth => .ok (.boolean (rangeBool r))
  | .get i => (computeRangeItem r i).map .integer
  | .search x => do
    let exact ← searchValues r x (.int x)
    let sub ← searchValues r x (subclass x)
    return .tuple (exact ++ sub)
  | .slice s => do
    let indices ← sliceIndices s (lengthWitness r)
    let sub ← computeSlice r s
    return .tuple [tripleValue indices, rangeValue sub]
  | .errors s n =>
    if n < 0 then (sliceIndices s n).map tripleValue
    else if s.step == some 0 then
      .ok (.tuple [nested tripleValue (sliceIndices s n),
        nested (fun xs => .tuple (xs.map .integer)) (listSlicePositions n s),
        nested rangeValue (computeSlice r s)])
    else .ok .nilValue

inductive Observation where
  | ok (v : Value)
  | error (msg : String)
  | rejected (reason : String)

private def observation (j : Json) : Protocol Observation := do
  let (key, data) ← oneField j
  match key with
  | "ok" => return .ok (← decode data)
  | "error" => return .error (← data.getStr?)
  | "rejected" => return .rejected (← data.getStr?)
  | _ => throw "invalid original reply"

private def verdict (b : Bool) : Json := tagged "q" (.str (if b then "holds" else "fails"))

private def unchecked (why : String) : Json := Json.mkObj [("q", "unchecked"), ("why", .str why)]

private def errorIs (obs : Observation) (e : PyExc) : Bool :=
  match obs with | .error msg => msg == excText e | _ => false

private def integerIs (obs : Observation) (n : Int) : Bool :=
  match obs with | .ok (.integer i) => i == n | _ => false

-- Length is an observation, not a field that Python exposes unconditionally.
-- Fail on visible contradictions before reporting an unobservable conjunct.
private def checkLength (observed : Value) (expected : Int) : Json :=
  match observed with
  | .integer l => verdict (l == expected && l ≤ ssizeMax)
  | .nilValue => if expected > ssizeMax then unchecked "stored length is not public when len overflows"
                 else verdict false
  | _ => verdict false

private def checkNew (input : Input) (obs : Observation) : Json :=
  if input.step == some 0 then verdict (errorIs obs (.valueError "range() arg 3 must not be zero"))
  else match obs with
  | .ok (.tuple [.integer a, .integer b, .integer step, len]) =>
    if a == input.a && b == input.b && step == input.step.getD 1 then
      checkLength len (computeRangeLengthSlow a b step)
    else verdict false
  | _ => verdict false

-- SearchTwin relates the two observed paths: it does not specify either count or
-- membership individually. A *different* exact-side error does not activate the
-- implication guarded by its specific range.index miss message.
private def checkSearch (obs : Observation) : Json :=
  match obs with
  | .ok (.tuple [.boolean hit, .integer count, idx, .boolean hit', .integer count', idx']) =>
    let agrees := match idx, idx' with
      | .integer k, .integer k' => decide (k ≤ ssizeMax) && k == k'
      | .integer k, .text msg => decide (k > ssizeMax) && msg == excText indexOverflow
      | .text msg, .text msg' => msg != "ValueError: range.index(x): x not in range" || msg' == excText notInSeq
      | .text msg, .integer _ => msg != "ValueError: range.index(x): x not in range"
      | _, _ => false
    verdict (hit == hit' && count == count' && agrees)
  | _ => verdict false

-- Use the two returned witnesses, not model sliceIndices/computeSlice outputs.
-- For all integer k, affine maps agree iff their intercepts and slopes agree.
-- With c != 0, uniqueness of IsLen reduces the final ∀ L' to one length check.
private def checkSlice (r : Range) (obs : Observation) : Json :=
  match obs with
  | .ok (.tuple [.tuple [.integer a, .integer b, .integer c],
                 .tuple [.integer start, .integer stop, .integer step, len]]) =>
    let expected := computeRangeLengthSlow a b c
    if c != 0 && step != 0 && start == r.elem a && step == c * r.step &&
       computeRangeLengthSlow start stop step == expected then checkLength len expected
    else verdict false
  | _ => verdict false

private def checkErrors (s : Slice) (n : Int) (obs : Observation) : Json :=
  if n < 0 then verdict (errorIs obs (.valueError "length should not be negative"))
  else if s.step == some 0 then
    let msg := excText (.valueError "slice step cannot be zero")
    match obs with
    | .ok (.tuple [.text a, .text b, .text c]) => verdict (a == msg && b == msg && c == msg)
    | _ => verdict false
  else verdict true -- Neither implication's antecedent holds.

private def checkOn (r : Range) (input : Input) (obs : Observation) : Json :=
  let l := lengthWitness r
  match input.call with
  | .newRange => checkNew input obs
  | .length => verdict (if l ≤ ssizeMax then integerIs obs l else errorIs obs ssizeOverflow)
  | .truth => match obs with
    | .ok (.boolean b) => verdict (b == (if r.step > 0 then decide (r.start < r.stop) else decide (r.stop < r.start)))
    | _ => verdict false
  | .get i => verdict (if 0 ≤ i ∧ i < l then integerIs obs (r.elem i)
    else if -l ≤ i ∧ i < 0 then integerIs obs (r.elem (i + l))
    else errorIs obs (.indexError "range object index out of range"))
  | .search _ => checkSearch obs
  | .slice _ => checkSlice r obs
  | .errors s n => checkErrors s n obs

private def refused (obs : Option Observation) (reason : String) : Json :=
  match obs with
  | none => tagged "rejected" (.str reason)
  | some _ => unchecked ("outside domain: " ++ reason)

private def evaluate (input : Input) (obs : Option Observation) : Json :=
  if let some (.rejected reason) := obs then unchecked ("original rejected: " ++ reason)
  else match rangeNew input.a input.b input.step with
  | .error e => match input.call with
    | .newRange => match obs with
      | none => result (.error e)
      | some y => checkNew input y
    | _ => refused obs "precondition"
  | .ok r =>
    if !admitted r input.call then refused obs "precondition"
    else match obs with
    | none => result (runOn r input.call)
    | some y => checkOn r input y

private def dispatch (request : Json) : Protocol Json := do
  let op ← (← request.getObjVal? "op").getStr?
  let value ← decode (← request.getObjVal? "value")
  if op == "echo" then return tagged "ok" (encode value)
  unless op == "run" || op == "check_q" do throw s!"unknown operation: {op}"
  let unit ← operation (← (← request.getObjVal? "theorem").getStr?)
  let obs ← if op == "check_q" then some <$> (request.getObjVal? "output" >>= observation) else pure none
  let some input ← inputOf unit value | return refused obs "type"
  return evaluate input obs

-- An IO action, not a pure argument to one: dispatch must run inside the
-- coverage window. Writing and flushing the reply happen after it closes.
@[noinline] private def computeReply (parsed : Protocol Json) : IO Json :=
  IO.lazyPure fun _ =>
    match parsed.bind dispatch with
    | .ok j => j
    | .error msg => Json.mkObj [("protocol_error", .str msg)]

structure Coverage where
  window : Bool → BaseIO Unit
  guardCount : Nat
  mapSize : Nat

def serve (coverage : Option Coverage := none) : IO Unit := do
  let stdin ← IO.getStdin
  let stdout ← IO.getStdout
  repeat
    let line ← stdin.getLine
    if line.isEmpty then break
    let parsed := Lean.Json.parse line
    let reply ← match coverage with
      | some config =>
        match parsed >>= (·.getObjVal? "op") >>= Json.getStr? with
        | .ok "run" =>
          config.window true
          try computeReply parsed finally config.window false
        | .ok "coverage_info" =>
          pure (Json.mkObj [("guard_count", toJson config.guardCount), ("map_size", toJson config.mapSize)])
        | _ => computeReply parsed
      | none => computeReply parsed
    stdout.putStrLn reply.compress
    stdout.flush

end DiffoAdapter
