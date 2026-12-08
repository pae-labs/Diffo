# What Diffo found in amanmprojects/go-mcts

**Date:** 2026-12-06

## TL;DR

[amanmprojects/go-mcts](https://github.com/amanmprojects/go-mcts) holds a browser Go game and MCTS engine in `go.html` and a Lean 4 formalization of its board rules (`lean/GoRules/`). Diffo ran all 9 accepted function pairs on the same inputs. Eight agreed on every input (9,513 inputs in all). One unit, `key`, differed on 453 of its 1,032 inputs, and we reproduced it without the generator and the classifier of Diffo, on the unmodified JavaScript and the unmodified Lean model. One error in the model explains all 453 differences: `allPoints` enumerates a board column by column where `go.html` stores and joins it row by row. Because each side uses `key` only to compare positions with its own past keys, the eight game-rule units (including ko and positional superko in `illegal`) are unaffected. Reported as [go-mcts #2](https://github.com/amanmprojects/go-mcts/issues/2).

| # | Where | Function | Wrong inputs | Example | JavaScript | Model |
|---|---|---|---|---|---|---|
| 1 | **Model** | `Go.key` (through `Go.allPoints`) | Every board that is not symmetric across its main diagonal (`b(x, y) ≠ b(y, x)` for some point) | 2×2 board with `(0,0)=1`, `(1,0)=2`, `(0,1)=0`, `(1,1)=0` | `"1200"` | `"1020"` |

Both sides are in the same repository at commit `b9acef73bb48216b46bd9defa704196a6cfd8871`. The JavaScript side is `go.html`, run on Node `v24.20.0`. The Lean side is `lean/GoRules/Board.lean`, built with Lean `v4.34.1`, the toolchain that `lean/lean-toolchain` names.

## Why the model emits the transposed key

In `go.html`, a board of width `N` is a flat array indexed row by row (`const idx = (x,y) => y*N+x;` at line 164), and `const key = b => b.join("");` (line 162) concatenates the entries in that row-major order: `(0,0), (1,0), …, (N-1,0), (0,1), …`.

In `lean/GoRules/Board.lean`, `allPoints` (lines 99-100) loops over `x` in the outer `flatMap` and `y` in the inner `map`, which enumerates column `x = 0` top-to-bottom before column `x = 1`:

```lean
def allPoints (n : Nat) : List (Point n) :=
  (List.finRange n).flatMap fun x =>
    (List.finRange n).map fun y => Point.mk x y
```

Line 191-193 then defines `key` over `allPoints` with a comment saying it matches `go.html`:

```lean
/-- `go.html` keys a position by joining its array (`key = b.join("")`).
    This is the same idea: the list of colours over `allPoints`. -/
def key (b : Board n) : List Color := (allPoints n).map b
```

On every symmetric board (`b(x, y) = b(y, x)` for all `x, y`), row-major and column-major orderings agree, which accounts for the 579 agreeing inputs of `key`. Whenever `b(x, y) ≠ b(y, x)` for at least one pair `(x, y)`, the two keys are transposes of each other and differ (453 inputs). Because transposition is still injective on boards, comparing two Lean keys for equality gives the same Boolean answer as comparing two JavaScript keys, so `illegal` (ko and superko) agrees on all 1,259 of its inputs.

## Why the proofs did not rule it out

The repository proves that `key` uniquely determines a board (`key_injective`, used to show that positional superko tracks exact board equality). Injectivity holds for any permutation of all `n × n` points, column-major and row-major alike, so the proof is true of the model's `key` while leaving its point order transposed relative to `go.html`. In the theorem audit, `key` is recorded as `unchecked` (453 inputs) because the board-size parameter `n` is implicit and the theorem conclusion states equality of board functions rather than calling `key` on a single concrete input.

## What we do not count as an error

No other differences occurred. The other eight connected units (`chain`, `touchesBlack`, `emptyRegion`, `labelOf`, `libertyCount`, `scoreOn`, `terr`, and `illegal`) agreed on all 9,513 inputs; 10,092 of the 10,545 inputs agreed in all. Six candidate pairs marked for review, eight rejected by the source check, and 22 definitions with no original counterpart (mostly example boards) are listed in `experiments/sample/models/13/NOTES.md`.

## What was tested

This model is the thirteenth of the 20 that the sampling protocol draws. An agent, `codex`, connected it in one session of four hours at most. It built `lean/GoRules`, enumerated 154 definitions, and sent 45 candidates to pairing. The pairing accepted 9, and all 9 got a unit.

Each unit ran on 1,000 inputs drawn by `generator.py` from `units.py`, plus boundary seeds (`key` sampled boards from 1×1 up to 19×19; region and move units sampled 1×1, 2×2, 3×3, and 9×9 corner positions). The seed was `2026120713`, and `kit/run.py models 1000 2026120713 8` ran the inputs on eight processes.

The clock ran from 06:58:19 to 07:14:04, which is 945 s, on a machine with 80 cores whose load was 12 to 60. Diffo classified 10,545 inputs with no timeouts or rejections. All 453 differences on `key` were present in the first check inside the clock, at 07:11:33 (13 minutes after the clock began).

| Unit | Inputs | Different |
|---|---:|---:|
| `key` | 1,032 | 453 |
| `illegal` | 1,259 | 0 |
| `chain`, `touchesBlack`, `emptyRegion`, `labelOf`, `libertyCount`, `scoreOn`, `terr` | 8,254 | 0 |

The harness passed the codec check (2,020 round trips per adapter), determinism (2,010 observations across three passes per adapter), and all 10 fixtures cited from the project's tests. After the clock, `plant` tried 9 candidate mutations and kept none (none changed an answer on the agreed probes), and the fourth check was skipped because the manifest had no `DiffoAdapter.lean` mutation target. Neither `go.html` nor `lean/` was modified (`model_changes = 0`).

## What the driver looks like

The original driver is `original.js`, a Node script that loads `go.html` in the same headless harness as the repository's tests and answers one JSON request per line. The Lean driver is `Driver.lean`, which constructs a `Board n` from `(width, rowMajorDigits)` by placing digit `y * n + x` at `Point.mk x y`, calls `Go.key`, and formats the returned `List Color` as a digit string. This is the reduced request and both answers:

```text
{"op":"run","theorem":"key","value":{"record":{"a0":{"tuple":[{"int":"2"},{"str":"120"}]}}}}
original: {"ok":{"str":"1200"}}
lean:     {"ok":{"str":"1020"}}
```

## Where the report stands

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 | `Go.allPoints` enumerates columns before rows, transposing `Go.key` | [go-mcts #2](https://github.com/amanmprojects/go-mcts/issues/2) | 2026-12-07 | Awaiting maintainer feedback |

## Appendix: Reproduction

The script sends the reduced input of `key` to the two drivers of the run, built by the commands in `experiments/sample/models/13/NOTES.md`, without the generator or the classifier of Diffo.

```bash
python3 experiments/sample/repro/13/drivers.py experiments/sample
```

Direct reproduction without Diffo or the drivers, on a checkout `M` at `b9acef73bb48216b46bd9defa704196a6cfd8871`:

```bash
node -e 'const N=2, idx=(x,y)=>y*N+x, key=b=>b.join(""); const b=[0,0,0,0]; b[idx(0,0)]=1; b[idx(1,0)]=2; console.log(key(b));'
cd "$M/lean" && lake env lean --stdin <<'EOF'
import GoRules.Board
def b : Go.Board 2 := fun p =>
  if p.x.val == 0 && p.y.val == 0 then .black
  else if p.x.val == 1 && p.y.val == 0 then .white
  else .empty
#eval String.join ((Go.key b).map fun | .empty => "0" | .black => "1" | .white => "2")
EOF
```

Node prints `1200` and Lean prints `"1020"`.
