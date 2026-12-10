# Testing a function against its Lean model

> Looking to onboard a fresh project with custom types or outside the 8 built-in ABIs below? See the standardized onboarding guide in [docs/onboarding.md](onboarding.md).

Use a trusted local Git checkout of the model. Most profiles discover both implementations in that checkout. External profiles require a separate original checkout. The following commands work from the Diffo checkout after `uv sync --frozen` and `cargo build --locked -p diffo-cli`. A `diffo` installed with `cargo install --locked diffo-cli` runs the `prepare` scripts of the Diffo checkout in `DIFFO_HOME`; check out the tag matching `diffo --version` and run `uv sync --frozen` there.

```sh
target/debug/diffo prepare ./project --auto --output ready
target/debug/diffo start ready --output run --seed 1729 --count 248
```

`prepare --auto` reads committed source at `HEAD`, not uncommitted files. It sends source excerpts to authenticated Codex for pairing. Use it only with code you can share. It compiles the selected functions, checks each adapter against separate native calls, generates a Hypothesis input worker, and tests the workers together. Only a successful run publishes `ready/prepared.json`. Keep the entire bundle, not just the receipt. There is no fallback to a hand-written recipe. Without `--auto`, `prepare` explicitly uses the older registered-revision workflow instead.

`start` runs a trusted prepared bundle without consulting Codex. `--count` is the number of mutation observations **after** generator seeds. It prints the first observed difference and saves all observations and a summary under `run/<generator>/`. Exit 0 means the campaign completed, **not** that every output agreed. Exit 1 means incomplete or failed evidence; exit 2 means invalid arguments or configuration. Repeat `start` with the same bundle and seed but a fresh output directory to replay the input stream. A new `prepare` can select a different pair or generator.

For a wall-time experiment, use `start ready --duration-secs 86400 --output run` instead of `--count`. The clock starts after seeds; setup and finalization are extra. Separate runs can share a read-only prepared bundle with different seeds and output directories. CPU affinity limits where a process and its children run; it does not split one campaign across many cores.

Each worker gets 60 seconds to answer its first request after it starts. A Lean model that imports all of Mathlib needs about ten. That first request is not charged to the per-input deadline, `--timeout` (5 seconds by default), which applies to everything after it; a worker that loads lazily may need a larger one for its next calls. A worker that is restarted after a failure gets `--timeout` plus twice the time its first start took, up to the same 60 seconds, so an input that hangs right after a restart can take longer than `--timeout` to be recorded.

## Which functions can run?

Automatic preparation picks the highest-ranked supported pair. Use `--auto --abi word32` or `--auto --abi text-option` to require a contract, without naming a file or function. `--discover` instead produces a candidate report without compiling sources or publishing a bundle. A proposed pair is a hypothesis of shared intent, not proof that the functions must agree.

| ABI | Original | Lean | Comparison |
|---|---|---|---|
| `word32` | Rust `(&[u32], u32) -> i32` or `u32`; Go `([]uint32, uint32)` returning `int32` or `uint32` | `List UInt32 → UInt32 → UInt32` | Compare all 32 result bits. A signed `-1` equals unsigned `4294967295`; no other integer widths are coerced. |
| `text-option` | Rust `(&str) -> Option<String>` | `String → Option String` | Both absent, or both present with exactly the same text. |
| `i32-f64` | Rust `i32 -> f64` | `Int32 → Float` | Compare the complete 64-bit result (encoded as unsigned decimal bits), not rounded decimal text. Every NaN counts as the same result. |
| `u64-bezout` | Rust `(u64, u64) -> (u64, i128, i128)` | `Nat → Nat → Nat × Int × Int` | Supply the same two unsigned 64-bit inputs and compare all three integer results exactly. No truncation or modulo comparison. |
| `f64-digits-out` | C `int(double, char *, int *)` with a documented bounded digits buffer | Binary64 bits passed to the documented shortest-mode Lean function | Compare the C return count, digit string and written decimal point separately; inputs are positive finite nonzero binary64 bit patterns. |
| `julia-int8-pair` | A public Julia Base integer arithmetic method on `(Int8, Int8)` | A bound fixed-width integer model returning a value or an exception | Compare the exact signed result or the arithmetic exception class, not exception messages. |
| `interval-set-trace` | Rust set with an inclusive range mutator returning whether the set changed | A pure insertion returning a new range set | Start empty for each input. Compare the change flag and complete ordered range list after **each** insertion, including empty/reversed intervals. |
| `cyclic-constraint-rows` | Python vertex constructed from exact sector angles | A finite closed walk with a checked alternating-extrema invariant | Compare the full multiset of local constraint rows. Ignore row and summand enumeration order, but preserve endpoint direction, multiplicity, and which creases or sector produced the row. |

For `f64-digits-out`, the public C header must document the buffer bound and output contract, and the source must identify the Lean shortest-mode call. Pointers and buffer sizes are not generated inputs. Supply the pinned Lean compiler and trusted, built Git dependencies in the package's usual `.lake/packages` directory (or set `DIFFO_LAKE_PACKAGES` to that directory). `prepare` builds the selected C translation unit and imported project Lean modules offline. Keep the recorded toolchain and dependency cache available at `start`.

For `julia-int8-pair`, set `DIFFO_JULIA_SOURCE` to a local checkout of Julia Base and `DIFFO_JULIA_BIN` to the installed `bin/julia`. These are dependency locations, not endpoint selectors. The cited source revision, the installed runtime and the dispatched method must match. The bundle records distinct original and model commits; retain the recorded runtime and pinned Lean compiler for `start`.

For `interval-set-trace`, set `DIFFO_INTERVAL_SOURCE` to the original Rust checkout. This opts into a **historical comparison**, not a model-cited revision. Both checkouts need their upstream Git origins. Check out the original at the first commit on its `origin/HEAD` first-parent history at or before the model commit time; use a non-shallow upstream clone. Provide the pinned Lean compiler, built locked Lake dependencies, and the original's locked Cargo dependencies. No method, module, or file selector is needed. Reports from this profile must be counted separately from comparisons against an original revision specified by the model. Each request supplies up to eight ordered intervals with endpoints from −127 to 127.

For `cyclic-constraint-rows`, the software and model come from the same checkout. Supply the pinned Lean compiler and the built packages from its Lake manifest. An input gives 2, 4, 6, or 8 cyclic positions, alternating between `[1,8]` and `[-8,0]`. Python receives the absolute differences between consecutive positions, including the closing edge, with zero tolerance. Lean receives the positions directly. A successful campaign compares local row construction, not global flat-foldability, parsing, or the proofs of the paper.

`word32` inputs have at most 16 elements. Duplicates and order are preserved; the driver does not silently sort a list. The domain is not a theorem precondition. Campaign rows use unsigned word values; `adapter-build.json` records raw native results for qualification probes. Neither contract checks a Lean theorem or builds the entire upstream application.

Prerequisites: Linux, working Bubblewrap namespaces, authenticated `codex`, source-language compilers, and installed Lean toolchains. For the examples, use Rust, Go and Lean `v4.18.0` (text) / `v4.32.2` (word transfers). Input repositories need no Diffo files. Use a fresh output path for each preparation and campaign. On failure inspect `inventory.json`, `discovery.json` and the build or generator diagnostic in order; absence of `prepared.json` means there is nothing to `start`.
