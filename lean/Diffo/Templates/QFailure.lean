/-
Template, form 2 of 3 — the theorem covers x0, and the original's output
breaks the proved property.

`lake build` does not compile this file; it is documentation. Copy it into
the finding's directory, replace every ⟨placeholder⟩, and delete the blocks
that do not apply.

Meaning: `x0` meets the
theorem's condition `P`, and the original program's own answer `y0` fails the
theorem's conclusion `Q x0 y0`. This is a counterexample to the verification
claim — the theorem is false of the program it formalizes.
`diffo replay` classifies it as a broken-spec finding.
-/
import ⟨the port modules that state P and Q⟩

open ⟨the port's namespace⟩

-- x0 is the input the fuzzer found; y0 is what the original returned on x0.
-- Repro.lean (see targets/pyform-range/findings/zero-slice-step/) reruns the original
-- on x0; this file states only what Lean can decide about the pair.
private def x0 : ⟨the input type⟩ := ⟨the recorded input⟩
private def y0 : ⟨the output type⟩ := ⟨the recorded output⟩

-- The theorem covers x0: its condition P holds there.
example : ⟨P x0⟩ := by
  decide

-- ...and the original's output on x0 breaks the proved property.
theorem original_breaks_spec : ¬ ⟨Q x0 y0⟩ := by
  decide

-- When Q has more than one conjunct, keep the conjuncts that hold and break
-- only the one that fails; the negation then names exactly what broke.
example : ⟨the conjuncts of Q x0 y0 that hold⟩ := by
  decide
