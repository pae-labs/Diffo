# System design: how Diffo is built

Architecture and wire-protocol overview for the `diffo` CLI, its libraries, and target harnesses.

## What we are building, in one paragraph

Diffo is a command-line tool, `diffo`, plus three small libraries. The tool is the fixed, trusted core: the part we write once and test independently. It runs the original program and the Lean port on the same inputs, sorts each result into the four acceptance cases, shrinks disagreeing inputs, checks the files agents write, and writes findings as reproduction scripts and Lean files. Everything specific to one project lives in a target directory. Coding agents write those files and the tool checks them. We do not build an agent framework. Existing coding agents (Claude Code, Codex, Pi) run as interchangeable workers, started by a thin script that controls which files each agent can see and records what it spent.

## Why a command-line tool and not an agent framework

- Discrepancy definitions, qualification checks, and campaign measurements hold regardless of what produced the harness or inputs.
- Agents and models must be swappable without changing the trusted engine, so the core cannot depend on any single agent framework.
- Everything we trust is deterministic: the message format, the table of acceptance cases, the adapter checks, the restriction checks, shrinking, replay, and the Lean findings. That is a tool, not a conversation.
- An agent can run `diffo` checks before reporting that a program is verified; a standalone command supports that workflow directly.

## The pieces

| Piece | Language | Trusted? | What it does |
|---|---|---|---|
| `diffo` (crates `diffo-core`, `diffo-fuzz`, `diffo-cli`) | Rust | Yes | Runs both sides, sorts results into the four cases, compares results through the policy, shrinks inputs, runs every check, stores and replays findings, writes Lean files. `diffo-fuzz` adds LibAFL. |
| `diffo_hypothesis` | Python | Yes, the library. No, the generators built with it | A thin layer over Hypothesis: `Restriction`, the encoding of values into messages, and a process that answers the tool's requests. It is not a new property-based testing library. |
| `Diffo` Lean library | Lean 4 | Yes | Decoding and encoding messages, a helper that turns a theorem's condition into a `rejected` answer, and templates for the Lean finding files. |
| Auto-prepare & qualification scripts (`agents/`) | Python and prompt templates | The scripts yes, the agents' output no | Discovery, adapter construction, prompt templates, and qualification checks for `diffo prepare` and `diffo check-input-types`. `diffo` runs them from the checkout in `DIFFO_HOME`, else from the checkout it was built in. |
| Target directories (`targets/<name>/`) | Any | No | Everything specific to one project: generators, the original-side driver, the Lean adapter, the comparison policy, and a manifest. Written by hand or by coding agents. |

## The unit we test: a theorem and its driver

Each test unit pairs an entry point in the original program with the corresponding Lean expression. A function-to-function pair is just a driver that makes one call. Each test unit in a target is:

- a theorem in the Lean project, named by its full Lean name (or the function/unit name when testing definitions directly without a single attached theorem);
- the Lean expression under test, which the Lean adapter evaluates;
- a driver: a short program in the original's language that computes the corresponding result using the original's calls;
- the driver's input type, which the generator produces values of.

## How one input flows through the system

```
diffo                     generator process           original driver         Lean adapter
  |                          (Python)                 (original's language)    (compiled Lean)
  |-- generate(bytes) -------->|                            |                       |
  |<-- value + restriction ----|                            |                       |
  |    results                                              |                       |
  |-- run(theorem, value) ------------------------------->  |                       |
  |<-- ok / error / rejected / crash / timeout -------------|                       |
  |-- run(theorem, value) ------------------------------------------------------->  |
  |<-- ok / error / rejected(type | precondition) ------------------------------------|
  |-- check_q(theorem, value, original's output) ------------------------------->   |   (part 2)
  |<-- holds / fails / unchecked --------------------------------------------------- |
  |
  sort into the four cases, apply the comparison policy, store the outcome
```

The tool talks to every other piece through one message format, so it never needs to know the original's language. Each piece runs as a separate long-running process that reads one JSON object per line on standard input and writes one per line on standard output. A long-running process avoids paying start-up cost on every input. A crash kills only that process. The tool records the crash as an incident, gives the input no verdict, and starts a fresh process. Replay of a finding always uses a fresh process.

## The message format

Values are tagged, so that each language decodes them the same way. Integers travel as decimal strings because JSON numbers lose precision past 2^53, allowing arbitrary-precision integers (such as Python `int`) to travel without loss.

```
{"int": "-9223372036854775809"}     {"bool": true}        {"none": null}
{"bytes": "789c4b4c"}               {"str": "héllo"}      {"float": "0x1.8p+1"}
{"list": [ ... ]}                   {"tuple": [ ... ]}    {"record": {"lo": ..., "hi": ...}}
```

Floats travel as exact hexadecimal so that no rounding happens in transit.

Each value has one encoding, so two values are equal exactly when their encodings are. The tool refuses anything else instead of guessing what was meant:

- An integer is `0`, or an optional minus sign and digits with no leading zero. A JSON number is refused.
- Bytes are lowercase hexadecimal, two digits per byte.
- A float is written `0x1.8p+1`, `-0x0p+0`, `inf`, `-inf`, or `nan`. Other exact spellings are read, such as Python's `0x1.8000000000000p+1`. A spelling that would need rounding is refused. There is one NaN: its sign and payload do not travel.
- A `str` holds Unicode scalar values. A Python string with a lone surrogate has to travel as `bytes`.
- A tagged value has exactly one tag, and a record names each field once.

Requests and answers exchanged between workers and `diffo-core`:

```
generator   -> {"op": "describe", "unit": "new"}
            <- {"restrictions": [{"id": "range_step_nonzero", "kind": "checked",
                                  "source": "Objects/rangeobject.c:validate_step", "quote": "..."}, ...], ...}
            -> {"op": "seeds", "unit": "new"}                         (fixed boundary values)
            -> {"op": "generate", "unit": "new", "seed": 17, "count": 500}
            <- {"samples": [{...}, ...]}
            -> {"op": "check", "unit": "new", "value": {...}}         (used while shrinking)
            <- {"holds": {"integer_bits": true, "range_step_nonzero": false}}

driver      -> {"op": "run", "theorem": "PyLean.RangeSlice.rangeNewLength_proven", "value": {...}}
            <- {"ok": {...}}  |  {"error": "ValueError: range() arg 3 must not be zero"}
            <- {"rejected": "setup"}  |  {"rejected": "budget"}  |  {"rejected": "precondition"}
               (the tool itself records crash and timeout)

Lean        -> {"op": "run", "theorem": "...", "value": {...}}
            <- {"ok": {...}}  |  {"error": "..."}  |  {"rejected": "type"}  |  {"rejected": "precondition"}
            -> {"op": "check_q", "theorem": "...", "value": {...}, "output": {"ok": {...}}}
            <- {"q": "holds"}  |  {"q": "fails"}  |  {"q": "unchecked", "why": "..."}

any worker  <- {"protocol_error": "..."}                              (it did not understand the request)
```

Key protocol details:

- A generator is asked about a unit by its short name, and draws a batch per request. One value per request cost a round trip per input for nothing.
- An error is `Name: message`. The message is part of the result and is compared.
- The driver's `rejected` says `setup`, `budget` or `precondition`. `setup` means the driver could not build the object the unit is about, for example a range with step zero when the unit is about indexing. There is then no call to observe, and the input goes in the table's "original rejects" cells. `budget` means a resource limit that we chose excluded the input. That says nothing about either side, and the input is left out of the table. `precondition` means the input breaks a documented precondition, for example one that the original enforces with a panic. The driver checks it with the original's own functions, the Lean side is not asked, and the input is left out of the table and counted as `driver_precondition`.
- `check_q` sends the original's whole answer, so that an error can be the result that Q is asked about.
- In fuzz mode the executor sends `{"op":"fuzz","unit":"…","data":"<hex>"}`; the generator maps the bytes to at most one tagged sample. `generate(seed, count)` is the separate batch interface for random mode.

An `ok` result can contain an integer, string, bool, none, or lists and tuples nested over those types. `list` and `tuple` are distinct; comparison preserves length, order and duplicates. The input codec also admits bytes, floats and records, which are not currently accepted as `ok` outputs.

A worker that crashes, hangs, sends two lines, or sends a line that is not one of these answers has not answered. The tool records an incident about the process, kills it, and starts a fresh one for the next request. An incident is never counted as a result of either side.

`rejected: "type"` means the port's input type cannot hold the value. `rejected: "precondition"` means the theorem's condition P fails. The Lean library provides the usual pattern for proof arguments: `if h : P x then f x h else rejected`. That only works when P is decidable. A theorem whose P is not decidable is reported as unchecked.

## Generators: Python and Hypothesis

The preferred AI-written frontend is a Python generator using Hypothesis. The Rust runner requires the JSONL protocol, **not** Hypothesis. `pyform-range` composes Hypothesis strategies; the `go-kraken-uvarint` and `heapsort` targets include hand-written generators. These examples do not establish support for every Hypothesis strategy.

A generator author can compose strategies such as `st.lists(st.integers())`, `st.one_of(...)`, and `@st.composite`. The generated object must be encodable as the unit's declared input; a custom Python object needs an explicit wire mapping. In random mode, draws must be reproducible from the seed. In fuzz mode, draw from the supplied mutation bytes, not unseeded `.example()` calls. `diffo_hypothesis.fuzz_one_input` uses the pinned Hypothesis byte provider; short buffers or failed budget filters may yield no sample. LibAFL owns mutation and corpus selection. The SDK's stock `Units` / `handle_request` row codec is specialized to the RangeSlice integer-record shape; a different shape can reuse the byte-draw helper with its own protocol encoder.

`diffo_hypothesis` supplies:

- `Restriction(id, kind, source, quote, holds)` for declaring input-domain restrictions;
- `Generator(strategy, restrictions)`: the strategy builds values from the input type alone, and the library applies the restrictions as filters;
- `violating(r)`: values that break only `r` and meet every other restriction, used by the check on `checked` labels;
- the process loop that answers `describe`, `generate`, `violate`, and `check`.

## Shrinking lives in the tool

Shrinking runs inside the trusted engine. The tool shrinks the tagged value itself, not the generator's bytes. It moves integers toward zero, shortens lists, strings, and byte strings, and drops record fields that have defaults. It keeps a smaller value only if it still meets the restrictions that were active, as reported by the generator's `check`, and still gives the same finding class: the verdict, the kind of answer on each side, the answer about Q, and the place where the results differ. It shrinks one input for each class, the smallest one seen, and only in random mode. Two causes in one class are separated by correcting one in a copy and running again. This shrinker knows nothing about the target's language and is tested independently.

## The comparison policy

Each target has a `compare.toml` specifying exact value and error comparison alongside the declared errors that the original program is documented to raise per unit:

```toml
[comparison]
values = "exact"
errors = "exact"

[declared_errors]
new = ["ValueError:"]
```

`diffo-core` rejects unknown keys in `compare.toml` so policies remain explicit. Adapter check 4 (a planted change in the Lean code must be detected) also guards against drivers or policies that equate distinct outcomes.

## Coverage-guided fuzzing

In `--mode fuzz`, `diffo-fuzz` builds on LibAFL:

- the fuzzer's input is a byte string, and the generator turns it into a value;
- the executor sends that value to both sides through the message format;
- on Linux, optional edge coverage on the Lean side comes from compiling the Lean adapter's C output with clang's coverage instrumentation into shared memory (`coverage_run` in `diffo.toml`);
- a differential feedback, after NEZHA, treats an input as new when it produces a new pair of (original's outcome kind, Lean's outcome kind);
- the seed list holds the boundary values where Lean's defaults often differ from other languages: negative and zero divisors, subtraction below zero, positions past the end of an array, and text outside ASCII.

## What a target directory looks like

```
targets/pyform-range/
  diffo.toml              # pinned commits, how to build each side, list of test units
  gen/range_args.py       # generator(s), built with diffo_hypothesis
  driver/driver.py        # original side; imports the original, answers "run"
  lean/DiffoAdapter.lean  # Lean side; answers "run" and "check_q"
  compare.toml            # comparison policy
  findings/               # written by diffo, one directory per finding
```

`diffo.toml` names each test unit:

```toml
[original]
repo   = "https://github.com/python/cpython"
commit = "5e58eaad7c58df58dfa8ea549c87996e01dd1077"
build  = "./configure --with-pydebug && make -j"
run    = ["vendor/cpython/python", "driver/driver.py"]

[lean]
repo   = "https://github.com/Broyojo/python-formalization"
commit = "6eaf6979bc96a9041346dcc8f6c982a5669c6ba0"
build  = "lake build diffo-adapter"
run    = ["lean/.lake/build/bin/diffo-adapter"]

[generators]
primary = ["uv", "run", "--frozen", "--no-sync", "python", "gen/range_args.py"]

[[unit]]
name    = "new"
theorem = "PyLean.RangeSlice.rangeNewLength_proven"
```

`run` is a command line, started in the target directory. A commit is a full hash, because a tag or a branch can move. Every generator serves every unit, and a unit's short name is what generators and the policy use.

## Findings on disk

Each finding is a directory under `findings/`:

```
findings/0007-rangeNewLength-spec_excludes_input/
  finding.json     # theorem, cell of the table, row of the part 2 table, the shrunk value,
                   # both raw answers, active documented and budget restrictions,
                   # the comparison rule used, tool version, commits
  repro.py         # a few lines in the original's language that reproduce the original's answer
  Repro.lean       # a few lines of Lean that reproduce the Lean answer
  Finding.lean     # the statement Lean checks, e.g. theorem spec_excludes_input : ¬ P x1 := by decide
```

`diffo replay <finding>` reruns both reproduction files in fresh processes and checks that `Finding.lean` still compiles.

## The command line

| Command | What it does |
|---|---|
| `diffo prepare --auto` | Discovers a supported pair, builds and qualifies workers, and publishes a reusable bundle (see [cli.md](cli.md)) |
| `diffo start` | Runs a fuzz campaign against a prepared bundle and prints the first observed discrepancy |
| `diffo check-adapter` | Runs the four adapter qualification checks (codec round-trip, determinism, cited examples, planted mutants) |
| `diffo check-driver examples --target DIR` | Checks citations and replays `adapter-fixtures.json` on the original driver. Needs the manifest and the original checkout, not a policy, generator, or Lean build. Missing or empty evidence cannot pass. |
| `diffo check-restrictions` | Tests each `checked` label by running the original on violating values; confirms each `documented` quote at its cited place |
| `diffo preflight --target DIR --unit NAME` | Reads one known-good `{"value":…, "expected":{"ok":…}}` fixture on stdin. Runs the generator's budget check and both workers; checks their classified results against the independent expected value before spending a batch budget. |
| `diffo run` | Random mode or fuzzing mode; writes outcomes and findings |
| `diffo submit` | Takes a value proposed by an agent and runs it through the same checks |
| `diffo replay` | Reruns a finding in fresh processes |
| `diffo report` | Counts per cell and per row; acceptance rate and coverage of the generator |
| `diffo check-input-types` | Compares a saved driver input type against the generator writer's independent type without executing either worker |

### How to supply adapter checks

Put cited examples in `adapter-fixtures.json`. Add uncited run inputs under `"probes"`, each with `unit`, `theorem` and `value`. Checks 2 and 4 run the probes after the cited examples. Check 1 echoes their values. Check 3 uses only the cited examples.

A target can also put `planted-errors.json` next to `diffo.toml`:

```json
{
  "required": 0.95,
  "errors": [
    {"name": "change the default", "file": "Model.lean", "find": "default := 0", "replace": "default := 1"}
  ]
}
```

Check 4 uses this list instead of the built-in rewrites of `DiffoAdapter.lean`. Each `file` is relative to the manifest's Lean directory. Check 4 skips a rewrite if `find` is absent, occurs more than once, or the rewrite does not build. It restores and verifies the source after each rewrite, then rebuilds the restored adapter. A worker failure counts as an undetected error. To pass, at least one error must count, and the share detected must meet `required`.

## Onboarding & harness authoring

See [docs/onboarding.md](onboarding.md) for the standardized two-path onboarding guide:
- **Standard target onboarding** (`targets/<name>/` + `diffo preflight` / `check-*` + `diffo run` / `report` / `replay`) for any project, language, or signature.
- **Automatic fast-path** (`diffo prepare --auto` + `diffo start`, detailed in [docs/cli.md](cli.md)) for projects matching one of the 8 built-in ABIs.

## Where we trust what

| We trust | Because |
|---|---|
| `diffo`, `diffo_hypothesis`, the `Diffo` Lean library | We write and test them |
| Lean's checking of `Finding.lean` | That is Lean's job |
| Running the original to decide which inputs are valid | The original program defines the ground-truth input domain |

| We do not trust | What limits the damage |
|---|---|
| Generators | They cannot cause a false finding; we watch the acceptance rate and coverage |
| Restriction labels | `check-restrictions` |
| Drivers and adapters | The adapter and driver checks; a person reads the reproduction script of every published finding |
| The comparison policy | Explicit declared-error policy; adapter check 4 |

## Repository layout

```
crates/diffo-core/        message format, processes, four-case table, comparison, shrinking, findings
crates/diffo-fuzz/        LibAFL integration
crates/diffo-cli/         the diffo command
py/diffo_hypothesis/      the generator library
lean/Diffo/               the Lean library
agents/                   auto-prepare discovery, build, and qualification scripts
targets/<name>/           one directory per target configuration
```
