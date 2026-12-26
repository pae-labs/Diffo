# Trophies

Errors that Diffo found in other projects. Each project has its own document with the errors, the causes and how to reproduce them. This page counts the errors, and shows what we have reported and how each report stands.

## How many errors we found

On 2026-12-08 we count 148 errors in 19 projects: 94 in 11 projects from [`julia-in-lean`](julia-in-lean.md) and the hand-picked batch of 13 models, and 54 in 8 projects from the sample of 20 models. 138 of the 148 are in a Lean model and 10 in the original program. Three of the 148 were known before we found them, so 145 are new. We reported 144 of the 145 in the 36 issues [below](#reported), and cannot open an issue for the remaining 1 on `verified-fips-in-rust` because its repository is archived ([below](#not-reported)).

| Project | Errors | In the model | In the original | Known before | Reported | Not reported |
|---|---:|---:|---:|---:|---:|---:|
| [elk-lean](elk-lean.md) | 31 | 29 | 2 | 0 | 31 | 0 |
| [leanpi](leanpi.md) | 30 | 29 | 1 | 0 | 30 | 0 |
| [lean-jinja2](lean-jinja2.md) | 23 | 22 | 1 | 1 | 22 | 0 |
| [time](time.md) | 11 | 11 | 0 | 0 | 11 | 0 |
| [lean4-partax](lean4-partax.md) | 9 | 9 | 0 | 0 | 9 | 0 |
| [python-formalization](python-formalization.md) | 7 | 7 | 0 | 0 | 7 | 0 |
| [deepseek-harness-proof](deepseek-harness-proof.md) | 5 | 5 | 0 | 0 | 5 | 0 |
| [falkordb](falkordb.md) | 5 | 2 | 3 | 1 | 4 | 0 |
| [raft-lean-squad](raft-lean-squad.md) | 5 | 5 | 0 | 1 | 4 | 0 |
| [cborg](cborg.md) | 4 | 2 | 2 | 0 | 4 | 0 |
| [fn](fn.md) | 4 | 4 | 0 | 0 | 4 | 0 |
| [julia-in-lean](julia-in-lean.md) | 3 | 3 | 0 | 0 | 3 | 0 |
| [tensor-sieve](tensor-sieve.md) | 3 | 3 | 0 | 0 | 3 | 0 |
| [term-rewriting-lean](term-rewriting-lean.md) | 3 | 3 | 0 | 0 | 3 | 0 |
| [go-mcts](go-mcts.md) | 1 | 1 | 0 | 0 | 1 | 0 |
| [lean-multipart](lean-multipart.md) | 1 | 1 | 0 | 0 | 1 | 0 |
| [leanin](leanin.md) | 1 | 1 | 0 | 0 | 1 | 0 |
| [lzstring-lean](lzstring-lean.md) | 1 | 1 | 0 | 0 | 1 | 0 |
| [verified-fips-in-rust](verified-fips-in-rust.md) | 1 | 0 | 1 | 0 | 0 | 1 |
| All | 148 | 138 | 10 | 3 | 144 | 1 |

The 10 errors in an original are in Eclipse ELK (2), Jinja2 (1), the Rust code of FalkorDB (3), Haskell `cborg` (2), the Rust SHA-1 of `verified-fips-in-rust` (1) and `getAccountId` in `@earendil-works/pi-coding-agent` 1.5.2 paired with `LeanPi` (1).

This is how the 144 reported errors stand:

| Wrong side | Reported | Fixed | Confirmed, not fixed | Awaiting maintainer feedback |
|---|---:|---:|---:|---:|
| Model | 137 | 47 | 6 | 84 |
| Original | 7 | 5 | 1 | 1 |
| All | 144 | 52 | 7 | 85 |

The 52 fixed errors are the seven of python-formalization, the two in FalkorDB's Lean models, the map with a point under `__proto__` in FalkorDB's Rust code, 28 of the 29 that we reported to elk-lean, the three of tensor-sieve, the six in time, the two in Haskell `cborg`, the two in Eclipse ELK and `Multi.park` in leanin. The seven confirmed ones are the integer beyond 64 bits in FalkorDB's Rust code, which a maintainer reproduced on the current Rust `main`, the label without a text in elk-lean, which its author keeps for now, and five errors in `parse` of time, which its author fixed only in part or keeps without a reason.

The count grew in three steps. The first pass on `julia-in-lean` and the hand-picked batch of 13 models found 87 errors, and we reported them on 2026-12-03. On 2026-12-05 a second pass tested the pairs of functions that the first one had missed in time and raft-lean-squad; it found seven more errors, all in `parse` of time, and none in raft-lean-squad. On 2026-12-06 the sample of 20 models connected 16 repositories and found 54 errors across 8 projects (71 of 655 tested function pairs): 52 in the model across 7 projects and 2 in an original (`verified-fips-in-rust` and `@earendil-works/pi-coding-agent` 1.5.2).

## How we count

These rules decide what the numbers above contain. When a status in the table [below](#reported) changes, update the numbers above in the same change.

- **One error is one cause.** Each project's document numbers its errors by cause. One issue can report several of them: LeanPi #33 reports 29 and lean-jinja2 #2 reports 21. Give the number of errors and the number of issues together, for example 144 errors in 36 issues.
- **Errors of a model are the main result.** Diffo checks whether a Lean model gives the answers of the program it describes, so every error of a model is an error of the formalization. Errors of the original are counted apart. They show that the original can be the wrong side too, which is why a person decides the wrong side of each difference.
- **Known errors are not new.** They are listed under [Known before we found them](#known-before-we-found-them) and left out of the 145.
- **An error counts when its pass found it.** That is a difference in a run, or a mistake that we found by reading the code while we wrote the tests of that pass. Numbers 3 and 4 in [python-formalization](python-formalization.md) count for the second reason. Errors that a later step found while writing or testing a fix are reported with the others but not counted. P8 to P12 in [time](time.md) are of this kind, and the run hid two of them behind P1.
- **A report can hold something we do not count.** cborg #392 and ELK #1249 report problems that the project's documents leave out of the count, and those documents say why.
- **Give three numbers for the reports:** how many errors we reported, how many a maintainer confirmed and how many are fixed. Readers give the most weight to confirmed and fixed errors. An issue without an answer is not a rejection. It stays awaiting feedback.
- **Say what an error of a model breaks.** The theorem audit asks the theorems of each audited model about each difference: is any written theorem about the tested definition, does one cover the input, and is it false of the original? The audit counts differences, and one theorem can account for many of them. 22 of the 23 differences with a covering theorem that is false of the original come from one theorem, `applyFilter_builtin` of lean-jinja2. So when we say how many theorems are false about an original, we count distinct theorems. The audit ran before the second pass, so the seven `parse` errors of time are not in it.

## Reported

Last checked on 2026-12-25: of the 36 issues, sixteen are fixed: the five in elk-lean, python-formalization #16, FalkorDB #4161 and #4162, cborg #391 and #392, whose fixes a maintainer merged and released in `cborg` 0.3.0.0 on 2026-12-11, leanin #66, whose fix reached `main` on 2026-12-10, tensor-sieve #1, fixed on 2026-12-13, time #2, fixed on 2026-12-14, and the three in ELK (#1249 reached `master` on 2026-12-15, and #1250 and #1251 on 2026-12-16). FalkorDB #4161 was closed as completed on 2026-12-17, when [FalkorDB pull request #4235](https://github.com/FalkorDB/FalkorDB/pull/4235) was merged as `d5e90b8`. Two are confirmed, not fixed: FalkorDB #4160, which a maintainer reproduced on Rust `main` and typed as a bug (we opened [FalkorDB pull request #4509](https://github.com/FalkorDB/FalkorDB/pull/4509) on 2026-12-25), and time #3, which its author closed on 2026-12-14 after fixing P1 and P4 in `9b34456`: P3 and P6 still differ from Haskell, and P2, P5 and P7 stay, with a test for P2 and notes for P5 and P7. The other 18 await maintainer feedback (including five of the seven filed on 2026-12-07 for the sample of 20 models, plus pi #12912 filed on 2026-12-08; `earendil-works/pi` auto-closes new-contributor issues with label `untriaged` until daily maintainer review, and #12912 has not been reopened). On 2026-12-25 we also opened fix pull requests for raft-lean-squad #262 ([#265](https://github.com/dsyme/raft-lean-squad/pull/265)), raft-lean-squad #263 ([#266](https://github.com/dsyme/raft-lean-squad/pull/266)), lean-multipart #1 ([#2](https://github.com/NitheeshWorks/lean-multipart/pull/2)) and lzstring-lean #1 ([#2](https://github.com/abreheret/lzstring-lean/pull/2)).

These counts leave out 32 more errors in the Lean models of FalkorDB. A contributor of FalkorDB found them with differential auditing as the Diffo paper describes it and reported them on 2026-12-14 as [FalkorDB #4253](https://github.com/FalkorDB/FalkorDB/issues/4253). A maintainer confirmed them, and [FalkorDB pull request #4255](https://github.com/FalkorDB/FalkorDB/pull/4255) fixed 29 on 2026-12-15. We did not find these errors and have not reproduced them, so they are not among the 148. [falkordb](falkordb.md#where-the-reports-stand) says more.

| Project | Wrong side | Error | Issue | Reported | Status |
|---|---|---|---|---|---|
| [julia-in-lean](julia-in-lean.md) | model | `log`, `log2` and `log10` of very small numbers | [julia-in-lean #3](https://github.com/MilesCranmer/julia-in-lean/issues/3) | 2026-12-03 | Awaiting maintainer feedback |
| [julia-in-lean](julia-in-lean.md) | model | `sincosd` for `Float16` | [julia-in-lean #4](https://github.com/MilesCranmer/julia-in-lean/issues/4) | 2026-12-03 | Awaiting maintainer feedback |
| [julia-in-lean](julia-in-lean.md) | model | `pack8bools` | [julia-in-lean #5](https://github.com/MilesCranmer/julia-in-lean/issues/5) | 2026-12-03 | Awaiting maintainer feedback |
| [cborg](cborg.md) | original | Wrong bytes from `decodeWithByteSpan`, two causes | [cborg #391](https://github.com/well-typed/cborg/issues/391) | 2026-12-03 | Fixed in [`dad9955`](https://github.com/well-typed/cborg/commit/dad9955213d34eed07097402b4b9793c0f481f2c), merged in [cborg pull request #393](https://github.com/well-typed/cborg/pull/393) and released in 0.3.0.0 |
| [cborg](cborg.md) | original | Range checks in `fromFlatTerm` | [cborg #392](https://github.com/well-typed/cborg/issues/392) | 2026-12-03 | Fixed in [`0b495b6`](https://github.com/well-typed/cborg/commit/0b495b68d9a47b270c6b0d7606ec767aac1ea0fd), merged in [cborg pull request #393](https://github.com/well-typed/cborg/pull/393) and released in 0.3.0.0 |
| [cborg](cborg.md) | model | Encoding of lists and output of `prettyHexEnc`, two errors | [katzenpost/cborg #3](https://github.com/katzenpost/cborg/issues/3) | 2026-12-03 | Awaiting maintainer feedback |
| [falkordb](falkordb.md) | original | Integer beyond 64 bits from JavaScript | [FalkorDB #4160](https://github.com/FalkorDB/FalkorDB/issues/4160) | 2026-12-03 | Confirmed. Reproduced by a maintainer on Rust `main` (`2ad2e04750`); fix offered in [FalkorDB pull request #4509](https://github.com/FalkorDB/FalkorDB/pull/4509) on 2026-12-25 |
| [falkordb](falkordb.md) | original | Map with a point under `__proto__` | [FalkorDB #4161](https://github.com/FalkorDB/FalkorDB/issues/4161) | 2026-12-03 | Fixed in [`d5e90b8`](https://github.com/FalkorDB/FalkorDB/commit/d5e90b814846edd72a3d49c6d0dfd20841ecd4b6), merged in [FalkorDB pull request #4235](https://github.com/FalkorDB/FalkorDB/pull/4235) on 2026-12-17 |
| [falkordb](falkordb.md) | model | Exponent after a fraction, and repeated keys of an object, two errors | [FalkorDB #4162](https://github.com/FalkorDB/FalkorDB/issues/4162) | 2026-12-03 | Fixed in [FalkorDB pull request #4158](https://github.com/FalkorDB/FalkorDB/pull/4158) |
| [elk-lean](elk-lean.md) | original | `NaN` coordinates after component compaction | [ELK #1249](https://github.com/eclipse-elk/elk/issues/1249) | 2026-12-03 | Fixed in [`01bff50`](https://github.com/eclipse-elk/elk/commit/01bff501159b00654df47b39825f19464d29f515), merged in [ELK pull request #1253](https://github.com/eclipse-elk/elk/pull/1253) on 2026-12-15 and planned for release 0.12.3 |
| [elk-lean](elk-lean.md) | original | Overlapping port labels | [ELK #1250](https://github.com/eclipse-elk/elk/issues/1250) | 2026-12-03 | Fixed in [`6949e70`](https://github.com/eclipse-elk/elk/commit/6949e704e37c770ea3c08a9769451562286bf88b), merged in [ELK pull request #1254](https://github.com/eclipse-elk/elk/pull/1254) on 2026-12-16 and planned for release 0.12.3 |
| [elk-lean](elk-lean.md) | original | Spacing lost by component compaction | [ELK #1251](https://github.com/eclipse-elk/elk/issues/1251) | 2026-12-03 | Fixed in [`936b18b`](https://github.com/eclipse-elk/elk/commit/936b18b30c7d2aefc94a44d4ded35f485bdb222f), merged in [ELK pull request #1255](https://github.com/eclipse-elk/elk/pull/1255) on 2026-12-16 and planned for release 0.12.3 |
| [elk-lean](elk-lean.md) | model | Self loops lose their bends | [elk-lean #1](https://github.com/openedges/elk-lean/issues/1) | 2026-12-03 | Fixed in [`a96fd19`](https://github.com/openedges/elk-lean/commit/a96fd199be09b28243dba853dd97b82694039d84) |
| [elk-lean](elk-lean.md) | model | Joining of long edges, port spacing and cached port sides, three errors | [elk-lean #2](https://github.com/openedges/elk-lean/issues/2) | 2026-12-03 | Fixed in [`72d8684`](https://github.com/openedges/elk-lean/commit/72d8684099d9060e154f1f986b0b39ad2fe92073) |
| [python-formalization](python-formalization.md) | model | Seven errors, and theorems that are false for extreme inputs | [python-formalization #16](https://github.com/Broyojo/python-formalization/issues/16) | 2026-12-03 | Fixed in [`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887) |
| [time](time.md) | model | Weekdays and weeks of early dates and invalid days, four errors | [time #2](https://github.com/bergmannjg/time/issues/2) | 2026-12-03 | Fixed in [`6fe017e`](https://github.com/bergmannjg/time/commit/6fe017e81f87cf25a97fa92dccd8dc00bedbb895). Closed as completed on 2026-12-14 |
| [time](time.md) | model | `parse`: twelve errors, P1 to P7 found by Diffo, P8 to P12 by reading the code | [time #3](https://github.com/bergmannjg/time/issues/3) | 2026-12-06 | Confirmed, not fixed. Closed as completed on 2026-12-14: P1 and P4 are fixed in [`9b34456`](https://github.com/bergmannjg/time/commit/9b34456e58adda048a72aaaae9f521fb8b5e2b74), P3 and P6 still differ from Haskell, and P2, P5 and P7 stay, with a test for P2 and notes for P5 and P7 |
| [raft-lean-squad](raft-lean-squad.md) | model | `applyAppendEntries` keeps old entries behind a conflict | [raft-lean-squad #262](https://github.com/dsyme/raft-lean-squad/issues/262) | 2026-12-03 | Awaiting maintainer feedback; fix offered in [raft-lean-squad pull request #265](https://github.com/dsyme/raft-lean-squad/pull/265) on 2026-12-25 |
| [raft-lean-squad](raft-lean-squad.md) | model | `Progress.resetState` leaves the window full | [raft-lean-squad #263](https://github.com/dsyme/raft-lean-squad/issues/263) | 2026-12-03 | Awaiting maintainer feedback; fix offered in [raft-lean-squad pull request #266](https://github.com/dsyme/raft-lean-squad/pull/266) on 2026-12-25 |
| [raft-lean-squad](raft-lean-squad.md) | model | `matchTerm` and `limitSize` at the edge of their inputs, two errors | [raft-lean-squad #264](https://github.com/dsyme/raft-lean-squad/issues/264) | 2026-12-03 | Awaiting maintainer feedback |
| [elk-lean](elk-lean.md) | model | Other layouts than ELK, seven errors | [elk-lean #3](https://github.com/openedges/elk-lean/issues/3) | 2026-12-03 | Fixed in [`809c71b`](https://github.com/openedges/elk-lean/commit/809c71ba18d9ba758654fd091da71a1db505f17d) |
| [elk-lean](elk-lean.md) | model | JSON export, section links and repeated options, six errors | [elk-lean #4](https://github.com/openedges/elk-lean/issues/4) | 2026-12-03 | Fixed in [`b993858`](https://github.com/openedges/elk-lean/commit/b99385865a0ca34bf84ad95176d437f6a2113cb5), except labels without a text |
| [lean-jinja2](lean-jinja2.md) | model | `include` and `call` after `extends` | [lean-jinja2 #1](https://github.com/NitheeshWorks/lean-jinja2/issues/1) | 2026-12-03 | Awaiting maintainer feedback |
| [lean-jinja2](lean-jinja2.md) | model | Filters, methods and operators, 21 errors | [lean-jinja2 #2](https://github.com/NitheeshWorks/lean-jinja2/issues/2) | 2026-12-03 | Awaiting maintainer feedback |
| [lean-multipart](lean-multipart.md) | model | Empty pieces of data | [lean-multipart #1](https://github.com/NitheeshWorks/lean-multipart/issues/1) | 2026-12-03 | Awaiting maintainer feedback; fix offered in [lean-multipart pull request #2](https://github.com/NitheeshWorks/lean-multipart/pull/2) on 2026-12-25 |
| [lzstring-lean](lzstring-lean.md) | model | A space in place of `+` | [lzstring-lean #1](https://github.com/abreheret/lzstring-lean/issues/1) | 2026-12-03 | Awaiting maintainer feedback; fix offered in [lzstring-lean pull request #2](https://github.com/abreheret/lzstring-lean/pull/2) on 2026-12-25 |
| [term-rewriting-lean](term-rewriting-lean.md) | model | White space in names, and output of problems, three errors | [term-rewriting-lean #2](https://github.com/NotBad4U/term-rewriting-lean/issues/2) | 2026-12-03 | Awaiting maintainer feedback |
| [leanin](leanin.md) | model | `Multi.park` parks a worker after a stop | [leanin #66](https://github.com/scidonia/leanin/issues/66) | 2026-12-07 | Fixed in [`52c1521`](https://github.com/scidonia/leanin/commit/52c152117edda049ceec54807093834011212e69), merged into `main` in [leanin pull request #97](https://github.com/scidonia/leanin/pull/97) and released in v0.10.0 on 2026-12-10 |
| [leanpi](leanpi.md) | model | Session state, guards, prompt/CLI tools, TUI rendering and rounding, 29 errors | [LeanPi #33](https://github.com/Beneficial-AI-Foundation/LeanPi/issues/33) | 2026-12-07 | Awaiting maintainer feedback |
| [deepseek-harness-proof](deepseek-harness-proof.md) | model | `childNotice`, `AwaitWindow.submitLive`, `streamBuffer`/`committedCalls`, `byteWindow` and `cards`, five errors | [deepseek-harness-proof #3](https://github.com/Catenaris-Labs/deepseek-harness-proof/issues/3) | 2026-12-07 | Awaiting maintainer feedback |
| [fn](fn.md) | model | Loop ticks, zero-trip `while` variant, fuel vs. bounds order and `Tuple`/`Proj` traps, four errors | [FN #1](https://github.com/yaojunhe123/FN/issues/1) | 2026-12-07 | Awaiting maintainer feedback |
| [go-mcts](go-mcts.md) | model | `Go.allPoints` enumerates columns before rows, transposing `Go.key` | [go-mcts #2](https://github.com/amanmprojects/go-mcts/issues/2) | 2026-12-07 | Awaiting maintainer feedback |
| [tensor-sieve](tensor-sieve.md) | model | Factor order, composite moduli in `isEllipticNonsingular` and extra checks in `MultiplicityWitness.isValid`, three errors | [tensor-sieve #1](https://github.com/ryanncode/tensor-sieve/issues/1) | 2026-12-07 | Fixed in [`5c0df2b`](https://github.com/ryanncode/tensor-sieve/commit/5c0df2b6c6693c661f36b9f0c25a5b904f16e04e) (errors 1 and 2) and in krein [`89640b2`](https://github.com/ryanncode/krein/commit/89640b2b2ae219b3987c9285f40c4cb82d306bde) (error 3) |
| [lean4-partax](lean4-partax.md) | model | Combinator state, lookahead restore, backtracking, escapes and comments against Lean 4.3.0, nine errors | [lean4-partax #2](https://github.com/tydeu/lean4-partax/issues/2) | 2026-12-07 | Awaiting maintainer feedback |
| [elk-lean](elk-lean.md) | model | Helper functions, 12 errors | [elk-lean #5](https://github.com/openedges/elk-lean/issues/5) | 2026-12-08 | Fixed in [`36744e6`](https://github.com/openedges/elk-lean/commit/36744e67aea6330845a652ebccd4863f20119c79) |
| [leanpi](leanpi.md) | original | Base64URL UTF-8 JWT decoding in `decodeJwt` (`getAccountId`) and `extractAccountId` | [pi #12912](https://github.com/earendil-works/pi/issues/12912) | 2026-12-08 | Awaiting maintainer feedback |

The status is one of these:

- Awaiting maintainer feedback: the issue is open and no maintainer has answered.
- Confirmed: a maintainer agrees that it is an error, for example with a comment, the label `bug` or a pull request that fixes it.
- Fixed: the fix is on the default branch. Add the link to it.
- Rejected: a maintainer says that it is not an error. Add the reason to the project's document.

This command prints the state, the number of comments, the labels and the milestone of every issue on this page. The comments alone are not enough: ELK's maintainer confirmed our issues without writing one.

```bash
grep -o '^| \[.*' docs/trophies/README.md | grep -oE 'https://github.com/[^)]+/issues/[0-9]+' | sort -u |
  while read -r u; do gh issue view "$u" --json url,state,comments,labels,milestone \
    --jq '[.url, .state, (.comments | length), ([.labels[].name] | join(",")), .milestone.title] | @tsv' < /dev/null; done
```

## Not reported

| Project | What is left | Why |
|---|---|---|
| [verified-fips-in-rust](verified-fips-in-rust.md) | 1 error in the original (SHA-1 digest of every message with a block, wrong in the Rust code across 4 units) | Found on 2026-12-06 and reproduced without Diffo; `atlas-ignota/verified-fips-in-rust` is archived and read-only on GitHub, so no issue can be opened there |

## Known before we found them

These need no report from us.

| Project | Error | Where it is known |
|---|---|---|
| [falkordb](falkordb.md) | Error messages name the wrong bracket | [FalkorDB #3555](https://github.com/FalkorDB/FalkorDB/issues/3555) |
| [lean-jinja2](lean-jinja2.md) | `include ... without context` in Jinja2 itself | [Jinja #2108](https://github.com/pallets/jinja/issues/2108) |
| [raft-lean-squad](raft-lean-squad.md) | Compaction of a whole log | [raft-lean-squad pull request #257](https://github.com/dsyme/raft-lean-squad/pull/257) |
