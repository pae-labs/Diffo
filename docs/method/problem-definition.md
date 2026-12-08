# Problem definition: what does a proof about a model say about the program?

## TL;DR

People read "verified in Lean" as a claim about the original program, but the theorems are about a model of it. We define when the theorems rule out a difference between the two at an input. Three conditions are enough: the theorems are true of the original there, they are true of the definition we tested, and they leave only one possible answer. If the two sides differ, at least one condition fails, which gives five possible reasons. A short [Lean file](../../lean/Metatheory.lean) proves that no case is missing, and [step 4](4-explanation.md) applies this classification to each discrepancy.

## What do we compare?

Let `f` be a function of the original and `m` the Lean definition we tested. Both take an input and return an answer, which can also be an error or a refusal. The comparison policy `≈` says which answers count as equal. `T` is a list of proved theorems about the function: all of them, or the ones a project presents as its main result.

A theorem in `T` has the form `∀ x, P(x, m'(x)) → Q(x, m'(x))`, where `P` is the precondition and `Q` the conclusion. The definition `m'` in the theorem need not be `m`, because a model can hold several copies of a function. Most preconditions concern only the input. Some also assume something about the answer, so `P` may mention it.

An answer `y` *breaks* a theorem at `x` if `P(x, y)` holds and `Q(x, y)` does not. Putting `f(x)` in the place of `y` asks whether the theorem is true of the original at `x`. That is the claim people care about, and Lean has not checked it.

## When do the theorems rule out a difference?

Three conditions at an input `x` are enough:

1. The original's answer `f(x)` breaks no theorem in `T`.
2. The tested definition's answer `m(x)` breaks no theorem in `T`.
3. The theorems determine the answer: any two answers that break none of them are equal under `≈`.

Then `f(x) ≈ m(x)`, because both answers are among those that condition 3 makes equal. The proof is one line. Its use is the reverse direction: where the two sides differ, at least one condition fails.

## What are the possible reasons for a difference?

| Reason | Definition at `x` | Failed condition | What it says about the verification |
|---|---|---|---|
| **The theorem is false of the original** | `f(x)` breaks a theorem | 1 | The claim about the original is wrong |
| **The proof is about another copy** | `m(x)` breaks a theorem | 2 | The theorem is proved, but not about the definition we tested |
| **No theorem** | `T` is empty | 3 | Nothing was claimed |
| **The theorem leaves `x` out** | There are theorems, and the precondition of each one fails for `m(x)` | 3, if 1 holds | The claims do not cover the model's answer |
| **The theorem is too weak** | A precondition holds for `m(x)`, and neither answer breaks a theorem | 3 | The claims allow more than one answer |

Lean proves that at least one reason always holds. It also proves that two can hold together only if one of them is the first. In that case we report the first and mention the other.

The reason belongs to the list `T`, so a report names the list. The first two reasons need only one theorem and stay true when more theorems are added. The other three can change. In raft-lean-squad, the safety theorem leaves out a step that repairs a log. A small lemma about the same function does cover the step, and the right and the wrong answer both satisfy it. For the two together the reason is "too weak". Lean proves both statements about the real model.

The reasons answer two different questions. The first one shows that a claim about the original is not true. The others show how little the true claims say about the code we tested. A statement such as "the project has 300 theorems" answers neither.

## Why does the precondition need the answer?

Two cases in [raft-lean-squad](../trophies/raft-lean-squad.md#what-this-means-for-the-proofs) have preconditions that mention what the function returned. Evaluating the precondition on each side's answer separates them cleanly:

| Case | Original | Model | Reason |
|---|---|---|---|
| `matchTerm_implies_log_has_term` assumes that `matchTerm` returned true, and concludes that the log has the entry | Returns true, and the log has no such entry | Returns false | False of the original |
| The safety theorem assumes `ValidAEStep`, and with it that the follower's new log equals the leader's | Produces that log | Keeps old entries, so the assumption fails | Leaves `x` out |

If we had only replaced the model by the original everywhere, the second case would count as too weak. That would hide the point, which is that the safety proof does not cover what the model does at this step.

## Why is it useful to look for differences?

A difference is easy to observe and needs no theorem. It is also a good place to look for false claims. If a theorem is proved about `m` itself, every input at which the original breaks it is an input at which `f` and `m` differ. Lean proves this under one assumption: the policy never treats an answer that breaks the theorem as equal to one that does not. A policy that ignores the order of a list, for example, can hide a violation of a theorem about the order.

The result does not hold for a theorem about another copy. There `f` and `m` can agree and both break the theorem, so conditions 1 and 2 are independent of whether `f` and `m` agree on an input.

## What if a theorem needs several calls?

Each call names a function and gives its arguments. One instance of a theorem can use the answers to several calls, and the calls can return different types. The claim still has a precondition and a conclusion. For monotonicity, the variables are two inputs `a` and `b`. The precondition is `a ≤ b`, and the conclusion compares the answers at those inputs. For `decode(encode(x)) = x`, the answer to the first call gives the argument to the second.

A claim about every reachable state works the same way. Start in the initial state, take a list of operations, and call the transition function with each operation and the state reached so far. The claim checks the property on the final state. Checking the claim for every list is equivalent to checking the property on every reachable state. For a particular list, only the calls that the run made matter.

The five reasons apply to each choice of the theorem's variables. For example, at a given pair `a, b`, the original breaks a monotonicity claim if `a ≤ b` and its two answers are out of order. Lean proves that the reasons still cover every case and that none can be dropped. The reasons for a single call stay the same when we treat it as a group of calls.

## What if the two sides use different types?

An input relation and an answer relation say which model values stand for a value of the original. For example, if a model uses a list and the original uses a buffer, an answer relation can say that they contain the same entries in order. The [harness checks](2-harness.md#when-do-we-accept-a-harness) help check that we chose the right relation.

For an original input, we check the model's claim at each corresponding model input. A matching model value that breaks the claim is a witness against the original's answer. If several values match, the answer passes this check only if the claim holds for every such reading. With equality for both relations, we get the single-call definitions back.

If no model input stands for the original's input, a nonempty list of claims leaves it out. If the original's answer has no model counterpart, the claims cannot tell us whether that answer breaks them. The argument that theorems rule out a difference needs a counterpart for the original's answer. It also needs the answer relation to treat answers that count as equal under the comparison policy alike.

## What does the definition not cover?

- Agreement on a test list does not show agreement everywhere. If the list misses an input and there are two distinct answers, Lean proves that a model can match the original on the whole list and still differ at the missed input.
- The original is the program the claim is about, and it can have errors. If `f(x)` breaks a theorem because the original has a bug, the claim that the original satisfies the theorem is still wrong. Step 4 decides separately which side to fix.
- We take the proofs about the model as valid and do not inspect them.

## How is this different from earlier work?

[Fonseca et al.](https://www.cs.purdue.edu/homes/pfonseca/papers/eurosys2017-dsbugs.pdf) found 16 bugs in three verified distributed systems and none of them in the verified protocols. Their study shows that the gap between verified models and executable systems is real. [Verina](https://arxiv.org/abs/2505.23135) tests whether generated preconditions and postconditions are too strong or too weak against conditions written by people. Diffo instead compares against the original program directly and audits theorems that already exist in the formalization.

## How can the proofs be checked?

The proofs are in [`lean/Metatheory.lean`](../../lean/Metatheory.lean) and need only Lean. They are not part of the default build or of any automatic check:

```sh
cd lean && lake build Metatheory
```

| Statement | Name in the file |
|---|---|
| The three conditions rule out a difference | `agree_of_conditions` |
| At least one reason always holds | `exhaustive` |
| Two reasons hold together only if one is "false of the original" | `overlap` |
| None of the five reasons can be dropped | `none_redundant` |
| The first two reasons stay true when theorems are added | `broken_mono` |
| A list leaves `x` out if each of its theorems does | `leavesOut_iff` |
| One input refutes a claim about the original | `refutes` |
| "Another copy" means that `m` and `m'` differ at `x` | `other_copy_differs` |
| If every proof is about `m`, "another copy" is impossible | `no_other_copy` |
| A violation by the original is a difference | `violation_is_difference` |
| A model can agree on a test list and differ at an unlisted input | `agree_on_list_only` |
| The same five reasons cover claims about several calls, with the same overlap and no redundant reason | `group_exhaustive`, `group_overlap`, `group_none_redundant` |
| The reasons for a single-call claim are unchanged in the general form | `toGroup_holds` |
| A claim about every sequence of operations is a claim about every reachable state | `invariant_trueOf`, `invariant_observes` |
| The reasons cover different representations, and equality recovers the original definitions | `exhaustive_via`, `overlap_via`, `via_same` |
| The theorems can still rule out differences across representations | `agree_via` |

The proofs verify mechanically that the five-reason classification is exhaustive and non-redundant.
