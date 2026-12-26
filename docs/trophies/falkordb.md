# What Diffo found in FalkorDB and its Lean proofs

**Date:** 2026-12-03

## TL;DR

[FalkorDB](https://github.com/FalkorDB/FalkorDB) is a graph database. Its repository contains the Rust code and, under `proofs/`, Lean models of that code with proofs. Diffo ran 267 tests that call both. The most important result is a bug in the database: when a user's JavaScript function returns a whole number that does not fit into 64 bits, the database stores another number and reports no failure. The model rejects such numbers, and two proved theorems say that the code does too. We count this as an error because the theorems are false about the code. We count four others, two in the model and two where the Rust code looks wrong. All were reproduced with both sides unmodified, without using Diffo. The bug was reported on 2026-12-03 as [FalkorDB #4160](https://github.com/FalkorDB/FalkorDB/issues/4160), and number 4 in the table as [FalkorDB #4161](https://github.com/FalkorDB/FalkorDB/issues/4161). Number 3 was already known to the project. The two errors in the model, numbers 1 and 2, were reported the same day as [FalkorDB #4162](https://github.com/FalkorDB/FalkorDB/issues/4162).

The two errors in the model were fixed on 2026-12-06 in [FalkorDB pull request #4158](https://github.com/FalkorDB/FalkorDB/pull/4158). On 2026-12-09 a maintainer reproduced the other two on Rust `main` and typed them as bugs. Number 4 was fixed on 2026-12-17, when [FalkorDB pull request #4235](https://github.com/FalkorDB/FalkorDB/pull/4235) was merged. Number 0 is not fixed yet.

| # | Function | Example | Rust | Model | Which side looks wrong |
|---|---|---|---|---|---|
| 0 | Return value of a JavaScript function | `2n**64n+3n` | 3 | error "BigInt out of i64 range" | Rust |
| 1 | Reading a number in a query | `1.5e10` | one number, 1.5e10 | the piece `1.5e`, then the number 10 | model |
| 2 | JavaScript object to map | `({b: 1, a: null, __falkor_esc_a: 2})` | keys `b`, `a` | keys `b`, `a`, `a` | model |
| 3 | Name of a bracket in an error message | the token `[` | `'{'` | `'['` | Rust, already known |
| 4 | Map to JavaScript and back | `{a: 1, __proto__: point(1, 2), b: 2}` | only the point | the map with `a` and `b` | Rust |

Both sides are at commit `add693e1a4d53fa32ac594c7da4867600f9442a0`. Lean files are in `proofs/` and Rust files in `graph/src/`.

## Why a number changes silently

JavaScript has a type for whole numbers of any size, `BigInt`. FalkorDB stores 64-bit numbers, so it has to refuse the others. The code looks as if it did:

```rust
// graph/src/udf/type_convert.rs:306
.map_err(|_| "BigInt out of i64 range".to_string())?;
```

The conversion in front of this line, `to_i64`, does not fail for large values. It keeps the lowest 64 bits, so the message never appears for them. `2n**63n` becomes -9223372036854775808, and `2n**64n+3n` becomes 3.

The model does what the message says. These proved theorems are therefore false about the code:

```lean
-- proofs/algo_udf/AlgoUdf/MarshalThm.lean
theorem fromJs_big (H : Heap) (i : Int) :
    fromJs H (.big i) = if i64min ≤ i ∧ i ≤ i64max then .ok (.int i) else .error "BigInt out of i64 range"
theorem bigint_out_of_range : (fromJs H0 (.big (2 ^ 63))).toOption = none
```

The project has one test with a `BigInt`, and its value is in range.

A user can see this with two commands. We ran them on the official images of 2026-12-03. The image `edge`, which has the Rust code, returns 3 for `2n**64n+3n` and also stores 3 in a new node. The released version 4.22.6, which is written in C, reports an error in both cases. So the error came with the move to Rust.

## Why the other four answers differ

1. `floatLoop` in `lexer/FalkorLexerExtra.lean` reads the digits behind a decimal point. When it meets `e`, it returns and leaves the sign and digits of the exponent unread. Every number with a fraction and an exponent is affected. `1e5` is right. The theorems about the function do not say how long such a token is, and the project's `COVERAGE.tsv` marks the Rust function as proven.
2. An object may have both a key `a` and its escaped form `__falkor_esc_a`. Rust keeps one entry, with the later value. The model keeps both (`algo_udf/AlgoUdf/Marshal.lean:252`).
3. The Rust code has the names of square and curly brackets swapped, so `RETURN [1` gives "Invalid input '': expected '}'". The model shows the right bracket (`lexer/FalkorLexerExtra.lean:503`). The project knows this as issue #3555, which is open, and pull request #3675 has a fix.
4. In JavaScript, setting the key `__proto__` changes what an object inherits. If the value is a point, the whole object looks like a point when it comes back, and the other entries are lost. The model drops the key (`Marshal.lean:84, 129`). The theorem `proto_key_dropped` states this only for an integer, where it is right. This error also shows in the official image `edge`, and version 4.22.6 returns the map with `a` and `b`.

On 2026-12-03 we searched all 3,988 issues and pull requests with their comments and review comments. We found no report of number 0 or 4. The commit that we tested was still the newest one on the default branch.

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 0 | Integer beyond 64 bits from JavaScript | [FalkorDB #4160](https://github.com/FalkorDB/FalkorDB/issues/4160) | 2026-12-03 | Confirmed on 2026-12-09: a maintainer reproduced it on Rust `main` (`2ad2e04750`) and set the type to Bug. Fix offered in [FalkorDB pull request #4509](https://github.com/FalkorDB/FalkorDB/pull/4509) on 2026-12-25; not merged yet |
| 4 | Map with a point under `__proto__` | [FalkorDB #4161](https://github.com/FalkorDB/FalkorDB/issues/4161) | 2026-12-03 | Confirmed on 2026-12-09: a maintainer reproduced it on Rust `main` (`2ad2e04750`) and set the type to Bug. Fixed in [`d5e90b8`](https://github.com/FalkorDB/FalkorDB/commit/d5e90b814846edd72a3d49c6d0dfd20841ecd4b6), merged in [FalkorDB pull request #4235](https://github.com/FalkorDB/FalkorDB/pull/4235) on 2026-12-17. Closed as completed on 2026-12-17 |
| 3 | Wrong bracket in error messages | [FalkorDB #3555](https://github.com/FalkorDB/FalkorDB/issues/3555), not by us | no need | Known before |
| 1, 2 | The two errors in the model | [FalkorDB #4162](https://github.com/FalkorDB/FalkorDB/issues/4162) | 2026-12-03 | Fixed in [FalkorDB pull request #4158](https://github.com/FalkorDB/FalkorDB/pull/4158), merged on 2026-12-06 as `9123fe3` |

The issue about the model suggests a change for each of the two errors (`fix.diff`). Applied to a clean checkout of `add693e`, the examples in the issue give the same results as Rust, and all 35 proof projects pass `proofs/lean_ci.sh` without a change to any proof.

A maintainer fixed both in the Lean models on 2026-12-06 and agreed that the Rust code was right. `floatLoop` now reads the sign and digits of an exponent after a fraction (theorem `lexNum_frac_exp`), and `fromJs` keeps the first place and the last value of a repeated key (theorem `fromJs_dup_key_last_wins`). We checked `9123fe3` as well: all 35 proof projects pass `proofs/lean_ci.sh`, and `Findings.lean` agrees with Rust on both items. We also wrote and tested fixes for the two Rust errors ([#4160](https://github.com/FalkorDB/FalkorDB/issues/4160) and [#4161](https://github.com/FalkorDB/FalkorDB/issues/4161)) in `fix-4160.diff` and `fix-4161.diff`.

On 2026-12-14 a contributor of FalkorDB reported 32 more places where the Lean models in `proofs/` differ from the Rust code, as [FalkorDB #4253](https://github.com/FalkorDB/FalkorDB/issues/4253). The report says that it used differential auditing as the Diffo paper describes it, and that each harness first had to catch 95% of the errors planted in its model. A maintainer confirmed them as bugs in the Lean models and found no duplicate of ours. [FalkorDB pull request #4255](https://github.com/FalkorDB/FalkorDB/pull/4255) fixed 29 of the 32 on 2026-12-15 in `05f15548`. We did not find these errors and did not reproduce them, so we do not count them.

That pull request also reran the tests of the audit on the corrected models. It attributes 7,158 differences that remain in `fromJs` to error 0 and 19 that remain in `rt` to error 4, so both Rust errors were still on `main` at `05f15548`. It leaves 680 differences in `glue` for a cast in the Rust code and names no issue for them.

Pull request #4235 was open from 2026-12-12, was approved on 2026-12-13 and then conflicted with `main`: pull request #4255 deleted the `COVERAGE.tsv` file that it changes, and both pull requests change `algo_udf/AlgoUdf/MarshalThm.lean`. On 2026-12-16 it was rebased and updated (`e9a13c5`), and a maintainer merged it on 2026-12-17 as `d5e90b8`, which closed #4161 as completed. The change is not ours. `js_to_value_level` in `graph/src/udf/type_convert.rs` now reads the keys of an object first and treats it as a point only if `__falkor_type` is one of them. It leaves `value_to_js_level` as it is, where our `fix-4161.diff` skips `__proto__`. The pull request adds the test `proto_point_key_does_not_change_map_type`, which sends `{a: 1, __proto__: point(1, 2), b: 2}` to JavaScript and back and expects the map with `a` and `b`, the answer of the model. We have not built `d5e90b8`, have not run our examples on it and have not compared the model with it on the way to JavaScript alone.

## How to fix

| # | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 0 (Rust) | `graph/src/udf/type_convert.rs:301` (`js_to_value_level`) | Convert `i : i64` back into a QuickJS `BigInt` and check `val.strict_eq(&round_trip)`, returning `Err("BigInt out of i64 range")` on mismatch (`fix-4160.diff`). | `rquickjs::BigInt::to_i64` wraps modulo `2^64`; strict equality against the round-tripped `i64` makes the Rust code satisfy the proved Lean theorem `fromJs_big` and match C FalkorDB 4.22.6. | `cargo test --lib -p graph udf` (8/8 pass before and after) from a clean checkout and `repro/02/rust` (`2n**63n`, `2n**64n+3n`, `-(2n**63n)-1n` rejected; `2n**63n-1n` accepted). | Full Redis/Valkey module C-FFI integration tests were not run; maintainer review on [#4160](https://github.com/FalkorDB/FalkorDB/issues/4160). |
| 1 (model) | `proofs/lexer/FalkorLexerExtra.lean` (`floatLoop`) | Read an optional `+`/`-` sign and exponent digits when `floatLoop` meets `'e'` or `'E'` (`fix.diff`; upstream [PR #4158](https://github.com/FalkorDB/FalkorDB/pull/4158) / `9123fe3`). | Rust's `lex_numeric` consumes the exponent tail of a decimal fraction as a single float token (`1.5e10` has length 6). | `proofs/lean_ci.sh` across all 35 proof projects (35/35 pass) and `Findings.lean` on both `fix.diff` and `9123fe3`. | Nothing (merged upstream). |
| 2 (model) | `proofs/algo_udf/AlgoUdf/Marshal.lean:252` (`fromJs`) | Deduplicate unescaped plain-object keys so a repeated key keeps its first position and last value (`fix.diff`; upstream [PR #4158](https://github.com/FalkorDB/FalkorDB/pull/4158) / `9123fe3`). | Rust builds `Value::Map` via `OrderMap::from_iter`, which overwrites duplicate keys in place (`{b: 1, a: null, __falkor_esc_a: 2}` → `{b: 1, a: 2}`). | Same 35/35 `proofs/lean_ci.sh` run and `Findings.lean` on both `fix.diff` and `9123fe3`. | Nothing (merged upstream). |
| 3 (Rust, known) | `graph/src/parser/` (token display) | No patch saved here (already tracked by upstream [#3555](https://github.com/FalkorDB/FalkorDB/issues/3555) and PR #3675): swap the `[`/`]` and `{`/`}` display strings in the Rust parser error formatter. | Matches the Cypher token actually expected and `FalkorLexerExtra.lean:503`. | Reproduced in `repro/02/build.sh` (case A3). | Upstream merge of PR #3675. |
| 4 (Rust) | `graph/src/udf/type_convert.rs:172, 256..395` (`value_to_js_level`, `js_to_value_level`) | Skip `"__proto__"` in `value_to_js_level` (matching the Lean model) and guard `__falkor_type` / `__falkor_temporal_type` reads in `js_to_value_level` with `has_own_property` (`fix-4161.diff`). Upstream fixed it with another change in `d5e90b8`: `js_to_value_level` reads the keys of an object first and reads `__falkor_type` only if that key is one of them. | In QuickJS `obj.set("__proto__", point)` mutates the object's prototype rather than defining a data property, causing `obj.get("__falkor_type")` to inherit `"point"`; skipping `"__proto__"` and checking own properties matches the Lean model and C FalkorDB 4.22.6. | `cargo test --lib -p graph udf` (8/8 pass before and after) from a clean checkout and `repro/02/rust` (`{a: 1, __proto__: point(1, 2), b: 2}` round-trips as `Map({a: 1, b: 2})`). The upstream test `proto_point_key_does_not_change_map_type` checks the same round trip. | Full module C-FFI integration tests not run. We have not built `d5e90b8`. It keeps `"__proto__"` on the way to JavaScript, where the model drops the key. If maintainers want `"__proto__"` preserved as a map key across JS rather than dropped, `Object.defineProperty` would be needed on both sides. |

## What we do not count as an error

- Two cases where one side refuses, and the model is wrong. For the smallest 64-bit integer divided by -1, Rust reports an overflow and one of the model's four copies of division wraps around. For `'ab' + 100.0`, Rust joins the texts and one model reports a type error. The project calls that one a "scalar subset".
- Rounding in `vecf32`. Rust rounds large integers twice. The model leaves the operation open and only its comment describes another one. 787 of 100,037 inputs differ if one follows the comment.
- Which id an error message names (13,718 of 100,001 inputs). The model documents that it leaves this out.

## What was tested

The proofs have 35 areas. We connected 27 of them, many only in part: 5,366 of the 7,591 definitions in the connected modules were not run. Most tests call one function. Others run a list of operations on one structure, such as id lists, matrices or changes to a graph, and compare the state after each step. Three tests run whole queries for paths. Graphs have mostly fewer than 20 nodes. Two of the C libraries, LAGraph and RediSearch, were replaced by stubs that stop the program, so nothing that needs them was tested. The shared settings apply.

The final runs used the seeds 31 to 36, 38 to 40, 42, 43, 48 and 55 to 59. Together they have 26,737,909 inputs in about 33,300 process-seconds, on up to 12 processes. 255 tests agree on every input.

| Test | Inputs | Different | First | Why |
|---|---:|---:|---:|---|
| `udf:fromJs` | 100,077 | 2,661 | 51st for 0, 340th for 2 | 2,492 times number 0, 169 times number 2 |
| `number` | 100,049 | 5,110 | 34th | 1 |
| `lexAll` | 100,064 | 2,004 | 158th | 1 |
| `setPos` | 100,064 | 1,122 | 77th | 1 |
| `display` | 100,033 | 11,963 | 1st | 3 |
| `udf:roundTrip` | 100,150 | 48 | 638th | 4 |

With the definitions changed in a copy of the model, these tests had no difference left on new inputs. We suspected none of the five before the first run.

One test of matrices, `vm:tensor`, first showed 920 differences. They came from our driver, which does part of the bookkeeping there. We repaired it and ran new seeds. Its agreement says less than that of the other tests. For 35 inputs of `tr:varLen` there was no comparison, because an answer was too large or too slow.

## What the driver looks like

```rust
// p/02/rust/src/udf.rs
"fromJs" => show(from(&source(&j[0]))),
```

```lean
-- p/02/Driver/Udf.lean
def from' (v : JS) : Answer := out ((fromJs H0 v.v).mapError kind)
```

On the Rust side, `source` writes the value as JavaScript code, which the real engine evaluates. This is the shortest exchange for number 0. The model's answer is an error with a text, which both drivers send as a value so that the texts are compared.

```text
request:  {"op":"run","theorem":"udf:fromJs","value":{"record":{"a0":{"tuple":[{"str":"big"},{"int":"9223372036854775808"}]}}}}
Rust:     {"ok":{"int":"-9223372036854775808"}}
Lean:     {"ok":{"tuple":[{"str":"E"},{"str":"BigInt out of i64 range"}]}}
```

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 02 && sh build.sh 02        # also builds GraphBLAS
sh repro/02/build.sh                    # without Diffo; writes rust-output.txt and lean-output.txt
bash repro/02/images.sh                 # 0 and 4 with the official images; saved as repro/02/images.txt
python3 kit/run.py p/02 2000 1 1 udf:fromJs
```

In the two output files, A4 is number 0, A1 is 1, A8 is 2, A3 is 3 and A5 is 4. A2, A6 and A7 are the other cases that we do not count.
