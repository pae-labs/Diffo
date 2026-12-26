# What Diffo found in lzstring-lean

**Date:** 2026-12-03

## TL;DR

[abreheret/lzstring-lean](https://github.com/abreheret/lzstring-lean) rewrites the JavaScript compression library lz-string in Lean. Diffo ran its 8 functions and lz-string 1.5.0 on the same inputs and found one error, in the model. `decompressFromEncodedURIComponent` does not accept a space in place of a plus sign, so data that went through a URL can come back damaged. We reproduced it with both sides unmodified, without using Diffo. We reported it on 2026-12-03 in [lzstring-lean #1](https://github.com/abreheret/lzstring-lean/issues/1).

| Function | Wrong inputs | Example | JavaScript | Model |
|---|---|---|---|---|
| `decompressFromEncodedURIComponent` | Compressed texts with a space | The compressed form of `{"user":"u1","page":7,"q":"lean 1"}`, with its `+` turned into a space | the text | `{"user":"u1","page":7,"q":"lean 1"` and the character U+0001 |

The model is at commit `3448b8468b437e7774783ca6fc2bb8baf790287b` and lz-string at `4a94308c1e684fb98866f7ba1288f3db6d9f8801`.

## Why a space matters

The function is meant for texts that travel in a URL. Its alphabet contains `+`, and decoding a URL turns `+` into a space. JavaScript turns the spaces back before it decompresses:

```js
// libs/lz-string.js:102
input = input.replace(/ /g, "+");
```

The model has no such step (`LZString/Encoders.lean:69`). It treats the space as an unknown character and goes on, so the result is a wrong text and no failure. Of 1,000 short JSON texts that we compressed, 131 had a plus sign in the compressed form.

The README lists the places where the model differs from JavaScript on purpose, and this is not one of them. The model has no theorems. We predicted the error from reading the code before the run.

## What was tested

Each test calls one function once. Texts are lists of 16-bit units, because JavaScript strings may hold units that are not valid text. The inputs for the decompressing functions are random lists over the right alphabet, and in 60% of the cases a compressed text with small changes. They leave out streams that start with the invalid code 3, which the project documents as different. `05-common.py` has the details, and the shared settings apply.

The recorded run used seed 29: 800,355 inputs in 777 process-seconds. The other 7 functions agree on every input. `decompressFromEncodedURIComponent` had 100,072 inputs in 77 seconds, and 297 answers were wrong. All 297 contain a space. The first was the 305th input.

A second Lean model of the same library, [boisgera/lz-string](https://github.com/boisgera/lz-string), agrees with JavaScript on all 1,000,498 inputs within its documented limits.

## What the driver looks like

```js
// p/05-original.js
decompressFromEncodedURIComponent: [i, opt(o)],
```

```lean
-- p/05b/Driver.lean
fn "decompressFromEncodedURIComponent" decompressFromEncodedURIComponent,
```

The shortest wrong input of the run has the units 0, 1 and 32, where 32 is the space. JavaScript answers `null` and the model the empty text.

```text
request:     {"op":"run","theorem":"decompressFromEncodedURIComponent","value":{"record":{"a0":{"list":[{"int":"0"},{"int":"1"},{"int":"32"}]}}}}
JavaScript:  {"ok":{"none":null}}
Lean:        {"ok":{"tuple":[{"list":[]}]}}
```

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 | `decompressFromEncodedURIComponent` | [lzstring-lean #1](https://github.com/abreheret/lzstring-lean/issues/1) | 2026-12-03 | Awaiting maintainer feedback; fix offered in [lzstring-lean pull request #2](https://github.com/abreheret/lzstring-lean/pull/2) on 2026-12-25 |

## How to fix

| Error | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 (`decompressFromEncodedURIComponent`) | `LZString/Encoders.lean:70` | Map UTF-16 code unit `32` (`' '`) to `43` (`'+'`) before calling `decompressCore` (`fix.diff`). | `libs/lz-string.js:102` runs `input = input.replace(/ /g, "+")` before decoding so `+` characters turned into spaces by URL query decoding are restored. | `lake build` and `lake exe lzstring_test` (176/176 checks pass before and after) from a clean checkout, plus `repro/05b/run.sh` against JavaScript `lz-string` 1.5.0. | Maintainer review (regression check for `Main.lean` verified locally). |

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 05b && sh build.sh 05b
sh repro/05b/run.sh                      # without Diffo; saved as repro/05b/output.txt
python3 kit/run.py p/05b 100000 29 8     # the recorded run
```
