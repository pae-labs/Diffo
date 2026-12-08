# Diffo Wire Protocol & Target Templates

All workers communicate with `diffo` over line-delimited JSON (JSONL): read one
JSON object per line from `stdin`, write one JSON object per line to `stdout`,
and **flush after every line**. All worker commands execute with `targets/<name>/`
as their working directory.

## 1. Tagged-JSON Value Encoding

| Type | Wire format | Rules |
|---|---|---|
| Integer | `{"int": "-42"}` | Base-10 string, no leading zeros except `"0"` |
| Bool | `{"bool": true}` | JSON boolean |
| None / Unit | `{"none": null}` | JSON `null` |
| Bytes | `{"bytes": "789c4b4c"}` | Lowercase hex, even length |
| String | `{"str": "hello"}` | UTF-8 string |
| Float | `{"float": "0x1.8p+1"}` | Exact hex float, or `"inf"`, `"-inf"`, `"nan"` |
| List | `{"list": [...]}` | Array of tagged values |
| Tuple | `{"tuple": [...]}` | Fixed-arity array of tagged values |
| Record | `{"record": {"k": <tagged>}}` | Object mapping field names to tagged values |

## 2. Configuration Files

### `diffo.toml`
Strictly parsed (unknown top-level tables are rejected; extra keys inside
`[original]` and `[lean]` are preserved as build metadata). `commit` must be a
full 40-character Git hash.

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
# Optional (Linux fuzz mode with Lean edge coverage):
# coverage_run = ["./lean-adapter-cov"]

[generators]
primary = ["uv", "run", "--frozen", "--no-sync", "python", "-B", "generator.py"]

[[unit]]
name = "myFunc"
theorem = "Model.myFunc_spec"
```

### `compare.toml`
```toml
[comparison]
values = "exact"
errors = "exact"

[declared_errors]
myFunc = []
```

### `preflight.json`
```json
{
  "value": {"list": [{"int": "3"}, {"int": "-1"}]},
  "expected": {"ok": {"list": [{"int": "-1"}, {"int": "3"}]}}
}
```

## 3. Worker Protocols

### Original Driver (`[original].run`)
Requests:
```json
{"op": "echo", "value": <tagged>}
{"op": "run", "theorem": "Model.myFunc_spec", "value": <tagged>}
```
Responses (pick one):
```json
{"ok": <tagged>}
{"error": "ErrorType: message"}
{"rejected": "setup"}
{"rejected": "budget"}
{"rejected": "precondition"}
{"protocol_error": "..."}
```

### Lean Adapter (`[lean].run`)
Requests:
```json
{"op": "echo", "value": <tagged>}
{"op": "run", "theorem": "Model.myFunc_spec", "value": <tagged>}
{"op": "check_q", "theorem": "Model.myFunc_spec", "value": <tagged>, "output": {"ok": <tagged>}}
```
Responses for `run`:
```json
{"ok": <tagged>}
{"error": "..."}
{"rejected": "type"}
{"rejected": "precondition"}
```
Responses for `check_q`:
```json
{"q": "holds"}
{"q": "fails"}
{"q": "unchecked", "why": "..."}
```
Note: Targets on Lean 4.35.0 can import `Diffo` from `lean/Diffo.lean` directly;
targets on other Lean toolchains can embed a minimal codec or wrap a compiled
Lean binary with a thin Python driver (see `targets/heapsort/worker.py`).

### Input Generator (`[generators].<name>`)
Requests & responses:
```json
// 1. Declare active restrictions
{"op": "describe", "unit": "myFunc"}
-> {"restrictions": [{"id": "size_limit", "kind": "budget", "source": "generator.py"}]}

// 2. Deterministic boundary seeds
{"op": "seeds", "unit": "myFunc"}
-> {"samples": [<tagged>, ...]}

// 3. Random mode batch draw (must be deterministic for a given seed)
{"op": "generate", "unit": "myFunc", "seed": 17, "count": 500}
-> {"samples": [<tagged>, ...]}

// 4. Fuzz mode byte-to-sample draw (used with --mode fuzz)
{"op": "fuzz", "unit": "myFunc", "data": "<lowercase-hex-bytes>"}
-> {"sample": <tagged>}   // or {"sample": null}

// 5. Restriction check (used during shrinking & preflight)
{"op": "check", "unit": "myFunc", "value": <tagged>}
-> {"holds": {"size_limit": true}}

// 6. Optional: violating samples (used by diffo check-restrictions)
{"op": "violate", "unit": "myFunc", "restriction": "size_limit"}
-> {"samples": [<tagged>, ...]}
```

## 4. Minimal Python + Hypothesis Generator Template

```python
import json
import random
import sys
from diffo_hypothesis import fuzz_one_input
from hypothesis import strategies as st
from hypothesis.control import BuildContext
from hypothesis.internal.conjecture.data import ConjectureData

UNIT = "myFunc"
LIMIT = 32
RESTRICTION = "bounded_int_list"
STRATEGY = st.lists(st.integers(-(1 << 63), (1 << 63) - 1), max_size=LIMIT)
SEEDS = ([], [0], [-1, 1], [1, 0])

def encode(xs):
    return {"list": [{"int": str(x)} for x in xs]}

def in_budget(val):
    return (
        isinstance(val, dict)
        and val.keys() == {"list"}
        and isinstance(val["list"], list)
        and len(val["list"]) <= LIMIT
    )

def draw(rng):
    data = ConjectureData(random=rng)
    with BuildContext(data, wrapped_test=draw):
        value = data.draw(STRATEGY)
    data.freeze()
    return value

def dispatch(req):
    if req.get("unit") != UNIT:
        raise ValueError("unknown unit")
    op = req.get("op")
    if op == "describe":
        return {"restrictions": [{"id": RESTRICTION, "kind": "budget", "source": "generator.py"}]}
    if op == "seeds":
        return {"samples": [encode(s) for s in SEEDS]}
    if op == "generate":
        rng = random.Random(req["seed"])
        return {"samples": [encode(draw(rng)) for _ in range(req["count"])]}
    if op == "fuzz":
        val = fuzz_one_input(STRATEGY, bytes.fromhex(req["data"]))
        return {"sample": None if val is None else encode(val)}
    if op == "check":
        return {"holds": {RESTRICTION: in_budget(req["value"])}}
    if op == "violate":
        return {"samples": [encode([0] * (LIMIT + 1))]}
    raise ValueError(f"unknown op: {op}")

if __name__ == "__main__":
    for line in sys.stdin:
        try:
            resp = dispatch(json.loads(line))
        except Exception as exc:
            resp = {"protocol_error": str(exc)}
        print(json.dumps(resp, separators=(",", ":")), flush=True)
```
