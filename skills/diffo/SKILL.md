---
name: diffo
description: >-
  Run Diffo differential testing between an original program (C, Go, Haskell,
  Java, JS/TS, Julia, Python, Rust, etc.) and its executable Lean 4 model.
  Use when the user asks to launch Diffo, test or verify a Lean 4 formalization
  against an implementation, onboard a new project/target to Diffo, run
  `diffo prepare`/`start`/`run`/`preflight`/`report`/`replay`, or investigate
  and confirm differential testing discrepancies.
---

# Diffo — Differential Testing for Lean 4 Models

Diffo runs an original program and its executable Lean 4 model on the same
generated inputs, classifies outcomes, shrinks discrepancies, and helps trace
disagreements back to the Lean theorems.

## 1. Bootstrap `diffo` (One-Click Setup)

Resolve or build the `diffo` CLI binary first by running the bundled helper:

```sh
DIFFO_BIN="$(bash ./scripts/ensure_diffo.sh)"
```

*(Adjust the path to `ensure_diffo.sh` relative to this skill's directory.)*

What `ensure_diffo.sh` does:
1. Uses `$DIFFO_BIN` or `diffo` on `PATH` if already installed. An installed
   `diffo` (`cargo install --locked diffo-cli`) needs `DIFFO_HOME` set to a
   Diffo checkout for `prepare` and `check-input-types`.
2. Otherwise searches the current directory (and `$DIFFO_HOME`) for a Diffo
   checkout (`Cargo.toml` with `diffo-cli`), checks `cargo` and `uv`, and runs
   `uv sync --frozen && cargo build --locked -p diffo-cli` if `target/debug/diffo`
   does not exist yet.
3. If no Diffo checkout is found, asks the user for their Diffo path or clones
   `https://github.com/pae-labs/Diffo.git` (only with user confirmation).

## 2. Choose the Workflow

| Scenario | Workflow | When to use |
|---|---|---|
| **A. Existing target** | `preflight` → `run` → `report` | `targets/<name>/diffo.toml` already exists (e.g. `heapsort`, `text-greeting`, `pyform-range`). |
| **B. Automatic Fast-Path** | `prepare --auto` → `start` | **Linux + `bwrap` + authenticated `codex`**, committed Git checkout at `HEAD`, and function matches one of the 8 built-in ABIs. See [auto-fast-path.md](./references/auto-fast-path.md). |
| **C. Standard Target Onboarding** *(default)* | Scaffold `targets/<name>/` → qualify → `run` → `report` | Any fresh project, any language or signature, stateful or stateless, macOS or Linux. |

If unsure which workflow fits the user's project, inspect the repo first (OS,
languages, Lean toolchain, existing `targets/`). Default to **C** on macOS or
for custom types.

---

## 3. Workflow A: Run an Existing Target

```sh
# 1. Smoke-test both workers with the known-good fixture
"$DIFFO_BIN" preflight --target targets/<name> --unit <unit> < targets/<name>/preflight.json

# 2. Run a differential testing campaign (random mode with automatic shrinking)
"$DIFFO_BIN" run \
  --target targets/<name> \
  --unit <unit> \
  --generator primary \
  --mode random \
  --seed 17 \
  --count 10000 \
  --output runs/<name>

# 3. Aggregate summary tables
"$DIFFO_BIN" report --output runs/<name>
```

For coverage-guided fuzzing (LibAFL), pass `--mode fuzz` (add `--lean-coverage`
on Linux when `coverage_run` is configured in `diffo.toml`).

---

## 4. Workflow B: Automatic Fast-Path (`prepare --auto` → `start`)

Check prerequisites first: Linux, `bwrap` (Bubblewrap), authenticated `codex`,
source compiler, and the project's pinned Lean toolchain. Read
[auto-fast-path.md](./references/auto-fast-path.md) for the 8 supported ABIs and
external-source env vars (`DIFFO_JULIA_SOURCE`, `DIFFO_INTERVAL_SOURCE`,
`DIFFO_LAKE_PACKAGES`).

```sh
# Optional: preview candidate pairs without compiling
"$DIFFO_BIN" prepare <project-git-dir> --discover --output out-discover

# Build and qualify a reusable bundle (publishes ready/prepared.json on success)
"$DIFFO_BIN" prepare <project-git-dir> --auto --output ready

# Run the campaign offline (no Codex calls)
"$DIFFO_BIN" start ready --output run-out --seed 1729 --count 248
```

- Always pass a **new** `--output` directory for each `prepare` and `start`.
- `prepare --auto` reads committed `HEAD` only (not uncommitted edits) and sends
  source excerpts to Codex — confirm the user is okay sharing the source.
- For wall-time runs, replace `--count` with `--duration-secs <N>`.

---

## 5. Workflow C: Standard Target Onboarding (Any Project)

### Step 1 — Pair original functions with Lean definitions & theorems
Inspect the user's original implementation and Lean 4 model. Identify:
- Full 40-char Git commit hashes for `[original]` and `[lean]`.
- Exact Lean toolchain (from `lean-toolchain`).
- Candidate `(original entry point, Lean definition, Lean theorem)` units.

### Step 2 — Scaffold `targets/<name>/`
Create a self-contained directory containing:
- `diffo.toml` — pinned commits, worker commands, generators, `[[unit]]` list.
- `compare.toml` — value/error comparison policy and `[declared_errors]`.
- `preflight.json` — one known-good tagged-JSON fixture `{"value": ..., "expected": {"ok": ...}}`.
- Original driver — JSONL worker handling `echo` and `run`.
- Lean adapter — JSONL worker handling `echo`, `run`, and `check_q` (reuse `lean/Diffo.lean` when on Lean 4.35.0, or embed the codec).
- Input generator — Python (recommended: `diffo_hypothesis` + Hypothesis) handling `describe`, `seeds`, `generate`, `fuzz`, `check`, and `violate`.

Read [wire-protocol.md](./references/wire-protocol.md) for exact schemas,
tagged-JSON encoding rules, and copy-pasteable worker templates. Reference
examples in the Diffo repo: `targets/heapsort/`, `targets/text-greeting/`,
`targets/pyform-range/`.

### Step 3 — Qualify the harness before spending test budget
Run every applicable check and fix failures before running a campaign:

```sh
# Mandatory: known-good fixture passes both workers & budget gate
"$DIFFO_BIN" preflight --target targets/<name> --unit <unit> < targets/<name>/preflight.json

# Recommended when adapter-fixtures.json exists:
"$DIFFO_BIN" check-driver examples --target targets/<name>
"$DIFFO_BIN" check-adapter --target targets/<name>

# Recommended when generator declares restrictions:
"$DIFFO_BIN" check-restrictions --target targets/<name> --unit <unit>
```

You can also test a single ad-hoc input anytime:
```sh
echo '<tagged-json-value>' | "$DIFFO_BIN" submit --target targets/<name> --unit <unit>
```

### Step 4 — Run the campaign and inspect findings
```sh
"$DIFFO_BIN" run \
  --target targets/<name> \
  --unit <unit> \
  --generator primary \
  --mode random \
  --seed 17 \
  --count 10000 \
  --output runs/<name>

"$DIFFO_BIN" report --output runs/<name>
```

**Exit codes (`run` and `start`)**:
- `0`: clean evidence (campaign finished without worker incidents — **does not** mean zero discrepancies).
- `1`: unclean evidence (crash, timeout, invalid input, or incomplete reduction).
- `2`: invalid arguments or configuration.

---

## 6. Confirming Discrepancies (Mandatory Before Reporting a Bug)

Never treat a raw Diffo discrepancy as a confirmed bug without independent
verification:
1. Replay in fresh processes:
   ```sh
   "$DIFFO_BIN" replay runs/<name>/findings/<finding-dir>
   ```
2. Reproduce the minimal input **without Diffo**, directly against the
   unmodified original program and unmodified Lean model.
3. Classify root cause: **Lean model bug**, **original program bug**, **driver/adapter bug**, or **documented divergence**.
4. Trace why the Lean theorem(s) did not rule out the discrepancy (e.g., precondition too strong, postcondition too weak, theorem proves property of a different helper).
