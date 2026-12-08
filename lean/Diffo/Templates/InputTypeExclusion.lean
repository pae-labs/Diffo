/-
Template, variant of form 1 — the port's input type cannot hold the value at all.

`lake build` does not compile this file; it is documentation. Copy it into
the finding's directory, replace every ⟨placeholder⟩, and delete the blocks
that do not apply.

Meaning (named at the
type): the original accepts `x0`, but the port's input type has no inhabitant
that represents it — the adapter answered `{"rejected": "type"}`. The
theorem is not merely narrow here; its domain leaves out part of the
function's input, and part 2 names which theorem.
-/
import ⟨the port modules that define the port's input type⟩

open ⟨the port's namespace⟩

-- x0 is the value the original accepted. Write it in the decoded form the
-- adapter logs, for example which field is a value the port's field type
-- cannot take (a `none` where the port demands an integer, an integer past
-- the port's bound, and so on).
private def x0 : ⟨the decoded value⟩ := ⟨the recorded input⟩

-- No input of the port's type represents x0: for every candidate, some field
-- cannot hold the value. State it as a negation of existence, or — when the
-- port's input is a record of concrete fields — as the negation of the
-- conjunction that would have to hold.
theorem input_type_excludes_input :
    ¬ (∃ i : ⟨the port's input type⟩, i.⟨field⟩ = ⟨x0's field⟩ ∧ i.⟨remaining fields⟩) := by
  intro ⟨i, field_proof, _⟩
  exact ⟨absurd field_proof ⟨why the field type cannot hold x0's field⟩⟩

-- When the port's input type is a concrete structure, the direct form is
-- shorter and decides without an introduction:
-- theorem input_type_excludes_input : ¬ ⟨the input shape applied to x0⟩ := by
--   decide
