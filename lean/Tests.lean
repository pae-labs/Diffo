/-
Tests for the Diffo library, run by `lake build` (a default target).

`rejectedIf`, the helper the library exists for, is checked by `example`s the
kernel proves by reduction. Json itself has no kernel-decidable equality —
its `BEq` is well-founded and opaque to the kernel — so every wire shape
(encoder outputs and the reply helpers) runs as an `#eval` guard in the
compiler instead, compared with `==` against the exact bytes the message
format spells.
-/
import Diffo
import Lean
import Tests.TheoremMap
import Tests.TheoremAdapter
import Tests.RoundTrip

open Diffo Lean

/-- `x` is the reply `j`. -/
private def protocolIs : Protocol Json → Json → Bool
  | .ok j', j => j' == j
  | .error _, _ => false

/-- `decode j` produces exactly `v`. -/
private def decodesTo (j : Json) (v : Value) : Bool :=
  match decode j with
  | .ok v' => v' == v
  | .error _ => false

/-- `decode j` refuses with exactly `msg`. -/
private def refusesWith (j : Json) (msg : String) : Bool :=
  match decode j with
  | .error m => m == msg
  | .ok _ => false

/-- `observation j` produces exactly `o`. -/
private def observesAs (j : Json) (o : Observation) : Bool :=
  match observation j with
  | .ok o' => o' == o
  | .error _ => false

/-- `observation j` refuses with exactly `msg`. -/
private def observationFailsWith (j : Json) (msg : String) : Bool :=
  match observation j with
  | .error m => m == msg
  | .ok _ => false

-- -- rejectedIf, kernel-checked --------------------------------------------------

-- The design's `if h : P x then f x h else rejected` for decidable P: `f`
-- receives the proof, and a failing condition answers `rejected`.
example : rejectedIf (P := (1 : Int) < 2) (fun _ => (1 : Nat)) 0 = 1 := rfl
example : rejectedIf (P := (2 : Int) < 1) (fun _ => (1 : Nat)) 0 = 0 := rfl
example : rejectedIf (P := "ab".length = 2) (fun _ => (2 : Nat)) 99 = 2 := rfl

private def replies : Bool :=
  -- the encoders: integers travel as canonical decimal strings, past 2^53
  (encode (.integer 5) == tagged "int" (.str "5"))
  && (encode (.integer (-9223372036854775809)) == tagged "int" (.str "-9223372036854775809"))
  && (encode (.integer (2 ^ 100)) == tagged "int" (.str (toString (2 ^ 100 : Nat))))
  && (encode (.boolean true) == tagged "bool" (.bool true))
  && (encode (.text "héllo") == tagged "str" (.str "héllo"))
  && (encode .nilValue == tagged "none" .null)
  && (encode (.tuple [.integer 1, .nilValue]) ==
        tagged "tuple" (.arr #[tagged "int" (.str "1"), tagged "none" .null]))
  && (result (.list [.integer 1, .integer 1]) ==
        tagged "ok" (tagged "list" (.arr #[tagged "int" (.str "1"), tagged "int" (.str "1")])))
  && (encode (.record [("a", .integer 1), ("b", .nilValue)]) ==
        tagged "record" (Json.mkObj [("a", tagged "int" (.str "1")),
                                     ("b", tagged "none" .null)]))
  -- the reply helpers: wire answer shapes
  && (result (.integer 7) == tagged "ok" (encode (.integer 7)))
  && (errorReply "ValueError: range() arg 3 must not be zero" ==
        tagged "error" (.str "ValueError: range() arg 3 must not be zero"))
  && (verdict true == tagged "q" (.str "holds"))
  && (verdict false == tagged "q" (.str "fails"))
  && (unchecked "setup" == Json.mkObj [("q", "unchecked"), ("why", .str "setup")])
  && (rejected "type" == tagged "rejected" (.str "type"))
  && (refused none "type" == tagged "rejected" (.str "type"))
  && (refused (some (.ok (.integer 1))) "precondition" ==
        unchecked "outside domain: precondition")
  -- and `rejectedIf` over the reply type: proof in, computed reply in
  && protocolIs (rejectedIf (P := (0 : Int) = 0)
       (fun _ => pure (result (.integer 1))) (pure (rejected "precondition")))
       (result (.integer 1))
  && protocolIs (rejectedIf (P := (0 : Int) = 1)
       (fun _ => pure (result (.integer 1))) (pure (rejected "precondition")))
       (rejected "precondition")

#eval if replies then "replies: ok" else "REPLIES FAILED"

private def roundTrips : Bool :=
  [0, 1, -1, 2 ^ 63 - 1, -(2 ^ 63) - 1, 2 ^ 100].all fun x =>
    decodesTo (encode (.integer x)) (.integer x)
  && decodesTo (encode (.text "héllo")) (.text "héllo")
  && decodesTo (encode (.boolean false)) (.boolean false)
  && decodesTo (encode .nilValue) .nilValue
  && decodesTo (encode (.tuple [.integer 1, .text "x", .nilValue]))
        (.tuple [.integer 1, .text "x", .nilValue])
  && decodesTo (encode (.list [.tuple [], .list []])) (.list [.tuple [], .list []])
  && decodesTo (encode (.record [("a", .integer 1), ("b", .nilValue)]))
        (.record [("a", .integer 1), ("b", .nilValue)])

#eval if roundTrips then "round trips: ok" else "ROUND TRIPS FAILED"

private def refuses : Bool :=
  -- canonical decimal integers only; a JSON number is refused
  refusesWith (tagged "int" (.str "01")) "noncanonical decimal integer"
  && refusesWith (tagged "int" (.str "-0")) "noncanonical decimal integer"
  && refusesWith (tagged "int" (.str "+1")) "expected a decimal integer string"
  && refusesWith (tagged "int" (.str "1.5")) "expected a decimal integer string"
  && refusesWith (tagged "int" (.str " 1")) "expected a decimal integer string"
  && refusesWith (tagged "int" (.num 5)) "String expected"
  -- exactly one tag per value
  && refusesWith (Json.mkObj [("int", .str "1"), ("bool", .bool true)])
        "expected a single-key object"
  && refusesWith (.arr #[tagged "int" (.str "1")]) "object expected"
  -- unknown tags are named, not guessed
  && refusesWith (tagged "bytes" (.str "789c4b4c")) "unknown value tag: bytes"
  && refusesWith (tagged "float" (.str "0x1.8p+1")) "unknown value tag: float"
  -- per-tag strictness
  && refusesWith (tagged "none" (.bool false)) "expected null for none"
  && refusesWith (tagged "bool" (.str "true")) "Bool expected"
  && refusesWith (tagged "str" (.bool true)) "String expected"
  && refusesWith (tagged "tuple" (.str "[]")) "array expected"
  && refusesWith (tagged "list" (.str "[]")) "array expected"
  && refusesWith (tagged "record" (.arr #[])) "object expected"

#eval if refuses then "decode refusals: ok" else "DECODE REFUSALS FAILED"

private def observes : Bool :=
  observesAs (tagged "ok" (encode (.integer 3))) (.ok (.integer 3))
  && observesAs (tagged "error" (.str "IndexError: list index out of range"))
        (.error "IndexError: list index out of range")
  && observesAs (tagged "rejected" (.str "type")) (.rejected "type")
  && observationFailsWith (tagged "bogus" (.str "x")) "invalid original reply"

#eval if observes then "observation decode: ok" else "OBSERVATION DECODE FAILED"
