# What Diffo found in scidonia/leanin

**Date:** 2026-12-06

## TL;DR

[scidonia/leanin](https://github.com/scidonia/leanin) holds a runtime for tasks written in Lean, with a pool of worker threads, and an abstract model of that runtime in the same repository. Diffo ran 32 functions of the two sides on the same inputs. The 29 others agreed on every input. Three differed on 1,427 inputs. We reproduced the three without the generator and the classifier of Diffo, by sending the reduced input of each to the two drivers of the run. One is counted as an error on this page: after a stop, the model parks a worker that the runtime does not park, and the document of the project says that a worker parks only when no stop is in course. The other two are differences that the project documents, so they are not counted. Reported as [leanin #66](https://github.com/scidonia/leanin/issues/66).

| # | Where | Function | Wrong inputs | Example | Runtime | Model |
|---|---|---|---|---|---|---|
| 1 | **Model** | `Multi.park` | A park after a stop, with nothing left to take | stopping, every queue empty | no park | one parked worker |
| 2 | documented | `Multi.flushLocal` against `Executor.takeOrdinaryReport` | Every input of the unit | empty slot, empty shared list | poll count 0 | poll count 3 |
| 3 | documented | `Multi.takeLocal` against `Pool.takeReport` | A take from the ring while the allowance for the slot is spent | ring `[2]`, slot `2`, polls 3 | slot cleared, poll count 0 | slot `2` kept, poll count 3 |

Both sides are in the same repository, at commit `a4a58bfea00fe28e54c572797389cbf5e54dfc12`, the head of `main` on 2026-12-06, built with Lean `v4.35.0`, the toolchain that the repository names.

## Why the model parks after a stop

The runtime records a park inside one locked section, and it leaves that section without parking when a stop is in course, when the shared list holds an item, or when the lane of the worker is ready (`LeanIn/Sched/Executor.lean:665-677`).

```lean
if st.stopping ∨ st.items.size ≠ 0 ∨ (st.pinnedReady[idx]?).getD false then
  return true
```

The document of the project states the same rule for the runtime. `docs/interface.md:127` reads: "`park i`: only from `i`'s own empty queue *and* an empty inject, and only when `stopping` is false". The model has the first two conditions and not the third (`LeanIn/Model/Multi.lean:527-533`).

```lean
@[expose] def Multi.park (m : Multi α cap) (i : Nat) : Option (Multi α cap) :=
  match m.workers[i]? with
  | none => none
  | some p =>
    if p.inFlight = 0 ∧ (m.pinned[i]?).getD [] = [] ∧ m.inject.items = [] ∧ m.parkedAt i = false then
      some { m with parked := setAt m.parked i true }
    else none
```

The model knows whether a stop is in course, since `Multi.stop` sets `stopping`. The 185 inputs that differ all have `stopping` set, the queue of the worker empty, its lane empty and the shared list empty. Where `stopping` is set and the worker still holds a task in its queue, the two sides agree, on 35 inputs, because both refuse to park then. Where `stopping` is not set, all 537 inputs agree.

## Why the other two are not counted

The runtime takes a decision in one locked section of the pool, and that decision does more than take. It also refreshes the allowance for the slot, unless the slot was the one served, and with the allowance spent and the slot occupied it clears the slot into the shared list. The repository proves both facts about its runtime (`LeanIn/Sched/Pool.lean:353-369`, `takeReport_lifoPolls` and `takeReport_flushes_when_spent`).

The model keeps these effects in separate steps: `Multi.flushLocal` clears the slot, `Multi.tick` refreshes the allowance, and `Multi.takeLocal` takes. The document of the project says how they correspond. `docs/interface.md:488` maps "`Multi.takeLocal` / `Multi.tick`" to "`Sched.Pool.takeReport` (the decision, with the allowance's refresh folded in)", and line 486 maps `Multi.flushLocal` to "the take's flush arm".

So the harness compared one step of the model with a decision of the runtime that folds two or three steps in. The difference is the one the document describes, so it is listed apart as a difference that the project documents.

## What we do not count as an error

The two differences above. The five pairs that need a socket, which the sandbox of the agent refused, are not differences either. The other 29 units agreed on every input; 31,649 inputs agreed in all.

## What was tested

This model is the third of the 20 that the sampling protocol draws. An agent, `codex`, connected it in one session of four hours at most. It built the model, enumerated 405 definitions and sent 73 candidates to pairing. The pairing accepted 37, a fixed order chose 37, and the agent wrote harnesses for 32.

One unit compares one call of a Lean function of the model with the function of the runtime that it models. Each unit ran on 1,000 inputs that `generator.py` drew from the domains in `units.py`, and on the seeds of its domain. The seed was `2026120703`, and `kit/run.py models 1000 2026120703 8` ran the inputs on eight processes.

The clock ran from 03:03:49 to 03:31:26, which is 1,658 s, on a machine with 80 cores whose load was 234 to 265, because other work was running. Diffo classified 33,076 inputs. All 1,427 differences were present in the first complete comparison, at 03:30:11. That is 26 minutes after the clock began.

| Unit | Inputs | Different |
|---|---:|---:|
| `multi_flush_local` | 1,072 | 1,072 |
| `multi_park` | 1,068 | 185 |
| `multi_take_local` | 1,012 | 170 |

The harness passed the four checks: the codec, determinism, the four examples from the tests of the project, and the fourth check, which detected 2 errors of 2 planted after the clock.

## What the driver looks like

The original driver is a Lean executable that links the runtime of the repository and reads one JSON request per line. It reaches the private `Executor.takeOrdinaryReport` with `import all LeanIn.Sched.Executor`. The Lean driver is `Driver.lean`, which calls the model, for example `fn "multi_park" multiPark`, where `multiPark` is `((modelExec input).park worker).map Multi.parkedCount`. This is the reduced input of the run and the two answers. The last field of the first argument is `stopping`.

```
{"op":"run","theorem":"multi_park","value":{"record":{"a0":{"tuple":[{"tuple":[{"tuple":[{"list":[]},{"none":null},{"list":[]}]},{"tuple":[{"list":[{"int":"0"}]},{"tuple":[{"int":"0"}]},{"list":[{"int":"0"}]}]},{"list":[]},{"int":"1"},{"bool":true}]},"a1":{"int":"0"}}}}
original: {"ok":{"none":null}}
lean:     {"ok":{"tuple":[{"int":"1"}]}}
```

## Where the report stands

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 | `Multi.park` parks a worker after a stop | [leanin #66](https://github.com/scidonia/leanin/issues/66) | 2026-12-07 | Fixed. Confirmed by a maintainer on 2026-12-08 ("Real model bug") and queued as roadmap item M2. The maintainer closed the issue on 2026-12-09 with the fix [`52c1521`](https://github.com/scidonia/leanin/commit/52c152117edda049ceec54807093834011212e69) ("model: refuse park transitions while stopping") on the branch `dag/leanin-remaining`, which reached `main` on 2026-12-10 in [leanin pull request #97](https://github.com/scidonia/leanin/pull/97) and in the release v0.10.0 on the same day |

## Appendix: Reproduction

The script sends the reduced input of each difference to the two drivers of the run, which are built by the commands in `experiments/sample/models/03/NOTES.md`. It prints both answers and whether each is the answer of the run.

```bash
python3 experiments/sample/repro/03/drivers.py experiments/sample
```

For `multi_park` the two answers are `{"ok":{"none":null}}` on the runtime and `{"ok":{"tuple":[{"int":"1"}]}}` on the model. For the other two the poll count, the third field of the pool, is 0 on the runtime and 3 on the model; on `multi_take_local` the slot, the second field, is `none` on the runtime and `2` on the model.
