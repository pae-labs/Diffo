# Step 1, pairing: which definition models which function?

## TL;DR

Pairing recovers the correspondence between the definitions of a Lean model and the functions of the original. A pair is a claim about intent: this definition is meant to model that function. We start from the definitions and not from the theorems, and we pair every copy of a function. The design has three stages: enumerate the definitions, propose pairs with evidence, and validate them without dropping a pair because the two sides differ.

## What is a pair?

The inputs are a fixed commit of the original and a fixed commit of the model. We modify neither, and the authors give no help. The model must be executable, because the next steps run it.

A pair consists of a function `f` of the original, a Lean definition `m`, the correspondence between their arguments and results, and the evidence for it. The [overview](0-overview.md#which-property-do-we-test) writes the property as `obs_f(x) ≈ obs_m(x)`. Each side of it contains the function and two conversions:

```text
obs_f(x) = encode_f(f(decode_f(x)))
obs_m(x) = encode_m(m(decode_m(x)))
```

Pairing chooses `f`, `m` and which arguments correspond. [Step 2](2-harness.md) implements the conversions. Several definitions can model the same `f`, so the result is a relation and not a one-to-one map.

A test is not the same as a definition. One test can call several definitions, some of them only to build the input or to read a state. The 44 tests for raft-lean-squad name 90 definitions. We therefore count definitions and tests separately.

## Why do we start from the definitions?

Testing only definitions that a theorem mentions would miss errors such as `log2` in `julia-in-lean`. The theorem there is about `MathFuncs.log2`, which is right, while the wrong definition is `log2_64`. Testing only proved definitions hides a wrong copy next to a proved one.

Two conditions limit the list. Inputs and outputs must be expressible as plain data, such as numbers, text, lists and records. A definition that acts on a state must be reachable through a sequence of calls that builds the state. If a theorem mentions a definition, that exact definition is paired too, because Lean can compile a definition to other code than the code used in proofs.

## Which mistakes can pairing make?

The two kinds of mistake have different consequences, and the design follows from this.

| Mistake | What happens | Consequence for the design |
|---|---|---|
| Two functions are paired that were not meant to agree | The two sides usually differ on many inputs, so a person looks at the pair | A proposal may be wrong, since later steps can correct it |
| A pair is missing | Nothing happens, and an error in that definition stays hidden | The list of definitions has to be complete, and each one left out needs a reason |

For the same reason we do not select pairs by similar behavior. That would remove the wrong definitions that we look for.

## What are the three stages?

**Enumerate** lists the definitions of the compiled model with their types. Lean itself provides the list, so no source text is parsed. Propositions, types, and definitions that cannot be executed are separated. Every other definition ends with one status: compared, used only as support, reached through another definition, or left out with a reason.

**Propose** collects candidates and records their evidence. The strongest evidence is a citation of the source or a table written by the project. Names and types come next. An agent that reads both bodies covers the rest, and it has to quote a line from each side so that a script can check the quotes. When a pair is accepted, the other definitions that model the same function are looked for too.

**Validate** checks that both functions exist, that the types fit and, where the language allows it, that the original really runs the named function. A short trial run then finds swapped arguments and wrong conversions. A pair that differs on almost every input is marked for review and not removed.

## How do we pair code with state?

For an object with state, the unit is a sequence of operations. The generator draws the sequence, both drivers apply it to their own object, and the outcome includes what can be observed after each step. PBT tools call this stateful testing. One operation of the original may correspond to several Lean functions or the reverse, so the operations are chosen at a level that both sides share.

Ten of the 44 tests for raft-lean-squad work this way, for example on the replication progress of a follower. In Haskell `cborg`, the test that decodes a random list of values from input cut into pieces found two errors in the original library.

## What happens to `log2`?

A Lean program lists `base.special.log.log2_64` with its type and the lines in Julia's `base/special/log.jl` that its comment cites. A Julia script looks for methods that start inside those lines. It asks Julia which method `log2` runs for a `Float64` argument, and the answer is one of them. The result type that Julia infers also fits the Lean type, so the pair is accepted. Names are compared only if several Julia functions fit, or if a definition has no citation and takes the one before it.

Of the 12,396 Lean definitions with a citation, 441 were tested this way, plus 21 that share the citation of the definition before them. Most of the others take a type (7,709) or another function (1,898) as an argument, so there is no plain input to send. With its argument types, a definition gives one or more combinations: `log2` on `Float32` and `log2` on `Float64` are two. The 462 definitions gave 4,125 combinations.

## Pairing procedures in practice

Diffo supports three pairing procedures depending on how the model is structured:

| Procedure | Used for | Enumerate | Propose | Validate |
|---|---|---|---|---|
| Citation script | Models that cite upstream source lines (e.g. `julia-in-lean`, 462 definitions) | From compiled Lean, definitions with a source citation or adjacent to one | Source citation | Dispatched method in original runtime, result type, and name |
| Agent-assisted pairing | General multi-module formalizations | Enumerated definitions from the Lean build | Agent inspects both codebases and quotes source lines | Source-quote check and harness qualification |
| [`diffo prepare --auto`](../cli.md) | Single-pair fast-path across the 8 built-in ABIs | Static scan for supported signatures | Language model ranks compatible signatures and quotes both sides | Compiles the selected pair and validates adapters against native calls |
