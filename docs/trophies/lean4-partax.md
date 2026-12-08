# What Diffo found in tydeu/lean4-partax

**Date:** 2026-12-07

## TL;DR

[tydeu/lean4-partax](https://github.com/tydeu/lean4-partax) compiles Lean 4's runtime parser descriptors into monadic parsers (`Partax/Basic.lean` and `Partax/LParse.lean`). Diffo ran all 58 accepted function pairs against Lean `v4.3.0`, the version that `lean-toolchain` names. Thirty-eight agreed on every input. Twenty differed on 5,297 inputs, and we reproduced all 20 without the generator and the classifier of Diffo, on the unmodified Lean 4 parser library and the unmodified model. Seventeen units (3,198 inputs) are errors of the model, from 9 causes: three in `skipIgnoredToken` propagate through `consumeIgnored` into 10 lexer and token units, and six sit in individual combinators and primitives (`unexpectedEOIMessage`, `LParseT.run`, `isFollowedBy`, `LParse.mergeOrElse` / `choice`, `longestMatch` in `LParse.category`, and `skipEscapeSeq`). The remaining three units (2,099 inputs — `skipToSatisfy`, `LParse.skipIgnoredToken`, and `next`) come from our pairing of helpers whose docstrings specify a single-token or non-EOI-checking contract against multi-token or EOI-checking Lean counterparts, and are not counted as errors. Reported as [lean4-partax #2](https://github.com/tydeu/lean4-partax/issues/2).

| # | Where | Function | Wrong inputs | Example | Lean 4.3.0 | Model (`Partax`) |
|---|---|---|---|---|---|---|
| 1 | **Model** | `unexpectedEOIMessage`, `throwUnexpectedEOI` | Every end-of-input diagnostic | `()` / `[]` | `"unexpected end of input"` | `"unexpected end-of-input"` |
| 2 | **Model** | `LParseT.run` | Every successful monad-transformer parse that advances the cursor | `'9'`, `""`, `true` | `('9', 1)` | `('9', 0)` |
| 3 | **Model** | `isFollowedBy`, via `notFollowedBy` and `LParse.notFollowedBy` | Inputs where the forbidden parser succeeds | pattern `"1"`, input `"1"` | fails at cursor `0` | fails at cursor `1` |
| 4 | **Model** | `LParse.mergeOrElse`, `choice` | Alternatives that consume input before failing | `""`, `[" -/"]`, input `" "` | throws `ParseError` | backtracks to `""` at cursor `0` |
| 5 | **Model** | `longestMatch` (used by `LParse.category` and `trailingLoop`) | Equal-length matches, or a later branch failing farther than an earlier `.ok` | `"a"`, `["a"]`, input `"a"` | `choice` node `[0, 1]` | overwrites with `"1"` |
| 6 | **Model** | `skipEscapeSeq`, via `LParse.strLit.loop` | String literals with an invalid escape character | `"\"\\q\""` | throws `ParseError` | cursor `4` |
| 7 | **Model** | `LParse.skipIgnoredToken` (tabs), and 9 units via `consumeIgnored` | Trivia containing `'\t'` | `"\t"` / `"a\t"` | throws `ParseError` | consumes `'\t'` |
| 8 | **Model** | `LParse.skipIgnoredToken` (`--` at EOI), and 5 units via `consumeIgnored` | Line comment `--…` not terminated by `'\n'` | `"--"` / `"max -- hi"` | consumes to EOI | rolls back `--`, or fails `checkEOI` |
| 9 | **Model** | `LParse.skipIgnoredToken` (`atomic` rollback), via `LParse.fieldIdx` | Unterminated `/-` in trailing trivia | `"1/- "` | throws `ParseError` | rolls back `"/- "`, succeeds at cursor `1` |

The model is at commit `cae09f613655da2ecae3f4e079fd8f9928159157`, built with Lean `4.3.0`. The original is `leanprover/lean4` at tag `v4.3.0` (`8e5cf6466061e7660353d7c3d9b69f744ac29edd`).

## Why the 9 causes arise in Partax

1. **Hyphenated EOI message (`Partax/Basic.lean:40-44` vs `src/Lean/Data/Parsec.lean:105` and `src/Lean/Parser/Basic.lean`).** `unexpectedEOIMessage` is `"unexpected end-of-input"`, and `throwUnexpectedEOI` delegates to it. Lean's `Parsec.unexpectedEndOfInput` and `ParserState.mkEOIError` spell it `"unexpected end of input"` without hyphens (2,021 inputs across 2 units).
2. **`LParseT.run` drops the updated parser state (`Partax/LParse.lean:251-258`).** Line 253-254 matches `(← p ctx s)` with `| (.ok a, _) => pure (a, s)`, discarding the post-parse `LParseState` and returning the entry state `s` (674 inputs of `LParseT.run`, unlike `LParseM.run` at line 221 which returns `(.ok (a, s'))`).
3. **`isFollowedBy` forgets to restore the cursor on success (`Partax/Basic.lean:192-199`).** Line 192 documents `/-- Apply p, backtrack, and return whether p succeeded. -/`, yet:
   ```lean
   @[inline] def isFollowedBy (p : m α) : m Bool :=
     checkpoint fun restore => try p *> pure true catch _ => restore; pure false
   ```
   `restore` runs only in the `catch` arm. When `p` succeeds, `notFollowedBy` (and `LParse.notFollowedBy` at `Partax/LParse.lean:291`) calls `throwUnexpected msg` at the cursor left by `p` instead of rolling back to the checkpoint as `Lean.Parser.notFollowedBy` (`src/Lean/Parser/Basic.lean:329`) does (30 inputs across 2 units).
4. **`LParse.mergeOrElse` and `choice` backtrack after consumed input (`Partax/LParse.lean:267-283` and `Partax/Basic.lean:243-244` vs `src/Lean/Parser/Basic.lean:1232`).** `Compile.lean` compiles `Lean.Parser.orelse` (`<|>`) into `<|>` on `LParseM`, whose `MonadOrElse` instance is `LParse.mergeOrElse`: on any error of `p1`, `mergeOrElse` restores the entry state `s0` and tries `p2` even when `p1` already consumed input (`" -/"` consumes `' '` and fails on `' '`), whereas Lean's `orelseFn` / `anyOfFn` backtracks only when `s.pos == initPos`. In addition, `Basic.choice` runs `ps.toSubarray.popFront.foldr (· <|> ·) ps[0]`, trying `ps[0]` last (51 inputs).
5. **`longestMatch` (used by `LParse.category` and `trailingLoop`) overwrites ties and ignores farther errors (`Partax/Basic.lean:373-405` and `Partax/LParse.lean:660, 684` vs `src/Lean/Parser/Basic.lean`).** `Basic.longestMatch` documents "searching for the last longest match", which `LParse.category` and `LParse.trailingLoop` use directly to parse Lean syntax categories. When two candidates succeed at the same `newTail` (`oldTail ≤ newTail`, line 389), `longestMatch` replaces the earlier result instead of merging tied syntax results into a `choice` node (87 inputs); and once any candidate has succeeded (`res = .ok ..`, line 398), a later candidate that consumes more input before failing is ignored (`| .ok .. => loop res oldTail (i+1)`), whereas `longestMatchFn` fails (9 inputs).
6. **`skipEscapeSeq` accepts arbitrary escapes (`Partax/LParse.lean:506-510, 521-526` vs `src/Lean/Parser/Basic.lean`).** After `'\\'`, `skipEscapeSeq` checks `'x'` and `'u'` and falls through to `| _ => pure ()`, accepting invalid escapes such as `\q` in `LParse.strLit.loop` and `LParse.charLit` (61 inputs).
7. **Tabs accepted as whitespace (`Partax/LParse.lean:188` vs `src/Lean/Parser/Basic.lean:274`).** `skipIgnoredToken` tests `c.isWhitespace`, which is `true` for `'\t'`, whereas `Lean.Parser.whitespace` rejects tabs (`"tabs are not allowed"`). Through `consumeIgnored` (trailing trivia after tokens), this affects 9 counted units: `consumeIgnored` (82), `name` (23), `fullInput` (20), `LParseT.run` (15), `LParseM.run` (15), `withoutForbidden` (15), `withForbiddenKeyword` (14), `identAtom` (7), and `LParser.map` (1).
8. **Line comments without a trailing newline (`Partax/LParse.lean:184-186`).** The `'-'` arm of `skipIgnoredToken` runs `skipChar '-'; skipTillChar '\n'`. When a `--` comment reaches EOI without `'\n'`, `skipTillChar` throws EOI and `atomic` rolls `skipIgnoredToken` back, leaving `"--"` unconsumed where `Lean.Parser.whitespace` consumes to EOI. Through `consumeIgnored`, this affects 5 counted units: `consumeIgnored` (48), `LParseM.run` (5), `fullInput` (3), `withoutForbidden` (3), and `withForbiddenKeyword` (3).
9. **`atomic` rollback of unterminated block comments in `skipIgnoredToken` (`Partax/LParse.lean:178-190`).** Wrapping `skipIgnoredToken` in `atomic` means an unterminated block comment (`"1/- "` in `LParse.fieldIdx`, 11 inputs) rolls back cleanly at `"/- "` so `consumeIgnored` succeeds at position `1` instead of reporting an unterminated comment error.

## Why the proofs did not rule them out

Partax holds six theorems in all, every one of them a termination helper about `String.next` advancing byte positions; no theorem mentions any of the 17 erroneous definitions (theorem audit: all 17 units and 3,198 inputs have reason `no_theorem`).

## What we do not count as an error

Three differing units (2,099 inputs) come from our own pairing (`harness`) and are not counted as errors:

- **`Partax.next` vs `Lean.Parsec.anyChar` (178 inputs):** `Partax/Basic.lean:98` explicitly documents `/-- Returns the next character in the input. Does not check for end-of-input. -/`; the EOI-checking counterpart of `Lean.Parsec.anyChar` is `Partax.next1` (`Basic.lean:127`), which was also connected and agreed on all 1,050 inputs.
- **`Partax.skipToSatisfy` vs `Lean.Parser.takeUntilFn` (1,052 inputs):** `skipToSatisfy` (`Partax/Basic.lean:311-319`) takes `(expected : List String := [])` and is called only by `LParse.identAtom` (`LParse.lean:401`) as `skipToSatisfy isIdEndEscape ["end of identifier escape"]`, where throwing EOI when `»` is missing is its intended behavior.
- **`Partax.LParse.skipIgnoredToken` vs `Lean.Parser.whitespace` (869 inputs):** `LParse.lean:177` documents `skipIgnoredToken` as `/-- Skip a single whitespace character or a comment. -/`, whereas `Lean.Parser.whitespace` skips zero or more (the counterpart of `LParse.consumeIgnored = skipMany skipIgnoredToken`, tested separately).

Thirty-eight connected units agreed on every input; 66,118 of the 71,415 inputs agreed in all. Twenty-six candidate pairs marked for review, one rejected by the source check (`Partax.resolveGlobalNameNoOverload?`), and 56 unpaired definitions are documented in `experiments/sample/models/17/NOTES.md`.

## What was tested

This model is the seventeenth of the 20 that the sampling protocol draws. An agent, `codex`, connected it in one session of four hours at most. It built Partax on Lean `4.3.0`, enumerated 2,622 definitions, and sent 141 candidates to pairing. The pairing accepted 58, and all 58 got a unit.

Each unit ran on 1,000 inputs drawn by `generator.py` from `units.py`, plus boundary seeds (empty strings, tabs, line and block comments with and without terminators, string escapes, and multi-byte UTF-8 characters). The seed was `2026120717`, and `kit/run.py models 1000 2026120717 8` ran the inputs on eight processes.

The clock ran from 08:06:23 to 08:47:05, which is 2,442 s, on a machine with 80 cores whose load was 7 to 171. Diffo classified 71,415 inputs without worker failures. Differences were present in the first check inside the clock, at 08:43:33 (37 minutes after the clock began).

| Unit | Original | Inputs | Different | Errors |
|---|---|---:|---:|---|
| `Partax.skipToSatisfy` | `Lean.Parser.takeUntilFn` | 1,339 | 1,052 | not counted (`harness`) |
| `Partax.throwUnexpectedEOI` | `Lean.Parser.ParserState.mkEOIError` | 1,020 | 1,020 | 1 |
| `Partax.unexpectedEOIMessage` | `Lean.Parsec.unexpectedEndOfInput` | 1,001 | 1,001 | 1 |
| `Partax.LParse.skipIgnoredToken` | `Lean.Parser.whitespace` | 1,059 | 869 | not counted (`harness`) |
| `Partax.LParseT.run` | `Lean.Parser.ParserFn.run` | 1,362 | 689 | 2, 7 |
| `Partax.next` | `Lean.Parsec.anyChar` | 1,050 | 178 | not counted (`harness`) |
| `Partax.LParse.consumeIgnored` | `Lean.Parser.whitespace` | 1,059 | 130 | 7, 8 |
| `Partax.longestMatch` | `Lean.Parser.longestMatchFn` | 1,400 | 96 | 5 |
| `Partax.LParse.strLit.loop` | `Lean.Parser.strLitFnAux` | 1,019 | 61 | 6 |
| `Partax.choice` | `Lean.Parser.anyOfFn` | 1,400 | 51 | 4 |
| `Partax.LParse.fullInput` | `Lean.Parser.runParserCategory` | 1,128 | 23 | 7, 8 |
| `Partax.LParse.name` | `Lean.Parser.identFnAux` | 1,060 | 23 | 7 |
| `Partax.LParseM.run` | `Lean.Parser.ParserFn.run` | 1,399 | 20 | 7, 8 |
| `Partax.LParse.withoutForbidden` | `Lean.Parser.withoutForbidden` | 1,385 | 18 | 7, 8 |
| `Partax.LParse.withForbiddenKeyword` | `Lean.Parser.withForbidden` | 1,385 | 17 | 7, 8 |
| `Partax.LParse.notFollowedBy` | `Lean.Parser.notFollowedBy` | 1,397 | 15 | 3 |
| `Partax.notFollowedBy` | `Lean.Parser.notFollowedBy` | 1,397 | 15 | 3 |
| `Partax.LParse.fieldIdx` | `Lean.Parser.fieldIdx` | 1,058 | 11 | 9 |
| `Partax.LParse.identAtom` | `Lean.Parser.identFnAux` | 1,035 | 7 | 7 |
| `Partax.LParser.map` | `Lean.Parser.withResultOf` | 1,362 | 1 | 7 |

The harness passed all four checks: codec (2,012 round trips per adapter), determinism (2,002 observations across three passes per adapter), the 2 upstream trie fixtures (`tests/compiler/trie.lean`), and the fourth check after the clock, which kept 4 planted errors out of 39 tried (`atomic`, `checkColEq`, `skipSatisfy`, and `skipChar`) and detected 4 of 4. Neither `lean4-partax` nor `lean4` was modified (`model_changes = 0`).

## What the driver looks like

Both drivers are Lean `4.3.0` executables (`Original.lean` calling `Lean.Parser` / `Lean.Parsec` and `Driver.lean` calling `Partax`) speaking one JSON line per request over `DiffoWire.lean`. On `Partax.LParseT.run`, `Driver.lean` lifts `LParse.rawCh c true` into `LParseT Id` and returns `(syntax, state.inputPos.byteIdx)`:

```text
{"op":"run","theorem":"Partax.LParseT.run","value":{"record":{"a0":{"str":"9"},"a1":{"str":""},"a2":{"bool":true}}}}
original: {"ok":{"tuple":[{"tuple":[{"str":"atom"},{"str":"9"}]},{"int":"1"}]}}
lean:     {"ok":{"tuple":[{"tuple":[{"str":"atom"},{"str":"9"}]},{"int":"0"}]}}
```

## Where the report stands

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 to 9 | All nine errors across the 17 units | [lean4-partax #2](https://github.com/tydeu/lean4-partax/issues/2) | 2026-12-07 | Awaiting maintainer feedback |

Several causes have one-line fixes: `| (.ok a, s) => pure (a, s)` in `LParseT.run` (`Partax/LParse.lean:254`), `try p <* restore *> pure true` in `isFollowedBy` (`Partax/Basic.lean:194`), rejecting `'\t'` and allowing EOI on `--` in `skipIgnoredToken` (`Partax/LParse.lean:186-188`), and removing the hyphens in `unexpectedEOIMessage` (`Partax/Basic.lean:41`).

## Appendix: Reproduction

The script sends the reduced input of every difference to the two drivers of the run, built by the commands in `experiments/sample/models/17/NOTES.md`, without the generator or the classifier of Diffo. Pass unit names to run a subset.

```bash
python3 experiments/sample/repro/17/drivers.py experiments/sample
```

Direct reproduction without Diffo on a checkout `M` of `lean4-partax` at `cae09f6` (whose toolchain is Lean `4.3.0`):

```bash
cd "$M" && lake env lean --stdin <<'EOF'
import Partax
open Lean Partax
def ictx := Parser.mkInputContext "9" "<input>"
def ctx := mkLParseContext ictx
#eval ((LParseT.run ctx {} (liftM (m := LParseM) (LParse.rawCh '9' true) : LParseT Id Syntax)).run).map fun (stx, s) => (stx, s.inputPos.byteIdx)
#eval match (Partax.notFollowedBy (Partax.skipChar '1') "digit" : LParseM PUnit) (mkLParseContext (Parser.mkInputContext "1" "<input>")) {} with
  | .ok _ s => (true, s.inputPos.byteIdx)
  | .error _ s => (false, s.inputPos.byteIdx)
EOF
```

Lean prints `Except.ok ('9', 0)` (cursor `0` instead of `1`) and `(false, 1)` (cursor `1` instead of `0`).
