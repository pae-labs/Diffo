# Onboarding a Project to Diffo

This document defines the standardized workflow for connecting a fresh project (an original program and its executable Lean 4 model) to Diffo for differential testing.

## Choose an Onboarding Path

Diffo supports two standardized workflows:

| Path | When to use | Commands | Requirements |
|---|---|---|---|
| **1. Standard Target Onboarding** (default) | Any fresh project: any source language, custom types, multi-step/stateful drivers, macOS or Linux | Create `targets/<name>/` → `diffo preflight` / `check-*` → `diffo run` → `diffo report` / `replay` | `diffo` CLI, source compiler/runtime, Lean toolchain |
| **2. Automatic Fast-Path** | A local Git checkout whose target function matches one of the [8 built-in ABIs](cli.md#which-functions-can-run) | `diffo prepare ./project --auto --output ready` → `diffo start ready --output run` | Linux, Bubblewrap (`bwrap`), authenticated `codex`, source + Lean toolchains |

Use **Path 1** whenever your project does not fit one of the 8 built-in ABIs or you want full control over the driver, generator, and comparison policy.

---

## Prerequisites & Build

From the Diffo repository root:

```sh
uv sync --frozen
cargo build --locked -p diffo-cli
```

This builds `target/debug/diffo`. Run `target/debug/diffo --help` or `target/debug/diffo <subcommand> --help` to inspect all options.

---

## Path 1: Standard Target Onboarding (`targets/<name>/`)

Everything specific to one evaluated project lives in a self-contained target directory (for example `targets/<name>/`). Diffo's Rust engine (`diffo-core`, `diffo-fuzz`, `diffo-cli`) never parses your source language directly; it communicates with three long-running worker processes over line-delimited JSON (JSONL).

### Step 1: Create the target directory layout

```text
targets/<name>/
  diffo.toml              # Required: pinned commits, worker commands, test units
  compare.toml            # Required: comparison policy and declared original errors
  preflight.json          # Recommended: one known-good fixture to smoke-test both sides
  driver.* / worker.*     # Original-side driver (any language)
  Adapter.lean            # Lean-side adapter (may reuse lean/Diffo.lean)
  generator.py            # Input generator (Python + Hypothesis recommended)
  adapter-fixtures.json   # Optional: cited upstream examples & probes for check-adapter/check-driver
  planted-errors.json     # Optional: custom mutations for check-adapter check 4
```

Minimal working examples in this repository:
- [`targets/heapsort/`](../targets/heapsort/) — concise Haskell + Lean target with both a hand-written and a Hypothesis generator.
- [`targets/text-greeting/`](../targets/text-greeting/) — Rust + Lean target.
- [`targets/pyform-range/`](../targets/pyform-range/) — CPython + Lean multi-unit target with `diffo_hypothesis` restrictions.

### Step 2: Write `diffo.toml` and `compare.toml`

`diffo.toml` is parsed strictly (unknown top-level tables are rejected; extra keys inside `[original]` and `[lean]` are preserved as build metadata):

```toml
[original]
repo = "https://github.com/org/project.git"
commit = "<full-40-char-commit-hash>"
run = ["python3", "-B", "worker.py", "original"]

[lean]
repo = "https://github.com/org/lean-model.git"
commit = "<full-40-char-commit-hash>"
toolchain = "leanprover/lean4:v4.18.0"
run = ["python3", "-B", "worker.py", "lean"]
# Optional (Linux fuzz mode with edge coverage):
# coverage_run = ["./lean-adapter-cov"]

[generators]
primary = ["uv", "run", "--frozen", "--no-sync", "python", "-B", "generator.py"]

[[unit]]
name = "myFunc"
theorem = "Model.myFunc_spec"
```

- Every worker command runs with the target directory as its working directory.
- `commit` must be a full commit hash (not a branch or tag) so results remain reproducible.

`compare.toml` specifies how outputs and errors are compared:

```toml
[comparison]
values = "exact"
errors = "exact"

[declared_errors]
myFunc = []
```

List under `[declared_errors]` any expected error prefixes that the original is documented to raise for each unit.

### Step 3: Implement the three workers (JSONL protocol)

Each worker reads one JSON object per line from `stdin` and writes one JSON object per line to `stdout` (always flush after each line). Values use **tagged JSON** so every language decodes identically:

```json
{"int": "-42"}          {"bool": true}        {"none": null}
{"bytes": "789c4b4c"}   {"str": "hello"}      {"float": "0x1.8p+1"}
{"list": [...]}         {"tuple": [...]}      {"record": {"a": {"int": "1"}}}
```

Integers travel as base-10 strings (no leading zeros except `"0"`), bytes as lowercase hex, and floats as exact hex floats (`inf`, `-inf`, `nan`). See [System Design](system-design.md#the-message-format) for exact wire validation rules.

#### 3a. Original driver
Handles `echo` (for codec checks) and `run`:
```json
// Request
{"op": "echo", "value": <tagged>}
{"op": "run", "theorem": "Model.myFunc_spec", "value": <tagged>}

// Response (one of)
{"ok": <tagged>}
{"error": "ErrorType: message"}
{"rejected": "setup"}        // driver could not construct input object
{"rejected": "budget"}       // excluded by resource budget (omitted from table)
{"rejected": "precondition"} // violates documented original precondition
{"protocol_error": "..."}
```

#### 3b. Lean adapter
Handles `echo`, `run`, and `check_q` (you can reuse the Lean codec in [`lean/Diffo.lean`](../lean/Diffo.lean)):
```json
// Request
{"op": "echo", "value": <tagged>}
{"op": "run", "theorem": "Model.myFunc_spec", "value": <tagged>}
{"op": "check_q", "theorem": "Model.myFunc_spec", "value": <tagged>, "output": {"ok": <tagged>}}

// Response for run (one of)
{"ok": <tagged>}
{"error": "..."}
{"rejected": "type"}         // Lean input type cannot represent the value
{"rejected": "precondition"} // theorem precondition P does not hold

// Response for check_q (one of)
{"q": "holds"}
{"q": "fails"}
{"q": "unchecked", "why": "..."}
```

#### 3c. Input generator
Recommended: Python with Hypothesis (see [`py/diffo_hypothesis`](../py/diffo_hypothesis) or [`targets/heapsort/generator.py`](../targets/heapsort/generator.py)). Must answer:

```json
// Describe active restrictions
{"op": "describe", "unit": "myFunc"}
-> {"restrictions": [{"id": "size_limit", "kind": "budget", "source": "generator.py"}]}

// Deterministic boundary seeds
{"op": "seeds", "unit": "myFunc"}
-> {"samples": [<tagged>, ...]}

// Random mode batch draw (reproducible from seed)
{"op": "generate", "unit": "myFunc", "seed": 17, "count": 500}
-> {"samples": [<tagged>, ...]}

// Fuzz mode byte-to-sample draw (used with --mode fuzz)
{"op": "fuzz", "unit": "myFunc", "data": "<hex-bytes>"}
-> {"sample": <tagged>}   // or {"sample": null} if bytes do not decode to a valid input

// Restriction check (used during shrinking and preflight)
{"op": "check", "unit": "myFunc", "value": <tagged>}
-> {"holds": {"size_limit": true}}

// Optional: violating samples (used by diffo check-restrictions)
{"op": "violate", "unit": "myFunc", "restriction": "size_limit"}
-> {"samples": [<tagged>, ...]}
```

### Step 4: Run qualification checks

Before spending a testing budget, qualify the harness with Diffo's built-in checks:

```sh
# 1. Smoke-test both workers and the generator budget gate with one known-good fixture
target/debug/diffo preflight --target targets/<name> --unit myFunc < targets/<name>/preflight.json

# 2. (If adapter-fixtures.json is provided) Verify original driver independently
target/debug/diffo check-driver examples --target targets/<name>

# 3. (If adapter-fixtures.json is provided) Run all four adapter checks:
#    codec round-trip, determinism, upstream examples, and planted mutants
target/debug/diffo check-adapter --target targets/<name>

# 4. (If generator declares checked/documented restrictions) Verify restrictions
target/debug/diffo check-restrictions --target targets/<name> --unit myFunc

# 5. (Optional) Compare independent generator schema vs driver schema
target/debug/diffo check-input-types --independent gen/input-type.toml --driver driver/input-type.toml
```

Format of `preflight.json`:
```json
{
  "value": {"list": [{"int": "3"}, {"int": "-1"}]},
  "expected": {"ok": {"list": [{"int": "-1"}, {"int": "3"}]}}
}
```

### Step 5: Run campaigns, inspect reports, and replay findings

Run a differential testing campaign:

```sh
# Random mode (draws batches from generator, automatically shrinks discrepancies)
target/debug/diffo run \
  --target targets/<name> \
  --unit myFunc \
  --generator primary \
  --mode random \
  --seed 17 \
  --count 10000 \
  --output runs/<name>

# Coverage-guided fuzz mode (LibAFL mutator driving the generator's `fuzz` op)
target/debug/diffo run \
  --target targets/<name> \
  --unit myFunc \
  --generator primary \
  --mode fuzz \
  --seed 17 \
  --count 10000 \
  --output runs/<name>-fuzz
```

Exit codes for `diffo run`:
- `0`: clean evidence (campaign finished without worker incidents; **does not** mean zero discrepancies).
- `1`: unclean evidence (crash, timeout, invalid input, or incomplete reduction).
- `2`: invalid arguments or configuration.

Aggregate results across units/generators and replay saved findings in fresh processes:

```sh
target/debug/diffo report runs/<name>
target/debug/diffo replay runs/<name>/findings/<finding-dir>
```

You can also test a single ad-hoc input through both workers at any time:

```sh
echo '{"list": [{"int": "1"}, {"int": "0"}]}' | \
  target/debug/diffo submit --target targets/<name> --unit myFunc
```

### Step 6: Confirm discrepancies and record trophies

A discrepancy reported by Diffo is a candidate until confirmed:
1. Reproduce the input **without Diffo**, using the unmodified original and unmodified Lean model directly.
2. Determine which side is wrong (original, model, driver bug, or documented divergence) and trace why the Lean theorems did not rule it out.
3. If confirmed as an error in either project, record it under `docs/trophies/<project>.md` following the counting and reporting rules in [`docs/trophies/README.md`](trophies/README.md).

---

## Path 2: Automatic Fast-Path (`diffo prepare --auto` → `diffo start`)

When your local Git checkout matches one of the 8 built-in ABIs (`word32`, `text-option`, `i32-f64`, `u64-bezout`, `f64-digits-out`, `julia-int8-pair`, `interval-set-trace`, `cyclic-constraint-rows`), Diffo can discover the pair, build and qualify both adapters, and generate a Hypothesis worker automatically:

```sh
# Optional: inspect discovered candidate pairs without compiling
target/debug/diffo prepare ./project --discover --output report

# Build and qualify a reusable bundle (publishes ready/prepared.json on success)
target/debug/diffo prepare ./project --auto --output ready

# Run the fuzz campaign offline (no Codex calls)
target/debug/diffo start ready --output run --seed 1729 --count 248
```

See [docs/cli.md](cli.md) for the complete ABI table, environment variables for external-source profiles (`DIFFO_JULIA_SOURCE`, `DIFFO_INTERVAL_SOURCE`, `DIFFO_LAKE_PACKAGES`), timeouts, and Linux/Bubblewrap prerequisites.
