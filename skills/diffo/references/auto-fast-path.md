# Diffo Automatic Fast-Path (`prepare --auto` → `start`)

Use this path when running on **Linux** with **Bubblewrap (`bwrap`)**,
authenticated **Codex**, source-language compilers, and the target's pinned Lean
toolchains, and when the project matches one of the 8 built-in ABIs below.

## Supported ABIs

Pass `--abi <name>` to `diffo prepare --auto` to require a specific contract, or
omit it to pick the highest-ranked supported pair.

| ABI | Original | Lean | Comparison |
|---|---|---|---|
| `word32` | Rust `(&[u32], u32) -> i32`/`u32`; Go `([]uint32, uint32) -> int32`/`uint32` | `List UInt32 → UInt32 → UInt32` | All 32 result bits (signed `-1` == unsigned `4294967295`) |
| `text-option` | Rust `(&str) -> Option<String>` | `String → Option String` | Both absent, or both present with identical text |
| `i32-f64` | Rust `i32 -> f64` | `Int32 → Float` | Exact 64-bit IEEE-754 bits (all NaNs equal) |
| `u64-bezout` | Rust `(u64, u64) -> (u64, i128, i128)` | `Nat → Nat → Nat × Int × Int` | Exact match on all three integers |
| `f64-digits-out` | C `int(double, char *, int *)` with bounded digits buffer | Binary64 bits → shortest-mode Lean function | Return count, digit string, and decimal point separately |
| `julia-int8-pair` | Public Julia Base integer arithmetic on `(Int8, Int8)` | Fixed-width integer model returning value or exception | Exact signed result or exception class |
| `interval-set-trace` | Rust set with inclusive range mutator returning changed flag | Pure insertion returning new range set | Change flag + ordered range list after each insertion |
| `cyclic-constraint-rows` | Python vertex from exact sector angles | Finite closed walk with alternating-extrema invariant | Full multiset of local constraint rows |

## External-Source Environment Variables

- `f64-digits-out`: provide built Lake dependencies in `.lake/packages` or set
  `DIFFO_LAKE_PACKAGES`.
- `julia-int8-pair`: set `DIFFO_JULIA_SOURCE` (local Julia Base checkout) and
  `DIFFO_JULIA_BIN` (installed `bin/julia`).
- `interval-set-trace`: set `DIFFO_INTERVAL_SOURCE` (non-shallow upstream Rust
  checkout with `origin/HEAD` history).

## Operational Notes

- `prepare --auto` reads committed sources at `HEAD` only (uncommitted edits are
  ignored) and never falls back to hand-written recipes.
- Only a fully qualified run publishes `<output>/prepared.json`. Keep the entire
  bundle directory, not just `prepared.json`.
- `start` runs offline (no Codex calls) and can reuse a read-only prepared
  bundle across multiple seeds and fresh `--output` directories.
- Worker startup timeout: 60s for the first request (not charged to `--timeout`,
  which defaults to 5s per subsequent input).
- On `prepare` failure, inspect files in `<output>/` in order:
  1. `inventory.json`
  2. `discovery.json`
  3. Build or generator diagnostic logs
