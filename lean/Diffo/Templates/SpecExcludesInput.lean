/-
Template, form 1 of 3 — the theorem excludes an input the original accepts.

`lake build` does not compile this file; it is documentation. Copy it into
the finding's directory, replace every ⟨placeholder⟩, and delete the blocks
that do not apply. Worked example:
targets/pyform-range/findings/zero-slice-step/Finding.lean (with Repro.lean).

Meaning: the fuzzer
found an input `x0` that the original accepts, and the theorem's condition
`P` does not hold of `x0`. The proof is sound; the formalization is too
narrow. `diffo replay` classifies it as `spec_excludes_input`.
-/
import ⟨the port modules that state the theorem⟩

open ⟨the port's namespace⟩

-- The recorded input, exactly as the adapter decoded it. Reuse the receiver
-- and argument names the theorem's premises use, so the file reads as the
-- premise list at one concrete point.
private def r : ⟨receiver type⟩ := ⟨receiver⟩
private def s : ⟨argument type⟩ := ⟨argument⟩

-- The theorem's premises at x0. Exactly one is false; `by decide` evaluates
-- them at these concrete values, no solver needed.
theorem spec_excludes_input : ¬ (⟨premise one⟩ ∧ ⟨premise two⟩ ∧ ⟨premise three⟩) := by
  intro h
  exact h.⟨which premise fails⟩ ⟨the proof it fails, often rfl⟩

-- The remaining premises do hold: the exclusion is the point, not a setup
-- error. Without this, a reader cannot tell the finding apart from an input
-- that was invalid all along.
example : ⟨the premises that do hold⟩ := ⟨their proof⟩
