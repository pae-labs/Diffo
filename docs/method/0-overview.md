# Method overview: testing a Lean model against the program it describes

## TL;DR

Diffo takes a program and an executable Lean model of it and looks for inputs on which the two behave differently. It then asks why the theorems proved about the model did not rule those inputs out. The testing technique is property-based testing of a differential property: for every generated input, the original and the model must have the same observable outcome. The method has four steps: pair the functions, build a harness for each pair, test, and explain each difference. Neither side is trusted as correct, and a run without a difference does not prove that the two are equivalent.

## What problem does the method solve?

A theorem proved in Lean describes the model. It says something about the original program only if the model behaves like the original, and Lean does not check that. We call a model *faithful* on an input if its observable outcome there equals the outcome of the original.

julia-in-lean, a Lean model of Julia's base library, shows the gap. Julia computes `log2(5.0e-324)` as -1074, and the model behind the public function returns -1023. The project has a proved theorem that `log2(2^k) = k` for every `k` from -1074 to 1023, which covers this input. The theorem is about a second definition of `log2` in the same model, and that one is right. The four documents below use this example throughout.

## Which property do we test?

Let `f` be a function of the original and `m` a Lean definition that models it. For an input `x`, `obs_f(x)` and `obs_m(x)` are the observable outcomes: a returned value, an error, or a refusal of the input. The relation `≈` is the comparison policy, which says when two outcomes count as equal. The property is

```text
for all x in D:  obs_f(x) ≈ obs_m(x)
```

where `D` is the input domain of the pair. An input that breaks the property is a *discrepancy*. It becomes an *error* only after it has been reproduced without Diffo and traced to a cause in one of the two sides.

The property has the same form for every pair, so nobody has to write a specification for each function, and functions without a theorem can be tested too. The theorems come in afterward. The [problem definition](problem-definition.md) says what they would have to state to rule a discrepancy out, and the last step finds out why they did not.

## What are the four steps?

| Step | Takes | Produces | Who does it today |
|---|---|---|---|
| 1. [Pairing](1-pairing.md) | The original and its Lean model | Pairs of functions, or of call sequences | A script where the model cites its source, otherwise an agent |
| 2. [Harness construction](2-harness.md) | One pair | Two drivers, an input generator and a comparison policy | An agent or a script writes them, and `diffo` can check them |
| 3. [Property-based differential testing](3-property-based-differential-testing.md) | A harness | Reduced discrepancies | The fixed engine |
| 4. [Explanation](4-explanation.md) | A discrepancy | A confirmed error, and the reason why the proofs allow it | People and agents |

Steps 1 and 2 differ for every project. The engine in step 3 is the same for all of them, because it sees only encoded values and never the source language. Evaluated originals span C, C++, Go, Haskell, Java, JavaScript, Julia, Python, Rust, and TypeScript.

Step 4 needs judgment. A discrepancy can come from the model, from the original, from a mistake in our driver, or from a difference that the project documents.

## Terminology

| Term | Meaning here | Reference |
|---|---|---|
| Differential testing | Running several programs on the same input and treating a difference as a possible bug | McKeeman 1998; [NEZHA](https://www.ieee-security.org/TC/SP2017/papers/390.pdf) calls the programs "cross-referencing oracles" |
| Property-based testing (PBT) | Checking an executable property on many generated inputs | [QuickCheck](https://doi.org/10.1145/351240.351266) |
| Differential property | A property that compares the system under test with another implementation of the same functionality | [Goldstein et al., ICSE 2024](https://doi.org/10.1145/3597503.3639581), who add that it is often called a model-based property |
| Executable model | A Lean definition that can be run as well as reasoned about | [Cedar](https://arxiv.org/abs/2407.01688) |
| Discrepancy | An input on which the two sides differ | NEZHA |
| Generator | The program that draws inputs from the input domain | PBT literature |
| Driver | The small program that decodes an input, calls one side and encodes the outcome | Fuzzing literature, for example [this study of fuzz drivers](https://arxiv.org/abs/2307.12469) |
| Harness | Both drivers, the generator and the comparison policy together | Used here for the complete four-part bundle (some fuzzing papers, such as [HarnessAgent](https://arxiv.org/abs/2512.03420), use *harness* and *driver* interchangeably) |
| Stateful testing | Generating sequences of calls as well as data | [Hypothesis](https://hypothesis.readthedocs.io/en/latest/stateful.html) |
| Test-case reduction | Making a failing input smaller while it still fails. PBT papers usually say *shrinking* | [MacIver and Donaldson, ECOOP 2020](https://doi.org/10.4230/LIPIcs.ECOOP.2020.13) |
| Mutation testing | Planting small errors to measure how many the tests detect | [Etna](https://lemonidas.github.io/pdf/ETNA.pdf) uses it to evaluate PBT generators |
| Triage | Sorting failures: removing duplicates, setting priorities, reducing inputs | [Manès et al.](https://arxiv.org/abs/1812.00140) |
| Too strong, too weak | A specification that forbids wanted behavior, or allows unwanted behavior | [IronSpec](https://www.usenix.org/system/files/osdi24-goldweber.pdf) |

Note on terminology distinctions:
- We say *too strong* / *too weak* rather than *sound* / *complete* for specifications because formalization papers use *sound* in opposite directions (compare [Verina](https://arxiv.org/abs/2505.23135) and [Intent Formalization](https://arxiv.org/abs/2603.17150)).
- Neither side is called an *oracle*, *reference implementation*, or *pseudo-oracle* ([Barr et al.](https://doi.org/10.1109/TSE.2014.2372785)): both the Lean model and the original program can be wrong, and Lean models are typically written by reading the original rather than independently.
- Absence of discrepancies on a finite test budget does not establish *equivalence* unless the input domain was exhausted.

## How does this differ from earlier work?

The underlying testing technique is well established. The QuickCheck paper notes that comparing a program with another version or an executable specification can be written as a property. In the study by Goldstein et al., differential properties were the most widely implemented kind. Cedar compares its Rust code with a Lean model on millions of random inputs and calls this differential random testing.

Three things differ in this setting: the model was authored externally, so pairs and drivers must be reconstructed from the outside; the model itself is under test rather than assumed authoritative; and each confirmed discrepancy is traced back to the Lean theorems to determine what the proofs did and did not say about it.

## What has the method found?

Across evaluated Lean formalizations and their original programs, Diffo has uncovered **148 confirmed errors across 19 projects** (138 in Lean models and 10 in original programs such as Haskell `cborg`, FalkorDB, Eclipse ELK, Jinja2, `verified-fips-in-rust`, and Pi). The [list of trophies](../trophies/README.md) documents every error, reproduction, and upstream report status.
