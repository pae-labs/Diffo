# Step 2, harness construction: how do both sides get the same input?

## TL;DR

A harness makes one pair testable. It consists of two drivers, an input generator and a comparison policy. An agent or author writes it, while the differential engine stays the same for all projects. Differential testing adds a risk that crash-oriented fuzzing does not have: a wrong harness can make both sides agree. Diffo therefore qualifies harnesses with two groups of checks—one for correctness and one for sensitivity to planted mutations—before trusting a clean run.

## What does a harness consist of?

| Part | What it does | Language |
|---|---|---|
| Driver of the original | Decodes an input, calls the unmodified original, encodes the outcome | The original's |
| Driver of the model | Does the same with the Lean definition | Lean |
| Generator | Draws inputs, lists boundary values, and says whether a value is in the input domain | Python in all targets so far |
| Comparison policy | Says when two outcomes are equal | A configuration file |

The drivers and the generator are separate processes that read one JSON message per line and answer with one. A driver should contain no logic of its own beyond converting values. When it has to build a state or run a sequence of calls, that code is part of what the checks below must cover.

## Who writes the harness?

An agent (or human author) writes the four parts, following established LLM-assisted driver generation work such as [PromptFuzz](https://arxiv.org/abs/2312.17677). Parts that follow mechanically from the types need no agent: for `julia-in-lean`, a script generated the calls for 4,125 combinations, and shared wire codecs decode numbers, text, lists and tuples across targets.

What remains depends on the function. Plain data needs one line for each side. For structured input, such as a raft log, the agent writes how to build the object in both languages and how to draw inputs that fit together. For code with state, it numbers the operations, says what each one calls on both sides, and chooses what is observed after each step.

Recent work has moved from writing harnesses to checking them:

| Work | How a generated harness is checked |
|---|---|
| [PromptFuzz](https://arxiv.org/abs/2312.17677) | It compiles, runs without abnormal behavior, and executes the API calls on its critical path |
| [Yang et al.](https://arxiv.org/abs/2512.03420), first published as HarnessAgent | In addition, it contains no invented definition of the target function. They found such inventions in generated harnesses |
| [QuartetFuzz](https://arxiv.org/abs/2605.21824) | Four principles of correctness, applied in a loop of generating, checking and fixing |
| [DIFUZZI](https://arxiv.org/abs/2610.38337) | The generator for differential fuzzing of two programs is validated and repaired before the run |

The first three mainly look for crashes. DIFUZZI is closest to differential harness validation, comparing pairs of Python or Java programs and checking the input generator.

## How are values and outcomes encoded?

Every value carries a tag for its type and has exactly one encoding, so two values are equal exactly when their encodings are equal. Integers travel as decimal text, because JSON numbers lose precision. Floats travel without rounding.

```text
request:  {"op": "run", "theorem": "limitSize", "value": {"record": {"a0": {"int": "7"}}}}
answer:   {"ok": {"list": [{"int": "0"}]}}
      or  {"error": "ValueError: step must not be zero"}
      or  {"rejected": "precondition"}
```

The `theorem` field carries the identifier of the unit or theorem under test.

An `error` is a result that the original documents or that the model represents, and it is compared like a value. `rejected` means that a side did not take the input. The Lean driver rejects a value that the model's input type cannot hold, or one that fails a precondition. The driver of the original rejects an input when it cannot build the object that the function needs.

A driver that crashes, hangs or sends an invalid answer has given no outcome. The engine records an *incident*, restarts the process and leaves the input out of the comparison, because the fault may lie in our driver. An error that the comparison policy does not declare is an incident too. If a failure of the original is behavior that we want to compare, its driver catches it and reports a declared error. The Rust driver for raft-lean-squad does this with panics.

## Which inputs are in the domain?

Running the original decides whether an input is valid. A Lean precondition does not, because a precondition that is too strong would then remove the inputs that expose it.

The generator may still narrow the domain, and it has to declare each restriction with its source. A *checked* restriction is enforced by the original's code, so running the original confirms it. A *documented* restriction appears only in the documentation, such as the sorted array that binary search expects. A *budget* restriction is a size limit that keeps runs short. Discrepancies are recorded with the restrictions that were active.

In the design, the author of the generator sees only the original. Otherwise the generator can copy the assumptions of the model about which inputs matter. The generator also needs no proof of being right: a poor one wastes runs or misses discrepancies, but it cannot create a discrepancy from two sides that agree. How the generator draws from the domain belongs to [step 3](3-property-based-differential-testing.md).

## When are two outcomes equal?

The default is exact equality of values and errors. Each deviation is stated. For julia-in-lean, all NaN values count as equal and exceptions are compared by class, because the model shortens some messages. In the batch of 13 models, failures are compared by their kind, and each project's document names its exceptions.

A loose policy hides errors, and a strict one reports differences that no user would call wrong. `cborg` shows the second effect: 99 of its 164 tests differ somewhere, and most of them differ only in how a failure is described.

## When do we accept a harness?

The two kinds of mistake in a harness have different consequences:

| Mistake | What happens | Who notices |
|---|---|---|
| The harness reports a difference that does not exist | A false discrepancy | Step 4, which reproduces each one without the harness |
| The harness hides a difference | Both sides agree | Nobody, unless the harness is checked for it |

Both have happened. In FalkorDB, the test `vm:tensor` first showed 920 differences that came from our driver, which did part of the bookkeeping itself. In python-formalization, `islice_C` reported two for the same reason. An example of the second kind is a test in the raft-lean-squad project itself: it compares the model with a copy of the model written in Rust, and not with the real code.

The first group of checks asks whether the harness is correct:

| Check | What it detects |
|---|---|
| Both drivers build and answer | Missing or broken code |
| Round trip: a value sent to a driver and back is unchanged | Wrong encoding or decoding |
| Determinism: the same input gives the same outcome again, in another order and in a fresh process | Hidden state, time, randomness |
| Upstream examples: the drivers reproduce expected results from the original's own tests | A wrong call, swapped arguments |

The second group asks whether the harness can show a difference:

| Check | What it detects |
|---|---|
| Real targets: each driver calls the unmodified `f` or `m` | A driver that computes the answer itself or calls a copy. For Lean, the references between definitions show this, as in [step 1](1-pairing.md#what-are-the-three-stages). For the original, a trace or coverage of the run does |
| Real comparisons: the share of inputs on which both sides gave a result of the function | Inputs that end before the function is called |
| Planted errors: a small error in a copy of the Lean side is reported | A harness that compares too little, or a policy that accepts too much |

If a check fails, the agent gets the failure and repairs the harness. It does not see the planted errors, because it could otherwise write a harness that finds only those. The checks lower the risk and do not remove it, so step 4 still reproduces each discrepancy without the harness.

## What happens to inputs outside a precondition?

Inputs that violate a documented original-side precondition must be rejected (`{"rejected": "precondition"}`) so they are counted separately rather than tallied as agreement. If both drivers instead return a synthetic error string such as `OutsidePrecondition`, the engine sees two equal answers and inflates the agreement count without comparing the target function.

For example, in an initial `raft-lean-squad` run across all 44 tests (4,407,065 inputs), 114,621 inputs (2.6%) hit a precondition guard before calling the target function:

| Test | Not compared | Share of its inputs |
|---|---:|---:|
| `restore` | 36,416 | 36.3% |
| `maybePersistSnap` | 35,876 | 35.8% |
| `applyAppendEntries` | 24,218 | 24.1% |
| `maybeAppend` | 10,040 | 10.0% |
| `commitTo` | 8,071 | 8.1% |

Using `{"rejected": "precondition"}` (or declaring the precondition as a `Restriction` with its upstream citation) keeps precondition exclusions distinct from true functional agreements.

## What happens to `log2`?

Both drivers are generated, and each serves all 4,125 combinations of definitions and types. The entries for `log2` contain only the call:

```julia
"f04039" => raw"let g = (x0,) -> (Base.:(log2))(x0); Entry{typeof(g),Tuple{Float64,}}(g, false) end",
```

```lean
def f04039 : List String → Option String := Wire.Run.run fun x0 => @JuliaLean.base.special.log.log2_64 x0
```

The float `5.0e-324` travels as its bit pattern, which is 1. The outcomes come back as bit patterns too, so printing cannot lose digits. Conversion is shared code for each type, so a new signature made of known types needs no new code.
