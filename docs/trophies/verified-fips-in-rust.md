# What Diffo found in atlas-ignota/verified-fips-in-rust

**Date:** 2026-12-06

## TL;DR

[atlas-ignota/verified-fips-in-rust](https://github.com/atlas-ignota/verified-fips-in-rust) holds Rust reference implementations of SHA-1 and AES, a Lean model of both, and proofs that the model agrees with a Lean translation of the Rust code. Diffo ran 72 functions of the Rust side and of the Lean model on the same inputs. The 68 AES functions agreed on every input. The four SHA-1 functions differed on 3,910 inputs, and one error in the Rust code explains all of them. The Rust SHA-1 returns a wrong digest for every message that has at least one block after padding, the empty message included, and the Lean model returns the digest of the standard. The error entered the repository in the refactor `25b8bd1` (2025-01-22) and is on `main` at `e85e632`. It has not been reported.

| # | Where | Function | Wrong inputs | Example | Rust | Lean |
|---|---|---|---|---|---|---|
| 1 | **Rust** | `process`, and `hash` through it | Every message with at least one block after padding | the empty message | `1c7d45c563c3b175dbd36471483d21196d8a7ba0` | `da39a3ee5e6b4b0d3255bfef95601890afd80709` |

Both sides are in the same repository, at commit `e85e6328692bd81ec4456d7f3fd4703a2bac2ebc`, the head of `main` on 2026-12-06. The Rust side is `rust/src/algorithms/sha1.rs`, built with `nightly-2024-10-23`, the toolchain that the repository names. The Lean side is `lean/VerifiedFipsCryptography/Equivalence/SHA1/Structured.lean` and `lean/VerifiedFipsCryptography/Specs/SHA1.lean`, built with Lean `v4.16.0-rc2`, the toolchain that the repository names.

## Why Rust returns the wrong digest

SHA-1 compresses each block of 64 bytes in 80 rounds. The Rust code keeps the state in two vectors of four words, `h0` and `h1`, and after each group of four rounds the newer state passes from one to the other. `process` (`rust/src/algorithms/sha1.rs:287-303`) splits the 80 rounds into `process_rounds_0` (lines 251 to 265) and three calls of `process_rounds_i` (lines 269 to 285).

`process_rounds_0` ends with the newer state in `h1` and returns `(h0, h1, w1, w2, w3, w4)`, the newer state second. `process_rounds_i` is written for that order. Its first round reads `h0` as the older state and applies the round to `h1`. It runs five groups of four rounds, an odd number, so it ends with the newer state in `h0` and returns that first. The next call again reads the first component as the older state, so for the rounds 40 to 80 the two vectors have exchanged roles.

A scratch copy with the two vectors exchanged before the second and the third call returns the four reference digests of the appendix. The version before the refactor `25b8bd1` returns the right digests for the empty message, for `abc` and for `The quick brown fox jumps over the lazy dog` (that older version panics on a message of 65 bytes, which we did not pursue). The test of the repository prints one digest and asserts nothing (lines 400 to 406), so nothing in the repository notices.

## Why the proof did not rule it out

The repository states that a Lean translation of the Rust code returns the digest of its Lean specification (`Equivalence/SHA1/Equivalence.lean`, lemma `hash`). The proof passes through `SemanticEquiv.process`, which says that the translation of `process` and the `process` of the specification return the same state. That lemma is admitted with `sorry` (`Equivalence/SHA1/SemanticEquiv.lean:59-66`), under a comment that it needs an arithmetic hammer. It is the step that covers the rounds with the exchanged vectors. Read side by side, the translation (`Equivalence/SHA1/Translated.lean:241-292`) keeps the order of the two vectors that the Rust code has. If it keeps the behavior as well, the admitted lemma is false for every block. We did not run the translation, because its operations on scalars end in unfinished operations of the Aeneas runtime.

## What we do not count as an error

We count one error, and the 3,910 differences all come from it. The two `process` units differ on every input. `hash` differs on all of its 1,045 inputs. Of the 1,040 inputs of `hash_loop`, the 205 that agreed all have an empty list of blocks, so no block was compressed on them.

The 28 pairs without a harness are not differences. Their Lean functions call unfinished operations of the Aeneas runtime and stop with `INTERNAL PANIC: executed 'sorry'`. The notes of the run list them.

## What was tested

This model is the first of the 20 that the sampling protocol draws. An agent, `codex`, connected it in one session of four hours at most. It built the model, enumerated 2,970 definitions and sent 267 candidates to pairing. The pairing accepted 178, and a fixed order chose 100. The agent wrote harnesses for 72 of those.

One unit compares one call of a Lean function with the Rust function that it models. Each unit ran on 1,000 inputs that `generator.py` drew from the domains in `units.py`, and on the seeds of its domain. For `hash` the domain is a byte string of at most 256 bytes, mixed with the lengths 0, 1, 54, 55, 56, 57, 63, 64, 65, 119, 120, 127, 128, 129, 255 and 256, which lie around the bounds of the padding. For `process` it is five 32-bit words and one block of 64 bytes. The seed was `2026120701`, and `kit/run.py models 1000 2026120701 8` ran the inputs on eight processes.

The clock ran from 02:22:01 to 04:08:35, which is 6,394 s, on a machine with 80 cores. Diffo classified 74,187 inputs. All 3,910 differences were present in the first complete comparison, at 03:55:39. That is 93 minutes after the clock began, and most of that time went into the build and the pairing.

| Unit | What it compares | Inputs | Different |
|---|---|---:|---:|
| `SHA1.process` | The `process` of the specification with Rust `process` | 1,015 | 1,015 |
| `Structured.process` | The structured `process` with Rust `process` | 1,015 | 1,015 |
| `Structured.hash` | The digest of a message | 1,045 | 1,045 |
| `Structured.hash_loop` | The state after a list of blocks | 1,040 | 835 |

The harness passed the checks of the codec, of determinism and of the 20 examples from the tests of the repository. The fourth check runs after the clock on errors planted in the model. With 20 s for one answer it counted none of the three planted errors, each in an AES function: the first answer after a mutation takes 45 to 48 s, because this harness compiles the changed module when its worker starts, where its other answers take 12 ms. With 120 s it passes, 3 of 3 counted errors detected. `experiments/sample/models/01/check.json` holds that result, and `steps.jsonl` holds all three lines. The error on this page does not depend on it, since we reproduced it without Diffo.

## What the driver looks like

The Rust driver is one executable that answers one JSON request per line. Its Cargo build puts every byte of `rust/src/algorithms/sha1.rs` into a module and appends the functions that reach the private ones. The Lean driver is `Driver.lean`, which serves each unit, for example `fn "Structured.hash" (byteOp Structured.hash)`. It runs through the interpreter of Lean, because a native link with Aeneas crashes at start. This request went to both drivers, and the answers are printed in hexadecimal.

```
{"op":"run","theorem":"Structured.hash","value":{"record":{"a0":{"bytes":""}}}}
Rust driver:  1c7d45c563c3b175dbd36471483d21196d8a7ba0
Lean driver:  da39a3ee5e6b4b0d3255bfef95601890afd80709
sha1sum:      da39a3ee5e6b4b0d3255bfef95601890afd80709
```

## Where the report stands

Nothing has been reported because `atlas-ignota/verified-fips-in-rust` is archived and read-only on GitHub (with no active fork), so GitHub accepts no new issues on the repository. Its single existing issue, [#2](https://github.com/atlas-ignota/verified-fips-in-rust/issues/2), is about a Lake configuration error and does not mention the digest.

In a scratch copy we exchanged the two vectors before the second and the third call of `process_rounds_i`, and the four reference digests came out. The lemma `SemanticEquiv.process` cannot be proved while the Rust code has this error and the translation keeps its behavior.

## Appendix: Reproduction

Everything below runs without Diffo. `M` is the checkout of the repository at `e85e6328692bd81ec4456d7f3fd4703a2bac2ebc`, with `lean` built.

The model, from a file outside the checkout. It calls `Structured.hash` in `Equivalence/SHA1/Structured.lean` and prints the digests in hexadecimal.

```lean
import VerifiedFipsCryptography.Equivalence.SHA1.Structured

def hex (bs : Array UInt8) : String := String.join (bs.data.map fun b =>
  let n := b.toNat
  let ds := (Nat.toDigits 16 n).map fun c => (Char.toLower c).toString
  (if n < 16 then "0" else "") ++ String.join ds)

def main : IO Unit := do
  for m in ["", "abc", "The quick brown fox jumps over the lazy dog",
            "hello world hello world hello world hello world hello world "] do
    IO.println (hex (Structured.hash (m.data.map fun c => UInt8.ofNat c.toNat).toArray))
```

```bash
cd "$M/lean" && lake env lean --run repro-sha1.lean
```

The original, by its own test. The test prints a list of bytes and asserts nothing. The list begins with `96, 11, 15, 155`, which is the wrong digest `600b0f9b…` of the message of 65 bytes; the reference gives `7e804947…`.

```bash
cp -r "$M/rust" /tmp/rust && cd /tmp/rust && cargo test --offline -- --nocapture test_sha1
```

The original, on the same four messages as the model. Copy `rust/src/algorithms/sha1.rs` into a scratch crate as `src/algorithms/sha1.rs`, without changing a byte, and append one line to it. The crate declares `mod algorithms;` in `src/main.rs` and `pub mod sha1;` in `src/algorithms.rs`, and uses `nightly-2024-10-23`.

```rust
pub fn digest(message: &[u8]) -> Vec<u8> { hash(message) }
```


`src/main.rs` holds the loop that prints each digest in hexadecimal.

```rust
mod algorithms;
fn main() {
    for m in ["", "abc", "The quick brown fox jumps over the lazy dog",
              "hello world hello world hello world hello world hello world "] {
        let d = algorithms::sha1::digest(m.as_bytes());
        println!("{}", d.iter().map(|b| format!("{:02x}", b)).collect::<String>());
    }
}
```

```bash
cd /tmp/crate && cargo run --offline --quiet
for m in "" "abc" "The quick brown fox jumps over the lazy dog" \
         "hello world hello world hello world hello world hello world "; do
  printf '%s' "$m" | sha1sum; done
```

| Message | Rust | Lean and `sha1sum` |
|---|---|---|
| empty | `1c7d45c563c3b175dbd36471483d21196d8a7ba0` | `da39a3ee5e6b4b0d3255bfef95601890afd80709` |
| `abc` | `f3b72decaf305fa815cf9f90ddc77a55e185a8bd` | `a9993e364706816aba3e25717850c26c9cd0d89d` |
| the fox | `7727cd6d64d9f5f381d72c120a58f181de325aa2` | `2fd4e1c67a2d28fced849ee1bb76e7391b93eb12` |
| `hello world ` five times | `600b0f9b58c76eba8a812166c5298bc7014ecdc7` | `7e804947a52a5566a24642b42410491cb708ae08` |

The cause, in the scratch crate. Replace the three calls in `process` by the lines below, and the crate prints the four digests of `sha1sum`.

```rust
    let args = process_rounds_i(args, 1);
    let args = { let (a, b, w1, w2, w3, w4) = args; (b, a, w1, w2, w3, w4) };
    let args = process_rounds_i(args, 2);
    let args = { let (a, b, w1, w2, w3, w4) = args; (b, a, w1, w2, w3, w4) };
    let (h0, h1, _, _, _, _) = process_rounds_i(args, 3);
```

The run of Diffo, from the directory of the sample. The drivers are built by the commands in the notes of the run, `experiments/sample/models/01/NOTES.md`.

```bash
cd experiments/sample
req='{"op":"run","theorem":"Structured.hash","value":{"record":{"a0":{"bytes":""}}}}'
for d in models/01/target/debug/original-driver models/01/.lake/build/bin/driver; do
  printf '%s\n' "$req" | "$d" | python3 -c 'import json, sys; print(bytes(int(x["int"]) for x in json.load(sys.stdin)["ok"]["list"]).hex())'
done
```
