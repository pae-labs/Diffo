# What Diffo found in yaojunhe123/FN

**Date:** 2026-12-06

## TL;DR

[yaojunhe123/FN](https://github.com/yaojunhe123/FN) holds a C++20 kernel (`shared_kernel/`, with checked 128-bit arithmetic, Q64.64 intervals, Elias gamma coding, and an AST virtual machine) and Lean 4 formalizations of that kernel in the same repository. Diffo ran 56 functions of the two sides on the same inputs. Thirty-eight agreed on every input. Eighteen differed on 2,556 inputs, and we reproduced all 18 without the generator and the classifier of Diffo, on the unmodified C++ code and the unmodified Lean model. Four errors in the Lean virtual machine explain the 794 differences on three units where both sides answer: despite its comment claiming to match the C++ machine, the model counts loop ticks differently, skips the initial variant check on zero-trip `while` loops, checks fuel before node-index bounds, and clamps out-of-range tuple and projection operands instead of trapping. The other 1,762 differences, on 15 units, lie outside preconditions that the C++ code enforces (`__int128` overflow and the 62-bit Elias gamma prefix cap) and are not counted as errors. Reported as [FN #1](https://github.com/yaojunhe123/FN/issues/1).

| # | Where | Function | Wrong inputs | Example | C++ VM | Model |
|---|---|---|---|---|---|---|
| 1 | **Model** | `runForLoop`, `runWhileLoop`, `evalNode` | Non-empty `for` or `while` loops | `for` `0..1`, fuel `8` | `Ok`, `7` ticks | `Ok`, `8` ticks (`TrapFuel` near fuel limit) |
| 2 | **Model** | `runWhileLoop` | Zero-trip `while` loop (`cond = 0`) with a negative variant | `var = -1`, `cond = 0`, fuel `6` | `TrapVariant` | `Ok`, value `-1`, `6` ticks |
| 3 | **Model** | `evalNode` | Out-of-range node index when remaining fuel is `0` | invalid `nodeIdx`, fuel `0` | `TrapInvalid` | `TrapFuel` |
| 4 | **Model** | `evalNode` | `Tuple` with arity `1` or out of `[1, 4]`, and `Proj` with index `≥ arity` | `Proj` index `16` on scalar | `TrapInvalid` | `Ok`, projects clamped lane `3` |

Both sides are in the same repository at commit `4c47509ca7894c5503e9530065daf2ea0fcab3d0`, the head screened for the sample. The C++ side is `shared_kernel/include/fn_shared/`, compiled with a C++20 compiler. The Lean side is `exp1/FN_Experiment/constitution/` and `exp2/FN_Phys_Experiment/constitution/`, built with Lean `v4.36.0`, the toolchain that the README of the repository names.

## Why the two virtual machines disagree

Line 257 of `exp1/FN_Experiment/constitution/primitive_semantics.lean` describes `evalNode` as:

```lean
-- Complete 11-AST + 12-ALU structurally recursive machine evaluator matching C++ CheckedInt128 VM
```

Four differences in `primitive_semantics.lean` make `runForLoop`, `runWhileLoop`, and `evalNode` diverge from `eval_node` in `shared_kernel/include/fn_shared/unified_ast_vm.hpp`:

1. **Extra ticks on loop iterations (`primitive_semantics.lean:220-256` vs `unified_ast_vm.hpp:1135, 1272-1326`).** In C++, `eval_node` increments `ctx.ticks` only when entering an AST node (`if (++ctx.ticks > ctx.opts.fuel) return ExecStatus::TrapFuel;` at line 1135); `ForRange` and `WhileLoop` do not charge an extra tick for the loop header of each iteration, and `WhileLoop` evaluates the variant once before the loop and once after each body step (`prev_v = cur_v`). In Lean, `runForLoop` (line 223) and `runWhileLoop` (line 236) add `let t0 := ticks + 1` on every iteration, and `runWhileLoop` evaluates `varIdx` twice per iteration (`varBefore` at line 243 and `varAfter` at line 251). On a two-iteration `for` loop (`0..1`), C++ counts 7 ticks and Lean counts 8; near the fuel bound, C++ returns `Ok` and Lean returns `TrapFuel` (329 inputs on `runForLoop`, 15 on `runWhileLoop`, and 51 on `evalNode`).
2. **Skipped variant check on zero-trip `while` loops (`primitive_semantics.lean:238-246` vs `unified_ast_vm.hpp:1301-1310`).** In C++, `AstOp::WhileLoop` evaluates the variant `n.ch[3]` before entering the `while` loop and traps immediately if `prev_v.lanes[0] < 0` (`TrapVariant`, line 1304), even when the loop condition `n.ch[0]` is `0`. In Lean, `runWhileLoop` evaluates `condIdx` first (line 238) and returns `.ok (vstate, t1)` when `vcond.lane0 = 0` (line 240) without evaluating or checking the variant (200 inputs where C++ returns `TrapVariant` and Lean returns `Ok`, plus 69 inputs where fuel runs out between the two orders).
3. **Fuel check before node-index bounds check (`primitive_semantics.lean:261-267` vs `unified_ast_vm.hpp:1134-1135`).** C++ checks `if (nid < 0 || static_cast<size_t>(nid) >= ctx.prog.nodes.size()) return ExecStatus::TrapInvalid;` (line 1134) before incrementing and checking `ctx.ticks > ctx.opts.fuel` (line 1135). Lean checks `depth = 0` and `if budget ≤ ticks then .error .trapFuel` (lines 261-263) before `match getNode? prog.nodes nodeIdx` (line 266), returning `TrapFuel` instead of `TrapInvalid` on 124 inputs of `evalNode`.
4. **Clamping instead of `TrapInvalid` on `Tuple` and `Proj` (`primitive_semantics.lean:286-301` vs `unified_ast_vm.hpp:1190-1214`).** For `AstOp::Tuple`, C++ accepts arities `1..4` (`if (ar < 1u || ar > 4u) return ExecStatus::TrapInvalid;`) and evaluates `ar` children; Lean clamps `let k := clampRange nd.aux 2 4`, evaluating a second child even when `nd.aux = 1` (5 inputs of `evalNode`). For `AstOp::Proj`, C++ checks `if (n.subop >= t.arity) return ExecStatus::TrapInvalid;` (line 1213); Lean clamps `let comp := if nd.aux ≤ 3 then nd.aux else 3` without checking `t.arity` (1 input of `evalNode`).

## Why the proofs did not rule them out

The constitutional files prove fuel termination and determinism of the Lean evaluator (such as `fuel_zero_traps` at `primitive_semantics.lean:359`), which hold of the Lean definitions as written. In the theorem audit, all three erroneous units (794 inputs) could not be judged automatically because the theorems quantify over machine states whose conclusions do not call the tested entry points in a single-call form with a wire reader. None of those theorems compares Lean tick counts or trap priority against C++.

## What we do not count as an error

Fifteen units differed on 1,762 inputs where the C++ kernel refuses an out-of-range input with an explicit check and the Lean model computes over unbounded `Int` or `Nat`:

- **Checked 128-bit and Q64.64 arithmetic (9 units, 1,597 inputs):** `FNPhysConstitutional.mulOutward` (471), `subOutward` (266), `addOutward` (255), `shr64Ceil` (219), `shr64Floor` (191), `evalIntervalAst` (147), `evalExactAst` (46), `FNConstitutional.ediv` (1), and `emod` (1). C++ returns `std::nullopt` when `__int128` overflows (`carriers_and_wide256.hpp:90-106`, such as `kI128Min / -1`), while Lean evaluates unbounded `Int`.
- **Elias gamma prefix cap (6 units, 165 inputs):** `decodeGammaCountZeros` (28 each) and `decodeNat0` (27 each) in `FNKraftCodec`, `FNTriDomainKraftCodec`, and `FNPhysKraftCodec`. C++ throws `std::runtime_error("Corrupt Elias gamma prefix")` when leading zeros exceed 62 (`complete_kraft_codec.hpp:76`), while Lean decodes arbitrary `Nat`.

These 1,762 inputs lie outside preconditions enforced by the C++ implementation and are recorded as documented differences rather than errors. Thirty-eight other connected units agreed on every input; 59,769 inputs agreed in all.

## What was tested

This model is the eleventh of the 20 that the sampling protocol draws. An agent, `codex`, connected it in one session of four hours at most. Because the repository ships standalone Lean files without a Lakefile, the harness built 10 constitutional and referee modules (45 of the 48 Lean files in the checkout compile on their own; three quarantined fixture certificates omit imports). Enumeration listed 1,193 definitions and sent 185 candidates to pairing. The pairing accepted 56, and all 56 got a unit.

Each unit ran on 1,000 inputs drawn by `generator.py` from `units.py`, plus boundary seeds around 64-bit, Q64.64, and 128-bit limits, gamma prefix lengths around 62, and small AST programs. The seed was `2026120711`, and `kit/run.py models 1000 2026120711 8` ran the inputs on eight processes.

The clock ran from 06:52:13 to 07:32:04, which is 2,391 s, on a machine with 80 cores whose load was 11 to 86. Diffo classified 62,325 inputs. All 2,556 differences were present in the check at 07:30:48, 39 minutes after the clock began.

| Unit | Inputs | Different | Errors |
|---|---:|---:|---|
| `FNConstitutional.runForLoop` | 1,054 | 329 | 1 |
| `FNConstitutional.runWhileLoop` | 1,050 | 284 | 1, 2 |
| `FNConstitutional.evalNode` | 1,148 | 181 | 1, 3, 4 |
| 15 arithmetic and gamma-codec units | 16,668 | 1,762 | not counted (precondition) |

The harness passed all four checks: codec (2,014 round trips per adapter), determinism (2,004 observations across three passes per adapter), the 4 fixtures from the upstream bitwise regression tests, and the fourth check after the clock, which kept 2 planted errors out of 35 tried (`Value.scalar` and `bitAnd128`) and detected 2 of 2. Neither the C++ sources nor the Lean sources were modified.

## What the driver looks like

The C++ driver links the headers in `shared_kernel/include/fn_shared/` directly and answers one JSON request per line. The Lean driver is `Driver.lean`, which serves all 56 units over `DiffoWire.lean`. On `FNConstitutional.runForLoop`, the five arguments are `lo`, `hi`, initial accumulator, body increment, and fuel budget; the answer pairs the execution status with the final `(Value, ticks)` tuple:

```text
{"op":"run","theorem":"FNConstitutional.runForLoop","value":{"record":{"a0":{"int":"0"},"a1":{"int":"1"},"a2":{"int":"0"},"a3":{"int":"0"},"a4":{"int":"8"}}}}
original: {"ok":{"tuple":[{"str":"Ok"},{"tuple":[{"tuple":[{"tuple":[{"int":"1"},{"int":"0"},{"int":"0"},{"int":"0"},{"int":"0"}]},{"int":"7"}]}]}]}}
lean:     {"ok":{"tuple":[{"str":"Ok"},{"tuple":[{"tuple":[{"tuple":[{"int":"1"},{"int":"0"},{"int":"0"},{"int":"0"},{"int":"0"}]},{"int":"8"}]}]}]}}
```

## Where the report stands

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 to 4 | All four virtual-machine errors across the three units | [FN #1](https://github.com/yaojunhe123/FN/issues/1) | 2026-12-07 | Awaiting maintainer feedback |

## Appendix: Reproduction

The script sends the reduced input of each difference to the two drivers of the run, built by the commands in `experiments/sample/models/11/NOTES.md`, without the generator or the classifier of Diffo.

```bash
python3 experiments/sample/repro/11/drivers.py experiments/sample
```

Direct one-line reproduction against both unmodified sides through the built drivers:

```bash
cd experiments/sample/models/11
req='{"op":"run","theorem":"FNConstitutional.runForLoop","value":{"record":{"a0":{"int":"0"},"a1":{"int":"1"},"a2":{"int":"0"},"a3":{"int":"0"},"a4":{"int":"8"}}}}'
printf '%s\n' "$req" | ./target/original-driver
printf '%s\n' "$req" | ./.lake/build/bin/driver
```
