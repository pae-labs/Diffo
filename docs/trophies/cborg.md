# What Diffo found in katzenpost/cborg and in Haskell cborg

**Date:** 2026-12-03

## TL;DR

[katzenpost/cborg](https://github.com/katzenpost/cborg) rewrites the Haskell libraries `cborg` and `serialise` in Lean. They turn values into CBOR, a compact binary format, and back. Diffo ran 164 functions and call sequences on both sides. It found two errors in the model and two in the Haskell library itself. The two in Haskell are the more serious ones: for input that arrives in several pieces, `decodeWithByteSpan` can return wrong bytes without reporting a failure. They were only in code that had not been released yet. We reproduced all four with both sides unmodified, without using Diffo. Errors 1 and 2 were reported on 2026-12-03 as [well-typed/cborg #391](https://github.com/well-typed/cborg/issues/391). The wrong range checks in `fromFlatTerm`, which we do not count, were reported the same day as [cborg #392](https://github.com/well-typed/cborg/issues/392). Errors 3 and 4, in the model, were reported the same day as [katzenpost/cborg #3](https://github.com/katzenpost/cborg/issues/3). On 2026-12-11 a maintainer of `cborg` applied the fixes that #391 and #392 suggest, merged them in [cborg pull request #393](https://github.com/well-typed/cborg/pull/393) and released them in version 0.3.0.0.

| # | Where | Function | Wrong inputs | Example | Haskell | Model |
|---|---|---|---|---|---|---|
| 1 | **Haskell** | `peekByteSpan`, `decodeWithByteSpan` | A string whose content needs at least two more pieces | `45 01 02 03 04 05` in the pieces `45 01`, `02`, `03`, `04 05` | `45 01 02 04 05` | `45 01 02 03 04 05` |
| 2 | **Haskell** | the same | The header and the content of a string are both cut | `58 03 01 02 03`, followed by `00`, in the pieces `58`, `03 01`, `02 03 00` | `58 03 01 02 03 00` | `58 03 01 02 03` |
| 3 | Model | `encode` and `serialise` of a `List` | Every list that is not empty | `serialise [1,2,3]` | `9f 01 02 03 ff` | `83 01 02 03` |
| 4 | Model | `prettyHexEnc` | Many floats, and strings with control characters or characters outside ASCII | 32-bit float 0.2 | `float32(0.2)` | `float32(0.20000000298023224)` |

The model is at commit `93021db64d6f6d931b75a2d00bbbc59aca7c88c7`, and the Haskell library at `60b6b2fe5a0277d03cf48c0d18fc8dcc09c3fb72`.

## Why Haskell returns the wrong bytes

`decodeWithByteSpan` returns a value together with the bytes that it was read from. Input may arrive in pieces, so the decoder remembers each piece that belongs to the value. Two places in `cborg/src/Codec/CBOR/Read.hs` get this wrong.

Error 1 is at line 1535. When a long string needs several more pieces, `getTokenVarLenSlow` calls itself for each of them. It adds the new piece to the string but passes on `marks`, the list of remembered pieces, without it. The value is right, and its bytes lack the middle pieces.

```haskell
| BS.length bs >= n -> ... return (tok, BS.drop n bs, markChunk bs offset marks)
| otherwise -> getTokenVarLenSlow (bs:bss) (n - BS.length bs) (offset + intToInt64 (BS.length bs)) marks
```

Error 2 is at line 1544. `getTokenVarLen` expects the position after the current piece. `getTokenShortOrVarLen` passes the position before it. Its other callers (lines 1290 to 1312) add the length first.

The two errors are separate. The two runs with 100,000 inputs for each test contain 133 inputs with wrong bytes. With only error 1 fixed in a copy of the library, 20 remain. With only error 2 fixed, 121 remain. With both fixed, none remains. On all 133 inputs the unmodified library gives the right bytes when the input arrives in one piece.

The change log lists these functions under the coming version 0.3.0.0. The released version 0.2.10.0 has a `decodeWithByteSpan` too, but it returns two positions and no bytes, so it is not affected. On 2026-12-03 the file was unchanged on the main branch. We searched the project's 389 issues and pull requests and all their comments and found no report of the errors.

The library has tests that cut values into two and three pieces. Error 1 needs four. Error 2 can appear with three, and we did not find out why the tests miss it.

## Why the model is wrong

Error 3 concerns lists. CBOR can write a list with its length first or with an end mark. Haskell uses the end mark for lists that are not empty (`serialise/src/Codec/Serialise/Class.hs:169-171`). The model encodes a list like an array, with the length first (`Cborg/Serialise.lean:87-88`). Both sides can read both forms, but a hash or a signature over the bytes differs. The authors may have chosen this on purpose. We count it because the module says "as in Haskell's `serialise` package" and names only `Option` as different.

Error 4 is in `prettyHexEnc`, which prints values for people to read. The model prints 32-bit and 16-bit floats with the digits of a 64-bit float, and writes exponents and special characters in another way than Haskell (`Cborg/Pretty.lean:103`, `:121-123`).

The model has no theorems. We expected errors 3 and 4 from reading the code. Only running found errors 1 and 2.

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1, 2 | Wrong bytes from `decodeWithByteSpan` | [cborg #391](https://github.com/well-typed/cborg/issues/391) | 2026-12-03 | Fixed in [`dad9955`](https://github.com/well-typed/cborg/commit/dad9955213d34eed07097402b4b9793c0f481f2c), merged in [cborg pull request #393](https://github.com/well-typed/cborg/pull/393) on 2026-12-11 and released in 0.3.0.0 |
| not counted | Range checks in `fromFlatTerm` | [cborg #392](https://github.com/well-typed/cborg/issues/392) | 2026-12-03 | Fixed in [`0b495b6`](https://github.com/well-typed/cborg/commit/0b495b68d9a47b270c6b0d7606ec767aac1ea0fd), which also applies the checks to 32-bit platforms, merged in [cborg pull request #393](https://github.com/well-typed/cborg/pull/393) on 2026-12-11 and released in 0.3.0.0 |
| 3, 4 | The two errors in the model | [katzenpost/cborg #3](https://github.com/katzenpost/cborg/issues/3) | 2026-12-03 | Awaiting maintainer feedback |

The issue about the model asks whether the encoding of lists is intended. It suggests an instance that writes the same bytes as Haskell for the lists `[1,2,3]` and `[]`, and the four test suites of the model pass with it. It suggests no change for `prettyHexEnc`. We later wrote and tested the `prettyHexEnc` fix as well in `fix-3.diff`.

## How to fix

| Error | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 (`getTokenVarLenSlow`) | `cborg/src/Codec/CBOR/Read.hs:1535` (Haskell) | Pass `markChunk bs offset marks` instead of `marks` when recurring on an intermediate chunk (`fix-391.diff`). | Each chunk belonging to a multi-chunk string must be recorded in `Marks` so `peekByteSpan` reconstructs all middle chunks. | `cabal test cborg-tests` (290/290 pass before and after) from a clean checkout, `repro/09/run.sh`, and all 133 multi-chunk inputs that differed in the runs (0 differences when combined with row 2). | Sibling package suites (`serialise`, `cborg-json`) and non-9.6.7 GHC versions were not run. |
| 2 (`getTokenShortOrVarLen`) | `cborg/src/Codec/CBOR/Read.hs:1544` (Haskell) | Pass `offset' + intToInt64 (BS.length bs')` instead of `offset'` to `getTokenVarLen` (`fix-391.diff`). | `getTokenVarLen` expects the stream offset after the prefix chunk `bs'`, as its other callers at lines 1290–1312 pass. | Same clean `cabal test cborg-tests` (290/290 pass), `repro/09/run.sh`, and the 133 multi-chunk inputs (0 differences). | Same as row 1 (two `ByteSpan` regression tests verified locally). |
| not counted (`fromFlatTerm`) | `cborg/src/Codec/CBOR/FlatTerm.hs:300..366, 731` (Haskell) | Bound `TkInteger` against `maxWord`/`minInt`, cast to `Word` before comparing with `maxWord32` in `intIsValidWord32`, and fix the duplicate `ConsumeInt` pattern at line 366 to `ConsumeIntCanonical` (`fix-392.diff`). | Matches the integer range checks of `Codec.CBOR.Read`'s byte decoder and routes `decodeIntCanonical` on `TkInteger` to `ConsumeIntCanonical`. | `cabal test cborg-tests` (290/290 pass before and after) from a clean checkout and `repro/09/flatterm.sh` (all 5 cases fixed). | 32-bit CI verification (5 HUnit regression cases verified locally). |
| 3 (`Serialise` of `List`) | `Cborg/Serialise.lean:87` (model) | Encode `[]` as `encodeListLen 0` and non-empty lists as `encodeListLenIndef ++ ... ++ encodeBreak` (`fix-3.diff`). | Haskell's `Serialise [a]` (`Codec/Serialise/Class.hs:169-171`) writes `encodeListLen 0` for `[]` and indefinite-length lists for `(_:_)`. | `make test` from a clean checkout (494/494 pass across `Reference`, `Encoding`, `Properties`, and `ThinClient`), `repro/09/run.sh`, and all 100,027 recorded `encode.List` inputs (82,731 → 0 differences). | Maintainer answer in [#3](https://github.com/katzenpost/cborg/issues/3) on whether definite-length list encoding was intentional. |
| 4 (`prettyHexEnc`) | `Cborg/Pretty.lean:89..245` (model) | Format `TkString` with `GHC.Show.showLitString` escaping and `TkFloat16`/`TkFloat32`/`TkFloat64` with Burger-Dybvig shortest round-trip digits (`GHC.Float.floatToDigits` + `FFGeneric`) at 24-bit and 53-bit precision (`fix-3.diff`). | Haskell's `prettyHexEnc` uses `Show` on `Text`, `Float`, and `Double`, whereas the model reused RFC 8949 diagnostic string quoting and 64-bit `Float.toString`. | Same clean `make test` (494/494 pass), `repro/09/run.sh`, and all 100,027 recorded `prettyHexEnc` inputs (all 9,856 differences on valid inputs become 0; only unconsumed-tail error wording and 31 `2^63` map-length overflow inputs remain). | Maintainer answer in [#3](https://github.com/katzenpost/cborg/issues/3) on whether Haskell-exact `Show` formatting is wanted. |

## What we do not count as an error

Of the 164 tests, 99 differ somewhere. Most of them differ only in how a failure is described: both sides reject the input and name another reason or position. In these cases Haskell itself looks wrong, but one side rejects the input:

- `fromFlatTerm` checks ranges badly. `decodeWord32` accepts 4294967301 and returns 5. `decodeIntCanonical` rejects every `TkInteger`, even 7, because line 366 of `FlatTerm.hs` names `ConsumeInt` where `ConsumeIntCanonical` is meant. The released version 0.2.10.0 gives the same answers. We found no earlier report of this and reported it as [cborg #392](https://github.com/well-typed/cborg/issues/392). The issue suggests a fix, and with it the 290 tests of `cborg` pass.
- `prettyHexEnc` takes a map length of 2^63 for a negative number.

The model documents or explains these choices: it rejects bytes after the end of a value, reads arrays in both forms, uses one NaN for all of them, and prints strings in `diagnosticNotation` as the standard does.

## What was tested

Most tests call one function once. `sequence` runs a random list of decoders one after the other on one input. `incremental`, which found errors 1 and 2, does the same with the input cut into pieces at random places. CBOR inputs are built from valid ones with changes, such as longer headers than needed, cut ends and values next to the limits of each size. `units.py` has the details, and the shared settings apply.

The recorded run used seed 51: 16,471,717 inputs in 11 minutes 52 seconds on 15 processes. 65 tests agree on every input.

| Test | Inputs | Different | First | Why |
|---|---:|---:|---:|---|
| `incremental` | 100,387 | 9,846 | 4th | errors 1 and 2 for 68 inputs, descriptions of failures for the rest |
| `encode.List` | 100,027 | 82,731 | 2nd | error 3 |
| `prettyHexEnc` | 100,027 | 39,752 | 22nd | error 4 for 39,721 inputs, the map length for 31 |

We did not record which input of `incremental` was the first with wrong bytes. Because other differences hid the 68, we had to sort them by kind to see errors 1 and 2.

## What the driver looks like

```haskell
-- p/09/Original.hs
("incremental", \[p, b, c] -> fed (progD p) (chunks (by b) (map toInt (toList' c))))
```

```lean
-- p/09/Driver.lean
fn "incremental" (fun (p : Prog) (b : ByteArray) (cs : List Nat) => feed 0 (chunks b cs) (deserialiseIncremental p.dec)),
```

The arguments are the list of decoders, the bytes, and the sizes of the pieces. This is a short exchange for error 3, with the list `[0]`:

```text
request:  {"op":"run","theorem":"encode.List","value":{"record":{"a0":{"list":[{"int":"0"}]}}}}
Haskell:  {"ok":{"list":[{"int":"159"},{"int":"0"},{"int":"255"}]}}
Lean:     {"ok":{"list":[{"int":"129"},{"int":"0"}]}}
```

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 09 && sh build.sh 09
sh repro/09/run.sh                     # without Diffo; saved as repro/09/output.txt
sh repro/09/flatterm.sh                # fromFlatTerm; saved as repro/09/flatterm.txt
python3 kit/run.py p/09 100000 51 15   # the recorded run
```

In the output, part 3 shows errors 1 and 2, part 1 shows error 3, and part 2 shows error 4.
