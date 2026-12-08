/-
The reply helpers of the message format: the answers a worker gives a `run`
or `check_q` request, and the design's `if h : P x then ... else rejected`
pattern for a decidable theorem condition.
-/
import Diffo.Message

namespace Diffo

open Lean

/-- The original's whole answer, as a `check_q` request sends it: an error
can be the result that `Q` is asked about. -/
inductive Observation where
  | ok (v : Value)
  | error (msg : String)
  | rejected (reason : String)
  deriving Inhabited, BEq, Repr

/-- Decode an `Observation` from its tagged form. -/
def observation (j : Json) : Protocol Observation := do
  let (key, data) ← oneField j
  match key with
  | "ok" => return .ok (← decode data)
  | "error" => return .error (← data.getStr?)
  | "rejected" => return .rejected (← data.getStr?)
  | _ => throw "invalid original reply"

/-- `{"ok": value}` — a computed value, as a `run` reply. -/
def result (v : Value) : Json := tagged "ok" (encode v)

/-- `{"error": "Name: message"}` — an error is part of the result and is
compared; the caller maps its own error type to the `Name: message` text. -/
def errorReply (msg : String) : Json := tagged "error" (.str msg)

/-- `{"q": "holds"}` or `{"q": "fails"}` — a `check_q` verdict. -/
def verdict (b : Bool) : Json := tagged "q" (.str (if b then "holds" else "fails"))

/-- `{"q": "unchecked", "why": ...}` — a verdict the check cannot give. -/
def unchecked (why : String) : Json :=
  Json.mkObj [("q", "unchecked"), ("why", .str why)]

/-- `{"rejected": reason}` — the port's input type cannot hold the value
(`"type"`), or the theorem's condition `P` fails (`"precondition"`, through
`rejectedIf`). -/
def rejected (reason : String) : Json := tagged "rejected" (.str reason)

/-- The first row of part 2's table, as an answer: with no observation the
input is out of the theorem's scope, and the finding names the theorem; with
one, the check has nothing to decide and is `unchecked` with the reason. -/
def refused (obs : Option Observation) (reason : String) : Json :=
  match obs with
  | none => rejected reason
  | some _ => unchecked ("outside domain: " ++ reason)

/-- The design's `if h : P x then f x h else rejected`, for decidable `P`:
`f` receives the proof that the condition holds, and a failing condition
becomes the `rejectedAnswer` (usually `rejected "precondition"`). A theorem
whose `P` is not decidable cannot use this and is reported unchecked. -/
def rejectedIf {P : Prop} {α : Type} [inst : Decidable P] (f : P → α)
    (rejectedAnswer : α) : α :=
  if h : P then f h else rejectedAnswer

end Diffo
