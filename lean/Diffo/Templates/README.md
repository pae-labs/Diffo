# Finding.lean templates

One concrete input, one Lean file. Each template turns a
disagreement (or an input the original accepts and the port does not cover)
into a theorem Lean checks. The four files here cover the canonical
`check_q` and input-exclusion forms:

These files are documentation, not modules: `lake build` does not compile
them. Copy the one that matches the finding, fill in the placeholders, and
put the result in the finding's directory next to `Repro.lean` — the script
that reruns the original on the recorded input, so the file's claim that
"the original returned y0 on x0" stays on record. Lean then checks the logic
itself; what remains on trust is that the original returned `y0` (Repro.lean)
and that the adapter mapped the values correctly (the adapter checks).

| Form | Template | Table row (part 2) | Theorem | Finding class (`diffo-core`) |
|---|---|---|---|---|
| The theorem excludes an input the original accepts | `SpecExcludesInput.lean` | x0 meets P: no | `spec_excludes_input : ¬ P x0` | `spec_excludes_input\|...\|excluded` |
| The original's output breaks the proved property | `QFailure.lean` | x0 meets P, y0 fails Q | `original_breaks_spec : ¬ Q x0 y0` | `q_failure\|...\|q_fails` |
| The port's input type cannot hold the value | `InputTypeExclusion.lean` | not asked (exclusion is port-side) | `input_type_excludes_input` | `spec_excludes_input\|...\|rejected:type\|...` |
| The original refuses an input the theorem covers | `SpecCoversCrash.lean` | x0 meets P, original setup-rejects | `spec_covers_crash : P x0` | `covered_setup_rejection\|...\|excluded` (a crash is an incident and has no class) |

`P` and `Q` are evaluated at the concrete recorded values, so `by decide`
closes them without a solver. A theorem whose condition or conclusion cannot
be executed at a concrete input (one that quantifies, for instance) is
reported unchecked by the tool instead of forced into these forms.

`SpecCoversCrash` and `InputTypeExclusion` are the same shape with the
failure on different sides: both prove positive coverage of a concrete input
and leave the failure to the reproduction script. In the type-exclusion
variant the port's input type cannot hold the value (the adapter answers
`rejected: "type"`); in the crash form the port's type does hold it, and the
original itself is what fails.

Worked example of form 1, from `targets/pyform-range`:
`targets/pyform-range/findings/zero-slice-step/` — `Repro.lean` reruns the
pinned CPython `slice.indices` on the recorded row, and `Finding.lean`
excludes the one premise (`s.step ≠ some 0`) that
`PyLean.RangeSlice.RangeSliceSeq` needs, showing the rest hold. The library
these imports is the port's model, not this library; a finding imports
whatever modules state the theorem it names.

## Notes for filling in a template

- Keep the standard theorem names (`spec_excludes_input`, `original_breaks_spec`)
  unless the finding directory's `finding.json` already recorded a different
  name — the tool matches on the finding class, not the theorem name.
- Prefer the narrowest false statement: break one premise, or one conjunct of
  Q, not the whole conjunction. A reader should see exactly what the input
  falsifies.
- The `example`s that show the remaining premises hold are part of the form:
  without them an excluded input is indistinguishable from an invalid one.
- Inputs arrive through the adapter's `Value` (`Diffo.Message`); the decoded
  integer, boolean, text, null, tuple, and record of the message format are
  the shapes to mirror when writing the recorded values into Lean.
