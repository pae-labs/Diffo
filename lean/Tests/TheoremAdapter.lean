import Diffo.TheoremAdapter

namespace TheoremAdapterTests

def port (n : Nat) := n + 1

def Inner := ∀ n : Nat, n ≠ 0 → port n = n + 1
def Alias := Inner
theorem plain : Alias := fun _ _ => rfl

diffo_derive simple from plain
#guard simple.reason == none
#guard simple.admit 3 == some true
#guard simple.run 3 == some 4
#guard simple.checkQ 3 4 == some true
#guard simple.checkQ 3 5 == some false
#guard simple.admit 0 == some false
#guard simple.run 0 == none
#guard simple.checkQ 0 1 == none

-- Both occurrences below the iff must also refer to the supplied observation.
-- For a wrong observation the two sides are both false; rerunning either RHS
-- call instead of substituting would incorrectly produce a false verdict.
theorem repeated (n : Nat) : (port n = n + 1) ↔ (port n = n + 1 ∧ port n = n + 1) := by simp
diffo_derive repeatCall from repeated
#guard repeatCall.checkQ 4 99 == some true

def decode (v : Option Nat) := v.getD 0
theorem roundTrip (n : Nat) : decode (some n) = n := rfl
diffo_derive linked from roundTrip
#guard linked.admit 8 == some true
#guard (linked.reason.getD "").contains "round trip"

def hiddenPort (n : Nat) := port n
theorem residual (n : Nat) : port n = hiddenPort n := rfl
diffo_derive hidden from residual
#guard hidden.run 3 == some 4
#guard hidden.checkQ 3 4 == none
#guard (hidden.reason.getD "").contains "observation"

theorem branches (n : Nat) : n > 0 → (port n = n + 1 ∧ port n > 0) := fun _ => ⟨rfl, Nat.zero_lt_succ _⟩
diffo_derive unsupported from branches
#guard unsupported.admit 0 == some false
#guard unsupported.admit 3 == some true
#guard (unsupported.reason.getD "").contains "And"

-- A quantified mathematical specification has no generic decision procedure.
def ZeroSpec (n : Nat) := ∀ k : Nat, k + n = k
theorem zero_iff (n : Nat) : ZeroSpec n ↔ n = 0 := by
  constructor
  · intro h; simpa using h 0
  · rintro rfl; exact fun _ => Nat.add_zero _

theorem zeroDomain (n : Nat) (_ : ZeroSpec n) : port n = n + 1 := rfl
diffo_derive unknown from zeroDomain
#guard unknown.admit 2 == none
#guard unknown.run 0 == none
#guard unknown.checkQ 0 1 == none
#guard (unknown.reason.getD "").contains "premise"

theorem mixed (n : Nat) (_ : ZeroSpec n) (_ : n > 0) : port n = n + 1 := rfl
diffo_derive mixedP from mixed
#guard mixedP.admit 0 == some false
#guard mixedP.admit 1 == none

section
attribute [local diffo_iff] zero_iff
diffo_derive viaIff from zeroDomain
#guard viaIff.reason == none
#guard viaIff.admit 0 == some true
#guard viaIff.admit 2 == some false
#guard viaIff.checkQ 0 1 == some true
#guard viaIff.checkQ 0 0 == some false
end

def isZero (n : Nat) : Bool := n == 0
theorem unknownConclusion (n : Nat) : (isZero n = true) ↔ ZeroSpec n := by simp [isZero, zero_iff]
section
-- Even an explicitly supplied noncomputable instance cannot make the adapter executable.
@[instance_reducible] noncomputable def classicalZero (n : Nat) : Decidable (ZeroSpec n) :=
  Classical.propDecidable _
attribute [local instance] classicalZero
diffo_derive unknownQ from unknownConclusion
#guard unknownQ.admit 2 == some true
#guard unknownQ.run 2 == some false
#guard unknownQ.checkQ 2 true == none
#guard (unknownQ.reason.getD "").contains "conclusion"
end

section
attribute [local diffo_iff] zero_iff
diffo_derive knownQ from unknownConclusion
#guard knownQ.reason == none
#guard knownQ.checkQ 0 true == some true
#guard knownQ.checkQ 0 false == some false
#guard knownQ.checkQ 2 false == some true
end

noncomputable def chosen (n : Nat) : Nat := Classical.choice (show Nonempty Nat from ⟨n⟩)
theorem nonexec (n : Nat) : chosen n = chosen n := rfl
diffo_derive noRun from nonexec
#guard noRun.admit 2 == some true
#guard noRun.run 2 == none
#guard noRun.checkQ 2 3 == some true
#guard (noRun.reason.getD "").contains "observation"

theorem chosenSelf (n : Nat) : (chosen n = chosen n) ↔ True := by simp
theorem erasedPremise (n : Nat) (_ : chosen n = chosen n) : port n = n + 1 := rfl
section
attribute [local diffo_iff] chosenSelf
diffo_derive erased from erasedPremise
#guard erased.reason == none
#guard erased.admit 2 == some true
#guard erased.checkQ 2 3 == some true
#guard erased.checkQ 2 1 == some false
end

axiom missingPort : Nat → Nat
theorem missingPortEq (n : Nat) : missingPort n = missingPort n := rfl
diffo_derive noImpl from missingPortEq
#guard noImpl.run 4 == none
#guard (noImpl.reason.getD "").contains "observation"

section
axiom missingDecision (n : Nat) : Decidable (ZeroSpec n)
attribute [local instance] missingDecision
diffo_derive noDecision from zeroDomain
#guard noDecision.admit 1 == none
attribute [local diffo_iff] zero_iff
diffo_derive recovered from zeroDomain
#guard recovered.reason == none
#guard recovered.admit 0 == some true
#guard recovered.admit 1 == some false
end

def needsProof (n : Nat) (_ : 0 < n) := n
theorem dependent (n : Nat) (h : 0 < n) : needsProof n h = n := rfl
diffo_derive proofArg from dependent
#guard proofArg.admit 0 == some false
#guard proofArg.admit 2 == some true
#guard (proofArg.reason.getD "").contains "proof"

def count (n : Nat) := n + 1
def useIndex (k : Nat) (_ : Fin k) := k
theorem sized (n : Nat) (i : Fin (count n)) : count n = useIndex (count n) i := rfl
diffo_derive dependentIndex from sized
private def index : Fin (count 2) := ⟨0, by decide +revert⟩
#guard dependentIndex.admit 2 index == some true
#guard dependentIndex.run 2 index == some 3
#guard dependentIndex.checkQ 2 index 5 == none
#guard (dependentIndex.reason.getD "").contains "ill-typed"

end TheoremAdapterTests
