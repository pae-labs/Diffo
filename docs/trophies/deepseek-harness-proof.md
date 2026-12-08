# What Diffo found in Catenaris-Labs/deepseek-harness-proof

**Date:** 2026-12-06

## TL;DR

[Catenaris-Labs/deepseek-harness-proof](https://github.com/Catenaris-Labs/deepseek-harness-proof) is a Lean model of the agent harness [deepseek-ai/deepseek-harness](https://github.com/deepseek-ai/deepseek-harness). Diffo ran 40 functions of the two sides on the same inputs. The other 34 agreed on every input. Six differed on 1,801 inputs. We reproduced all six without Diffo, on the unmodified original and the unmodified model. All six units are errors of the model, from five causes: `Model.childNotice` keeps a closing text that is empty where three tests of the original say otherwise, `AwaitWindow.submitLive` routes an idle steer into the wrong lane, `streamBuffer` and `committedCalls` both drop an unclosed streamed tool call when a stream finishes, `byteWindow` reports an offset past the end of a stream instead of clamping to the end, and `cards` keeps an old result when a call ID is declared again. Reported as [deepseek-harness-proof #3](https://github.com/Catenaris-Labs/deepseek-harness-proof/issues/3).

| # | Where | Function | Wrong inputs | Example | Original | Model |
|---|---|---|---|---|---|---|
| 1 | **Model** | `childNotice` | A child that completed with an empty closing text | closing text `""` | no closing text | one closing text, empty |
| 2 | **Model** | `AwaitWindow.submitLive` | A steering request for an idle agent | `steer`, not running | next-step lane | next-turn lane |
| 3 | **Model** | `streamBuffer`, `committedCalls` | A streamed tool call that never closes before the stream finishes | `("call-a", false)`, commit; `[("", false)]` | advertised / `[""]` | not advertised / `[]` |
| 4 | **Model** | `byteWindow` | A read that starts past the end of the stream | offset 1, earliest 0, stream empty | start 0 | start 1 |
| 5 | **Model** | `cards` | A later declaration of a call that already has a result | old `"Z"`, declare again | anchor kept, result cleared | anchor kept, result `"Z"` kept |

The model is at commit `621399ef0b5345a4d9bfe2eed049dadc9b2140be`, the head of `main` on 2026-12-06, built with Lean `v4.36.0`. The original is at commit `2e39e70496aa02986ca6a820c5d497e816b69d7e`, which the README of the model names.

## Why the model keeps the empty closing text

The original builds the notice that a parent receives when a child agent finishes. It keeps the text blocks of the child whose text is not empty (`packages/subagent/subagent/src/continuation-messages.ts:151-154`), and its comment says "nonempty closing text". With none left, it writes "It left no closing message." and no closing text.

```ts
const closingText = terminal.output.flatMap(block =>
  block.type === 'text' && block.text.length > 0 ? [block] : [],
)
```

The model keeps whatever value the child finished with (`lean/model/Model/Core.lean:151-154`).

```lean
def childNotice (session : SessionId) : ChildPhase → Option ChildNotice
  | .aborted => some ⟨session, "aborted", []⟩
  | .completed v => some ⟨session, "completed", [v]⟩
  | _ => none
```

Three tests of the original pin its behavior. `packages/subagent/subagent/tests/continuation-messages.spec.ts:59-66`, "reports no closing message", runs it with an empty output, with reasoning only, and with a text block whose text is empty. All three pass, and the whole file passes its 14 tests. The model fails the third case, and it is the input that the third check of Diffo reported on the side of the model.

## Why the other four causes are wrong in the model

Error 2: a steering request for an idle agent. The original puts every steering request in the next-step lane and wakes the agent (`packages/core/agent-loop/src/agent.ts:184-186`: `steer(input) { this.send(input, 'next-step', true) }`). Its tests agree: "steer() while idle becomes a woken prompt turn" and "starts idle steering synchronously and enters later steering at the next step" both pass. The model uses the next-step lane only while the agent is running (`lean/model/Model/AwaitWindow.lean:82-86`: `.submit p (steer && l.running)`), so an idle agent gets the request in the next-turn lane. Diffo found this on 134 inputs.

Error 3: a streamed tool call that never closes, in both `streamBuffer` and `committedCalls`. The original records an unclosed tool call in the message of the assistant when the stream finishes: `BlockAssembler` keeps a call that received a delta and no end (`packages/llm/llm/src/assembler.ts`), and its test "assembles tool-call with generated id fallback when no id provided" relies on that. All 22 tests of that file pass. Two definitions in the model encode the opposite assumption: `streamBuffer` buffers a proposal only when `complete` is `true` (`lean/model/Model/Protocols.lean:134`, 303 inputs), and `committedCalls` filters by `Prod.snd` under the comment "Complete proposals alone enter the durable batch when a stream finishes" (`lean/model/Model/Core.lean:104-105`, 644 inputs).

Error 4: a read that starts past the end of the stream. The original returns the text from the requested byte, or from the start of what it still holds, and reports the end of the stream as the next byte to read (`packages/subprocess/subprocess-local/src/output.ts`, `readFrom`). A direct call with offset 1 on an empty stream returns an empty text and start 0. The model returns `max offset earliest` (`lean/model/Model/Core.lean:78`), which is 1. Diffo found this on 473 inputs.

Error 5: a later declaration of a call that already has a result. The original replaces the card with a call that has started and keeps the first event as its anchor, so the prior result is cleared (`packages/client/ui-chat/src/client/conversation-nodes/tool.ts:322`). A direct call gives anchor 1 and no result. The model keeps the existing slot unchanged via `.or` (`lean/model/Model/Cards.lean:73`), so the result `"Z"` stays. Diffo found this on 103 inputs.

## What we do not count as an error

The other 34 units agreed on every input, 43,185 inputs in all. The 49 pairs marked for review and the 171 candidates left out are not differences. The third check of the harness fails on one fixture on the side of the model, and that fixture is error 1.

## What was tested

This model is the tenth of the 20 that the sampling protocol draws. An agent, `codex`, connected it in one session of four hours at most. It built the model, enumerated 2,799 definitions and sent 260 candidates to pairing. The pairing accepted 40, and all 40 got a unit.

One unit compares one call of a Lean function with the function of the original that it models. Each unit ran on 1,000 inputs that `generator.py` drew from the domains in `units.py`, and on the seeds of its domain. The seed was `2026120710`, and `kit/run.py models 1000 2026120710 8` ran the inputs on eight processes.

The clock ran from 04:24:40 to 05:55:18, which is 5,438 s, on a machine with 80 cores whose load was 10 to 30. Diffo classified 44,986 inputs. All 1,801 differences were present in the first complete comparison, at 05:52:06. That is 87 minutes after the clock began.

| Unit | Inputs | Different | Error |
|---|---:|---:|---:|
| `Model.committedCalls` | 1,023 | 644 | 3 |
| `Model.byteWindow` | 1,225 | 473 | 4 |
| `Model.streamBuffer` | 1,024 | 303 | 3 |
| `Model.childNotice` | 1,272 | 144 | 1 |
| `Model.AwaitWindow.submitLive` | 1,012 | 134 | 2 |
| `Model.cards` | 1,393 | 103 | 5 |

The harness passed the checks of the codec and of determinism. The original reproduced all 38 examples from the tests of the project, and the model 37. After the clock one error was planted in the model and the fourth check detected it.

## What the driver looks like

The original driver is a program in Node that loads the TypeScript modules of the original and answers one JSON request per line. The Lean driver is `Driver.lean`, which serves each unit, for example `fn "Model.childNotice" childNoticeView`, and builds the record of the child phase from the two arguments. These are the reduced input of the run and the two answers.

```
{"op":"run","theorem":"Model.childNotice","value":{"record":{"a0":{"str":""},"a1":{"tuple":[{"str":""}]}}}}
original: {"ok":{"tuple":[{"tuple":[{"str":""},{"tuple":[{"str":"completed"},{"list":[]}]}]}]}}
lean:     {"ok":{"tuple":[{"tuple":[{"str":""},{"tuple":[{"str":"completed"},{"list":[{"str":""}]}]}]}]}}
```

## Where the report stands

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 to 5 | All five errors across the six definitions | [deepseek-harness-proof #3](https://github.com/Catenaris-Labs/deepseek-harness-proof/issues/3) | 2026-12-07 | Awaiting maintainer feedback |

## Appendix: Reproduction

Everything below runs without Diffo. `M` is the checkout of the model at `621399e`, with `lean/model` built, `O` the checkout of the original at `2e39e70`, with its packages installed, and `S` the checkout of Diffo. The two scripts are under `experiments/sample/repro/10/`.

The model, on the six reduced inputs. The file is `experiments/sample/repro/10/repro-10.lean`. It stands outside the checkout, and its three setup functions are copied from `Driver.lean` of the run.

```lean
import Model
open Model

#eval (Model.childNotice ⟨"settled-child"⟩ (.completed "")).map fun n => (n.reason, n.values.map String.length)
#eval Model.byteWindow 1 0
#eval Model.committedCalls [("", false)]
```

```bash
cd "$M/lean/model" && lake env lean "$S/experiments/sample/repro/10/repro-10.lean"
```

It prints `some ("completed", [0])` and `some ("completed", [7])` for an empty and a nonempty closing text, `(some false, false)` and `(some true, false)` for the steering of an idle agent and of a running one, `([], [])` and `(["call-a"], ["call-a"])` for an unclosed and a closed call, `(1, false)` and `(0, false)` for the two reads, `[]` and `[""]` for an incomplete and a complete proposal, and `some (1, some "Z")` and `some (1, some "new")` for a card declared again and a card settled again.

The original, by its own tests.

```bash
cd "$O" && node_modules/.bin/vitest run packages/subagent/subagent/tests/continuation-messages.spec.ts
cd "$O" && node_modules/.bin/vitest run packages/llm/llm/tests/assembler.spec.ts
cd "$O" && node_modules/.bin/vitest run packages/core/agent-loop/tests/loop.spec.ts -t "idle steering"
cd "$O" && node_modules/.bin/vitest run packages/core/agent-loop/tests/agent.spec.ts -t "while idle"
```

The original, by direct calls. `experiments/sample/repro/10/orig.mjs` loads the modules of the original through `tsx`, as the driver of the run does, and calls `createSettlementMessage`, `OutputCollector.readFrom`, `BlockAssembler` and the conversation assembler with the reduced inputs.

```bash
node "$S/experiments/sample/repro/10/orig.mjs" "$O"
```

It prints the eight lines below. On four of them the model gives another answer: the empty closing text, the read past the end, the unclosed call and the card declared again.

```
childNotice "" completed [] | blocks: 2
childNotice "closing" completed ["closing"] | blocks: 3
byteWindow [ 0, 0, 1 ] start = 0 lossy = false
byteWindow [ 0, 0, 0 ] start = 0 lossy = false
committedCalls [ '', false ] [""]
committedCalls [ '', true ] [""]
cards [ 'Z', null ] anchor = 1 result = undefined
cards [ 'Z', 'new' ] anchor = 1 result = "new"
```

The run of Diffo, from the directory of the sample. The drivers are built by the commands in `experiments/sample/models/10/NOTES.md`.

```bash
cd experiments/sample
req='{"op":"run","theorem":"Model.childNotice","value":{"record":{"a0":{"str":""},"a1":{"tuple":[{"str":""}]}}}}'
(cd models/10 && printf '%s\n' "$req" | node original.mjs)
(cd models/10 && printf '%s\n' "$req" | .lake/build/bin/driver)
```
