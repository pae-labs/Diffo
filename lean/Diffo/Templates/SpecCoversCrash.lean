/-
Template, form 3 of 3 — the theorem covers x0, and the original refuses it:
its driver setup-rejects the call.

`lake build` does not compile this file; it is documentation. Copy it into
the finding's directory, replace every ⟨placeholder⟩, and delete the blocks
that do not apply.

Meaning: `x0` meets the
theorem's condition `P`, and the original program produces no output on it —
its setup rejects the call (`diffo-core` classifies
`covered_setup_rejection`). A crash is an incident and has no verdict; use this
form for one only after reproducing it without Diffo. The theorem states a property of an output the original never
produces. Only the coverage is Lean-checkable: the crash itself is what
Repro.lean's companion script reproduces, not something `decide` evaluates.

Relation to `InputTypeExclusion.lean`: both prove positive coverage of a
concrete input and leave the failure to the reproduction script. There the
port cannot hold the value (the exclusion is port-side, `rejected: "type"`);
here the port's input type does hold it, and the original itself is what
fails.
-/
import ⟨the port modules that state the theorem⟩

open ⟨the port's namespace⟩

-- x0 is the input the fuzzer found. Repro.py reruns the original on x0 and
-- records the crash or the setup rejection; this file proves only what Lean
-- can decide about the input: that the theorem covers it.
private def x0 : ⟨the input type⟩ := ⟨the recorded input⟩

-- The theorem covers x0: its condition P holds there.
theorem spec_covers_crash : ⟨P x0⟩ := by
  decide

-- When the crash needs a receiver the theorem quantifies over, record the
-- receiver too and prove the full premise list:
-- private def r : ⟨receiver type⟩ := ⟨receiver⟩
-- theorem spec_covers_crash : ⟨premise one⟩ ∧ ⟨premise two⟩ := by
--   decide
