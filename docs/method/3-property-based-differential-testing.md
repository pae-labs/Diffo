# Step 3, property-based differential testing: where do the two sides differ?

## TL;DR

This step takes a harness and searches for discrepancies without a person or a language model. For each pair, the engine tries boundary values and then random inputs, or every input if there are few. It runs both sides, compares the outcomes and reduces one discrepancy of each kind to a smaller input. In the batch of 13 models, 298 of 2,553 tested functions and call sequences differed somewhere, and 280 of them did so within the first 1,000 inputs. Not every such difference is an error. Testing more functions and argument types found errors, while 24 more hours on the same functions did not.

## What property is checked?

For a pair of an original function `f` and a Lean definition `m`, the property says that both have equal outcomes on every input in the domain. This is a differential property. The property and the engine stay the same from one pair to the next, and only the harness changes.

Ordinary property-based testing usually discards inputs that fail a precondition. We compare acceptance as well, because a model that refuses an input may mean that a theorem leaves it out:

| Original | Model | Verdict |
|---|---|---|
| Returns a value or a modeled error | Returns a value or an error | Agreement if the outcomes are equal, otherwise a discrepancy |
| Returns a value or a modeled error | Rejects the input | Discrepancy: the Lean side excludes an input that the original accepts |
| Rejects the input | Returns a value or an error | Discrepancy: the Lean side covers an input that the original refuses |
| Rejects the input | Rejects the input | Agreement |

Inputs on which a driver crashes or hangs are recorded as incidents and have no verdict.

## How are inputs chosen?

Boundary values come first: the ends of each integer type, zero and its neighbors, the smallest floats, infinities, and empty and single-element collections. Random inputs follow. They depend only on the generator and the seed, so earlier outcomes do not influence them, and a run can be repeated from its seed. If the input space is small enough, every input is tried. For julia-in-lean the limit was 65,536 inputs.

The distribution of the random inputs matters. A uniform draw from 64-bit integers almost never gives a small number, and a draw of ordinary decimals almost never gives a float close to zero. Our generators therefore draw sizes evenly: the number of bits of an integer, the exponent of a float, the length of a list. They also use constants from the source code and the values next to them. Structured inputs, such as a valid log or an encoded message, are built valid and then changed at random places.

| Setting | julia-in-lean, recorded run | Batch of 13 models |
|---|---|---|
| Boundary values | At most 4,000 for each combination of definition and types | At most 400 for each test built from argument descriptions; some tests list their own |
| Random inputs | 2,000 for each combination | 100,000 for each test |
| All inputs | If there are at most 65,536 | Not by rule |
| Inputs in total | 34,432,715 | 255,521,345 |

## How are sequences of calls tested?

For a unit with state, the generated input is a list of operations with their arguments. Both drivers start from the same state, apply the list and report what can be observed after each step. Comparing every step shows the first operation after which the two sides differ, even if a later operation hides the difference again.

The engine treats such a list like any other value. Dropping the last operation is one of its reduction moves.

## What happens after a discrepancy?

A run continues to the end of its budget after a discrepancy. The engine groups discrepancies by what it can see: the verdict, the kind of outcome on each side, and the position in the result where they differ. For each group it takes the smallest input and reduces it. It moves integers toward zero, shortens lists and text, and keeps a candidate only if the same restrictions hold and the candidate falls in the same group.

Reduction works on the encoded value and runs both drivers for every candidate. This is external test-case reduction. Hypothesis reduces the random choices of the generator instead, which is called internal reduction. The external form works for every generator and language, but it does not know the structure of a value, so it can stop at a larger input.

A group is not a cause. Two errors in one function can produce the same kind of difference, and then only one of them is reduced and shown. [Step 4](4-explanation.md#how-do-we-separate-causes) separates them: it corrects the first cause in a copy and runs the same inputs again.

## What does a run without a discrepancy mean?

It means that the inputs tried did not expose a difference. Only exhaustive testing settles a pair, and only for the tested builds and machine. To learn how much a clean run says, we use mutation testing: plant small errors in copies of the Lean definitions and count how many the same inputs detect.

| Study | Planted errors | Detected |
|---|---|---|
| Six functions of the first 24-hour run, 30,000 saved inputs for each project | 738 that an accepted input can expose, of 1,293 planted | 718 (97%) |
| julia-in-lean, second draw with the improved inputs, 3,000 inputs for each error | 500 that compile | 440 (88%) |

The two rates are not directly comparable: the first counts only non-equivalent mutants that an accepted input can expose, whereas the second measures raw detection across all compiling mutants.

## What happens to `log2`?

The smallest positive `Float64`, `5.0e-324`, is a boundary value, and `log2` fails on its second input. Julia returns -1074 and the model -1023. In the recorded run, 81 of 2,187 inputs for this function differed, and the run took 2.8 seconds.

The random inputs would have found the error as well. It affects positive numbers below 2^-1023, which are a tiny part of the number line. In 30% of the random floats the generator makes every exponent equally likely, so it draws such numbers regularly.

## What did more time and more functions bring?

| Run | Scope | Comparisons | Errors found |
|---|---|---:|---|
| Six projects, 24 hours | One pair for each project | 1,855,865,077 | None |
| julia-in-lean, recorded run | 462 definitions | 34,432,715 | Three |
| julia-in-lean, 24 hours | The 383 definitions with large input spaces | 61,070,272,894 | No new one |
| Batch of 13 models | 2,553 functions and call sequences | 255,521,345 | At least one wrong definition in 10 models |

In the batch, the first differing input of a test was the 73rd in the median. These counts include differences that we later did not count as errors. They also depend on the inputs, which agents aimed at what the code looks at.

In addition to `--mode random` (batch draws with automatic test-case reduction), the engine supports `--mode fuzz` via `diffo-fuzz` (LibAFL byte mutation over the generator's `fuzz` op, with outcome-pair novelty and optional Linux Lean edge coverage).
