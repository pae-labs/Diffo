import Diffo.TheoremMap

open Lean Meta Diffo.TheoremMap

namespace TheoremMapTests

def Quantity (n : Nat) := n + 1
def Statement := ∀ n : Nat, n ≠ 0 → Quantity n = n + 1
def Wrapped := Statement
theorem simple : Wrapped := fun _ _ => rfl

def Branches := ∀ n : Nat, (n = 0 → Quantity n = 1) ∧ (n ≠ 0 → Quantity n = n + 1)
theorem branches : Branches := fun _ => ⟨fun h => by simp [h, Quantity], fun _ => rfl⟩

theorem equivalent (n : Nat) : (Quantity n = 1) ↔ Quantity n = 1 := Iff.rfl
theorem repeated (x : Nat) : x = x → x = x → Quantity x = x + 1 := fun _ _ => rfl
theorem witness (n : Nat) : ∃ k, Quantity n = k := ⟨_, rfl⟩
theorem bare (p : Prop) (h : p) : p := h

run_meta do
  let s ← inspectTheorem ``simple
  unless s.unfolded == #[``Wrapped, ``Statement] && s.binders.map (·.premise) == #[false, true] &&
      s.observation == some "Quantity n" && s.reason.isNone do
    throwError "lost the alias, data/proof split, or observation: {toJson s}"
  let eqv ← inspectTheorem ``equivalent
  unless eqv.observation == some "Quantity n" && eqv.conclusion.contains "↔" do
    throwError "lost the surrounding equivalence: {toJson eqv}"
  let names := (← inspectTheorem ``repeated).binders.map (·.name)
  unless names.toList.eraseDups.length == 3 do throwError "ambiguous binder names: {names}"
  for (name, head) in [(``branches, "And"), (``witness, "Exists")] do
    let r ← inspectTheorem name
    unless r.binders.size == 1 && r.observation.isNone && (r.reason.getD "").contains head do
      throwError "promoted a nested premise or lost the unsupported head: {toJson r}"
  let p ← inspectTheorem ``bare
  unless p.binders.map (·.premise) == #[false, true] && p.reason.isSome do
    throwError "a proposition parameter is not a proof of that proposition: {toJson p}"

end TheoremMapTests
