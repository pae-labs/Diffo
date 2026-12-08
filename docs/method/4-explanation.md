# Step 4, explanation: what does a discrepancy say about the proofs?

## TL;DR

A discrepancy shows that two programs differ. This step establishes which side is wrong and why the proved theorems did not rule the difference out. There are five possible reasons: no theorem mentions the function, the theorem leaves the input out, the theorem is false of the original, the proof is about another copy of the function, or the theorem is too weak to notice. The [problem definition](problem-definition.md) proves that there is no sixth. Four questions about the input separate them, and Lean can check an answer when the theorem's condition and conclusion can be evaluated.

## When does a discrepancy count as an error?

First we reproduce it without Diffo. A few lines in each language call the unmodified original and the unmodified model on the reduced input and print both answers. This removes mistakes in the drivers, the encoding and the comparison policy.

Then we find the cause and decide which side is wrong. The documentation, the source code and the project's tests are the evidence, and a difference alone does not decide it. Most errors were in the model. In Haskell `cborg`, FalkorDB and Eclipse ELK we also found errors in the original.

A discrepancy counts if both sides accept the input and answer differently. It also counts if the model refuses the input, a proved theorem says that this is right, and the original accepts it. Differences that the project documents, inputs outside a documented limit, other inputs that one side refuses, and differences between versions of the original are listed separately.

## How do we separate causes?

Discrepancies with the same cause are one error. The test is a fix: we correct one cause in a copy and run the same inputs again. The discrepancies that disappear belong to that cause. If some remain, the engine reduces one of them, and the next cause shows. This step is necessary even when a function has only one reported discrepancy, because the engine reduces one input for each form of difference.

In `cborg`, 133 inputs gave wrong bytes. With the first cause fixed, 20 remained. With only the second fixed, 121 remained, and with both fixed none did. So there were two errors, although both show up as the same kind of wrong result.

## Why did the proofs not rule it out?

The [problem definition](problem-definition.md) gives five possible reasons and proves that there is no other. This step finds the one that applies. Let `f` be the original, `m` the definition we tested, and `x` the input on which they differ. A theorem has a precondition `P` and a conclusion `Q`. An answer *breaks* it if `P` holds and `Q` does not.

We collect the theorems about the function and ask four questions in order. The last two reasons in the table depend on the list, so the report says which theorems it contains. The first answer that names a reason is the one we report, together with the theorem.

| Question | Reason | Example |
|---|---|---|
| 1. Is there a theorem about the function? | If not: **no theorem.** The definition is wrong, and no proved claim is contradicted | [time](../trophies/time.md): the weekday functions |
| 2. Does `f(x)` break a theorem? | If so: **the theorem is false of the original.** The input is a counterexample once the original's answer takes the place of the model's | [FalkorDB](../trophies/falkordb.md): two theorems say that integers beyond 64 bits are refused, and the database stores another number |
| 3. Does `m(x)` break a theorem? | If so: **the proof is about another copy.** A proof about `m` itself would rule this out | [julia-in-lean](../trophies/julia-in-lean.md#why-the-proofs-did-not-rule-the-errors-out): `log2` and `pack8bools` |
| 4. Does the precondition of a theorem hold for `m(x)`? | If not: **the theorem leaves `x` out.** Its precondition is too strong, or its input type cannot hold `x` | [raft-lean-squad](../trophies/raft-lean-squad.md): the safety theorem leaves out steps that repair a log |
| None of these | **The theorem is too weak.** It accepts the right and the wrong answer | julia-in-lean: the theorem about `sincosd` says only that a result exists |

None of the five reasons needs a mistake in a proof, and we do not inspect the proofs. What goes wrong is the step from a theorem about the model to a claim about the original. The third question has a special case: Lean can compile a definition to other code than the proof is about, and then the copies share one name.

The second question is also useful when the two sides agree, because both can break a theorem about another copy.

## What can Lean check?

For one input, `P` and `Q` can often be evaluated. The answer is then a small theorem that Lean checks:

```lean
-- x0 is the input and y0 is what the original returned on it.
theorem false_of_original : P x0 y0 ∧ ¬ Q x0 y0 := by decide
theorem about_other_copy  : P x0 (m x0) ∧ ¬ Q x0 (m x0) := by decide
theorem leaves_input_out  : ¬ P x0 (m x0) := by decide
```

Most preconditions ignore the second argument. These are templates, so `P`, `Q`, `m` and the values have to be filled in for each case. Lean checks the logic. Two facts stay outside it: that the original returns `y0` on `x0`, which the reproduction script shows, and that the values on both sides correspond. If `P` or `Q` cannot be evaluated, for example because it quantifies over all integers, we report the theorem as unchecked.

## What happens to `log2`?

The theorem `log2Pow2Exact` says that `log2(2^k) = k` for every `k` from -1074 to 1023. The differing input is 2^-1074.

1. A theorem mentions `log2`, so the first answer is yes.
2. The input is the case `k = -1074`, so the precondition holds. Julia returns -1074, which does not break the theorem.
3. The tested definition returns -1023, which breaks it. The proof is about another copy, `MathFuncs.log2`, and the fourth question is not needed.

`Theorems.lean` states the property for any definition of `log2` and lets Lean prove that the tested one does not have it:

```lean
theorem tested_log2_wrong : ¬ ∀ n, Log2ExactAt testedLog2 n :=
  fun h => absurd (h 0) (by decide +kernel)
```

The tested definition breaks the property for 51 values of `k`, from -1074 to -1024. The project's own test had the same blind spot as the proof: its inputs include `5.0e-324`, and it runs the copy that is right.

## What do we report to a project?

A report names the function, an input with both answers, the wrong side, the cause, the affected inputs, and the commits of both sides. It includes the script that reproduces the error without Diffo. Nothing is sent without human review. The [list of trophies](../trophies/README.md) tracks every report and its status.
