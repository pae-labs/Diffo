# What Diffo found in term-rewriting-lean

**Date:** 2026-12-03

## TL;DR

[term-rewriting-lean](https://github.com/NotBad4U/term-rewriting-lean) rewrites the Haskell library `term-rewriting` in Lean. The library reads, changes and prints terms such as `f(a, x)` and the rules for replacing them. Diffo ran 109 functions on both sides and found three errors, all in the model. They concern reading and printing. All functions for rewriting, matching and unification agree on every input. We reproduced the errors with both sides unmodified, without using Diffo. We reported them on 2026-12-03 in [term-rewriting-lean #2](https://github.com/NotBad4U/term-rewriting-lean/issues/2).

| # | Function | Wrong inputs | Example | Haskell | Model |
|---|---|---|---|---|---|
| 1 | `Term.fromString`, `Subst.fromString`, `Problem.fromString`, `ident`, `lex`, `par` | Texts with white space other than space, tab and the two line ends | `f(a` + vertical tab + `)` | `f(a)` | `f` applied to a symbol whose name ends in a vertical tab |
| 2 | `prettyProblem` | Problems without a theory or without a comment | Neither is given | an empty line for the theory, and a line end at the end | neither |
| 3 | `prettyProblem`, `prettyWST` | Comments of several lines | comment `one`, line end, `two` | `two` stays at the start of its line | `two` is indented by three spaces |

The model is at commit `c7946a665c7b012566bbba3cb1fbc6f1c736749e`, and the Haskell library at `197989058e0eabdb87dd4ad7ef7b354d0a877b73`. Lean files are in `TermRewritingLean`.

## Why the same text gives another term

```lean
-- Utils/Parse.lean:242
def spaces : Parser u Unit := skipMany (satisfy Char.isWhitespace)
```

Lean's `Char.isWhitespace` knows four characters: space, tab, line feed and carriage return. Haskell uses `isSpace`, which also accepts the vertical tab, the form feed, the no-break space and the other spaces of Unicode. `ident`, which reads names, has the same test at line 263. A character that the model does not take as white space becomes part of a name. So the model reads a different term, or a term where Haskell reports an error. This is the most serious of the three errors.

## Why problems are printed differently

In `prettyProblem` the model prints nothing for a part that is missing (`Problem/Pretty.lean:79` and `:88`). Haskell prints an empty line for a missing theory and a line end for a missing comment.

Both printers hand the comment to Lean's `Format.text`, which indents what follows a line end (`:52` and `:87`). Haskell writes the comment as it is. If `prettyWST` prints a problem and it is read again, the comment has the added spaces.

`TRANSLATION.md` in the project lists known differences in printing. Errors 2 and 3 are not among them. It also calls the reading part "Parsec-compatible", after the Haskell library that it replaces.

## Why the project did not notice

The model has no theorems. Its tests read examples with ordinary white space and print and read a comment of one line. No test calls `prettyProblem`. Nobody had predicted the errors, and all three were found by running.

## What we do not count as an error

- Very large numbers. Haskell reads the arity 18446744073709551618 into a machine integer and gets 2. The model keeps the number. Here the original is the one with an overflow.
- Alignment, line breaks in lists, and colours. `TRANSLATION.md` describes these. The alignment hides errors 2 and 3 in almost every printed problem, so we ran the printers a second time with Haskell's alignment turned off.
- Three answers that Diffo could not read. For `Ctxt.apply`, three answers are nested more than 128 levels deep. We compared these batches directly, and they agree.

## What was tested

Each test calls one function once. Functions that take another function got one fixed function each. Terms are random trees over a small set of names. For matching and unification the second term is made from the first, so that many pairs fit. Texts for the reading functions are printed terms with changes, and contain unusual white space on purpose. `units.py` has the details, and the shared settings apply. The text and position of error messages were not compared.

The recorded run used seed 41: 10,906,244 inputs in 9 minutes 32 seconds on 14 processes. 100 functions agree on every input.

| Function | Inputs | Different | First | Error |
|---|---:|---:|---:|---|
| `Term.fromString` | 100,105 | 475 | 175th | 1 |
| `Subst.fromString` | 100,090 | 28 | 3,540th | 1 |
| `Problem.fromString` | 100,008 | 1,237 | 201st | 1 for 316 inputs, large arity for 921 |
| `ident` | 100,303 | 27,357 | 2nd | 1 |
| `lex` | 100,015 | 1,053 | 495th | 1 |
| `par` | 100,004 | 49,044 | 5th | 1 |
| `prettyWST`, without alignment | 100,017 | 23,372 | 5th | 3 |
| `prettyProblem`, without alignment | 100,017 | 54,991 | 1st | 2, 3 |

The last two rows come from the second run with seed 42. With the errors fixed in a copy of the model, the five smaller reading functions and all printers agree on every input.

## What the driver looks like

```haskell
-- p/08/Original.hs
("Term.fromString", \[xs, s] -> opt wt (eith (T.fromString (strs xs) (toStr s))))
```

```lean
-- p/08/Driver.lean
fn "Term.fromString" (fun (xs : List String) (s : String) => got (Term.fromString xs s)),
```

In this exchange the text is a form feed and a space. Haskell finds no term, and the model finds a symbol with the name "form feed".

```text
request:  {"op":"run","theorem":"Term.fromString","value":{"record":{"a0":{"list":[]},"a1":{"str":"\f "}}}}
Haskell:  {"ok":{"none":null}}
Lean:     {"ok":{"tuple":[{"tuple":[{"str":"\f"},{"list":[]}]}]}}
```

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 to 3 | White space, `prettyProblem`, comments | [term-rewriting-lean #2](https://github.com/NotBad4U/term-rewriting-lean/issues/2) | 2026-12-03 | Awaiting maintainer feedback |

## How to fix

| # | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 | `TermRewritingLean/Utils/Parse.lean:242, 268` (`spaces`, `ident`) | Replace `Char.isWhitespace` with a predicate matching Haskell's `Data.Char.isSpace` over ASCII `0x09..0x0d`, `0x20`, `0xa0`, and the Unicode space code points (`fix.diff`). | Haskell's `term-rewriting` skips and stops identifiers at `Data.Char.isSpace`, whereas `Char.isWhitespace` accepts only space, tab, LF, and CR. | `lake build` and `lake exe tests` (125/125 pass before and after) from a clean checkout, `repro/08/run.sh` against Haskell `term-rewriting`, and re-running the smaller parser units. | Maintainer feedback on whether full Unicode `isSpace` is wanted (and no license file in the repository). |
| 2 | `TermRewritingLean/Problem/Pretty.lean:79, 88` (`prettyProblem`) | Emit `line` instead of `empty` when `prob.theory` or `prob.comment` is `none` (`fix.diff`). | Haskell's `prettyProblem` writes a blank line for an absent `Theory` block and a trailing newline when `Comment` is absent. | Same clean build and 125-test run, `repro/08/run.sh`, and the unaligned printer run (0 differences left). | Maintainer feedback on whether the shorter output was intentional. |
| 3 | `TermRewritingLean/Problem/Pretty.lean:52, 87` (`prettyWST`, `prettyProblem`) | Wrap comment strings in `Std.Format.nest (-3) (text c)` so `hang 3` does not indent lines after `\n` (`fix.diff`). | Haskell prints raw comment lines without adding indentation after embedded newlines, preserving comments across `prettyWST` followed by parsing. | Same clean build and 125-test run, `repro/08/run.sh`, and the unaligned printer run. | Maintainer feedback. |

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 08 && sh build.sh 08
sh repro/08/run.sh                             # without Diffo; saved as repro/08/output.txt
python3 kit/run.py p/08 100000 41 14           # the recorded run
python3 kit/run.py p/08/noalign 100000 42 5    # the printers without alignment
```
