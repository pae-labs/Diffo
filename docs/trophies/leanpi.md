# What Diffo found in Beneficial-AI-Foundation/LeanPi

**Date:** 2026-12-07

## TL;DR

[Beneficial-AI-Foundation/LeanPi](https://github.com/Beneficial-AI-Foundation/LeanPi) is a Lean model and reimplementation of the Pi coding agent (`@earendil-works/pi-coding-agent`). Diffo ran 75 functions of the two sides on the same inputs. Thirty-seven agreed on every input. The other 38 differed on 17,753 inputs. We reproduced all 38 without the generator and the classifier of Diffo, on the unmodified original and the unmodified model. Thirty-three units (15,865 inputs) are errors of the model, from 29 causes (four causes affect two units each and 25 affect one unit), and one unit (`OAuth.accountId`, 127 inputs) is an error of the original (`@earendil-works/pi-coding-agent` 1.5.2 decodes Base64URL JWT payloads with `atob` in Latin-1 instead of UTF-8 per RFC 7519). Of the remaining four differing units, `Tui.themeNames` (208 inputs) is a documented locale-collation difference, and three units (1,553 inputs — `Tui.styled`, `PackageSource.validPart`, and `Rpc.Runtime.stats`) come from our harness and are not counted as errors. The 29 model errors were reported as [LeanPi #33](https://github.com/Beneficial-AI-Foundation/LeanPi/issues/33), and the 1 original error in Pi was reported as [pi #12912](https://github.com/earendil-works/pi/issues/12912).

| # | Where | Function | Wrong inputs | Example | Pi 1.5.2 | Model |
|---|---|---|---|---|---|---|
| 1 | **Model** | `Interactive.remember` | No model selected on the live session | `none`, `none`, `""`, `"low"` | `[]` | one `model_change` entry |
| 2 | **Model** | `Interactive.fallbackModel` | Providers whose catalog default differs from the fixed table | `"openai"`, `"a"` | `"openai-responses"`, 272k/128k | `"openai-completions"`, 128k/16k |
| 3 | **Model** | `Interactive.Model.cost` | Token counts where floating-point rounding differs in the last bit | 10,000 rates, 10,000,000 usage | `…bfcd` (hex bits) | `…bfce` (hex bits) |
| 4 | **Model** | `Tui.loadThemes` | Theme color conversion and invalid-theme diagnostics | `["{}"]`, `"text"` | `expected an object with a "colors" map.` | `/name: expected a string` |
| 5 | **Model** | `Interactive.contextSize` | Projected assistant messages with multi-byte text | one message `"🇺🇸"` | `1` | `2` |
| 6 | **Model** | `Session.parse` | Empty session text | `""` | `[]` | throws `Empty session` |
| 7 | **Model** | `Rpc.Runtime.abort` | Inactive run (`rt.cancelled` and `rt.retryAborted` set unconditionally) | inactive run, no retry | `cancelled = false`, `retryAborted = false` | `cancelled = true`, `retryAborted = true` |
| 8 | **Model** | `Guard.checkGate`, `Guard.authorizeCall` | Tool call that is both aborted and unknown, or aborted before guards | `known = false`, `abortedBefore = true` | `"Tool read not found"` | `"Operation aborted"` |
| 9 | **Model** | `Interactive.resolveSession` | Empty session path or ID | `[]`, `""` | `none` | throws `Specify a session path or ID` |
| 10 | **Model** | `Tui.blockText` | Text blocks containing `'\r'` | `[(0, "\r")]` | `""` | `"\r"` |
| 11 | **Model** | `Skills.format` | Any non-empty visible skill list | one skill, reader `"read"` | starts with `"\n\nThe following…"` | starts with `"The following…"` |
| 12 | **Model** | `Prompt.sections` | System prompts with hidden tools, documentation or custom sections | `none`, `none`, `[]` | includes documentation and custom sections | tools, skills and `SYSTEM.md` only |
| 13 | **Model** | `Tui.Renderer.wrap` | Text with `'\r'`, wide characters at narrow widths, or open SGR codes | width `1`, `"\r"` | `["", ""]` | `["\r"]` |
| 14 | **Model** | `Tui.Renderer.clip` | Text clipped to width where ANSI reset or tab width matters | width `1`, `"\t"` | `"\x1b[0m"` | `"\t"` |
| 15 | **Model** | `Session.branch` | Unknown entry ID | `some "entry-0"` on empty session | `Entry entry-0 not found` | `Unknown session entry` |
| 16 | **Model** | `Rpc.Runtime.preflight` | Missing API key for the provider | `false` | multi-line `/login` instructions | `No API key found for "fixture".` |
| 17 | **Model** | `AgentPrint.arguments` | `--session` without a value and CLI flag defaults | `["--session"]` | accepted | throws `Unknown or incomplete option --session` |
| 18 | **Model** | `Interactive.compactionSettings` | Model override with `enabled = false` | override disables compaction | `enabled = true` | `enabled = false` |
| 19 | **Model** | `PackageSource.parse` | Empty source, leading space on a local path, or `https://git:…` | `""` | `("local", "")` | throws `Invalid empty package source` |
| 20 | **Model** | `Tools.read` | Negative line offsets | `""`, `none`, `some (-3)` | `4 more lines… offset=-2` | `1 more lines… offset=1` |
| 21 | **Model** | `Transcript.closePending` | Open tool call at the end of a transcript | one unclosed tool call `"b"` | keeps the message | `[]` |
| 22 | **Model** | `Templates.arguments` | Command text containing U+00A0 | `"\u00a0"` | `[]` | `#["\u00a0"]` |
| 23 | **Model** | `Tui.Renderer.charWidth`, `Tui.Renderer.width` | Text containing a tab | `"\t"` | `3` | `0` |
| 24 | **Model** | `Tui.appearanceTheme` | `"day/night"` setting with empty sides (`"/"`) | `"/"` | `undefined` (unset) | `""` |
| 25 | **Model** | `Tools.resolvePath`, `Resources.resolve` | Paths containing Unicode spaces such as U+00A0 | `"/"`, `"\u00a0"` | `"/ "` and `"/"` | `"/\u00a0"` |
| 26 | **Original** | `OAuth.accountId` vs `getAccountId` | JWT payload with non-ASCII UTF-8 bytes | claim `"été"` | `"Ã©tÃ©"` (`atob` Latin-1) | `"été"` (UTF-8, RFC 7519) |
| 27 | **Model** | `Session.latest` | Two sessions with equal modification times | two sessions at `0` | `"fixture-0.jsonl"` | `"fixture-1.jsonl"` |
| 28 | **Model** | `BashExecutionMessage.contextText` | Truncated bash output with an empty full-output path | truncated, path `some ""` | omits truncation footer | appends `[Output truncated. Full output: ]` |
| 29 | **Model** | `Session.projected` | Compaction or summary entry at the leaf | one entry, leaf `0` | `[]` | one projected entry |
| 30 | **Model** | `Settings.agentDir`, `Auth.agentDir` | `PI_CODING_AGENT_DIR` set to `"~/"` | `some "~/"` | `"/home/<user>"` | `"/home/<user>/"` |
| — | documented | `Tui.themeNames` | Non-ASCII theme names | `"é"`, `"light"`, `"night"` | `"é"` before `"light"` | `"é"` after `"night"` |
| — | harness | `Tui.styled`, `PackageSource.validPart`, `Rpc.Runtime.stats` | Incomplete 1-key `Theme` fixture, segment helper grain, JSON `10000` vs `10000.0` | see below | — | — |

The model is at commit `090999bd6842bf7acc7b0f5003e247248798f6ae`, built with Lean `v4.35.0`, the toolchain that the repository names. The original is the published npm package `@earendil-works/pi-coding-agent` version `1.5.2` (tarball SHA-1 `26300ab187a9b5a6db0efc8dd4d41a6c6bfcd610`), run on Node `v24.20.0`.

## Why the model (and one function of Pi) differ

LeanPi rewrites the TypeScript agent in Lean and calls itself a formal specification of Pi. Across the 29 model causes, the model simplifies edge cases, error paths, string handling, and order of checks that Pi implements directly; on one cause (`OAuth.accountId`), Pi 1.5.2 is the wrong side.

Four model causes affect two tested units each:

- **Error 8 (`Guard.checkGate` and `Guard.authorizeCall`, `LeanPi/Guard.lean:49-78`).** `checkGate` checks `abortedBefore` before `!known`, and `authorizeCall` skips running extension `tool_call` guards when `abortedBefore` is true. Pi's `prepareToolCall` looks up the tool first (reporting `"Tool read not found"` when unknown), runs extension guards, and checks the abort signal afterwards.
- **Error 23 (`Tui.Renderer.charWidth` and `Tui.Renderer.width`, `LeanPi/Tui/Renderer.lean:20-23, 83-84`).** `charWidth` returns `0` for every control code below `32`, including `'\t'`, and `width` sums cell widths from `charWidth`. Pi's `graphemeWidth` and `visibleWidth` give `'\t'` width `3`.
- **Error 25 (`Tools.resolvePath` in `LeanPi/Tools/Files.lean:20` and `Resources.resolve` in `LeanPi/Resources.lean:26`).** Pi normalizes Unicode space characters such as U+00A0 to ASCII spaces before resolving or trimming paths (`resolveToCwd` and `DefaultPackageManager.resolvePathFromBase`). Neither Lean resolver normalizes Unicode spaces.
- **Error 30 (`Settings.agentDir` in `LeanPi/Settings.lean:8-16` and `Auth.agentDir` in `LeanPi/Auth.lean:20-28`).** Both functions expand `"~/"` with `home / (dir.drop 2).toString`, which evaluates `home / ""` and appends a trailing slash, where Node's path join returns `home` without a trailing slash.

Representative causes among the 25 single-unit model errors and the 1 original error:

- **Refusals on empty or edge inputs (errors 6, 9, 17, 19).** `Session.parse` (`LeanPi/Session.lean:92`), `Interactive.resolveSession` (`LeanPi/InteractiveProvider.lean:46`), and `PackageSource.parse` (`LeanPi/PackageSource.lean:110`) reject `""`, where Pi's `parseSessionEntries`, `resolveSessionPath`, and `DefaultPackageManager.parseSource` return `[]`, `none`, and `("local", "")`. `AgentPrint.arguments` (`LeanPi/AgentPrint.lean:34`) rejects a trailing `--session` without a value where Pi's `parseArgs` accepts it.
- **Defaults, overrides, and session state (errors 1, 2, 7, 18, 21, 27, 29).** `Interactive.remember` (`LeanPi/InteractiveProvider.lean:28`) records a `model_change` entry even when the selected model is `none`. `Interactive.fallbackModel` (`LeanPi/InteractiveModels.lean:21`) uses its own provider table (`"openai-completions"`, 128,000 / 16,384) instead of inheriting defaults from the provider catalog (`"openai-responses"`, 272,000 / 128,000). `Interactive.compactionSettings` (`LeanPi/InteractiveCompaction.lean:44`) applies model overrides to `enabled`, whereas Pi applies model overrides only to token limits. `Transcript.closePending` (`LeanPi/Transcript.lean:74`) drops an open tool-call message that Pi's `transformMessages` keeps.
- **Terminal rendering and text formatting (errors 10, 11, 12, 13, 14, 22, 28).** `Tui.blockText` (`LeanPi/Tui/View.lean:72`) and `Tui.Renderer.wrap` (`LeanPi/Tui/Renderer.lean:98`) keep `'\r'` instead of stripping `/\r/g` or splitting lines on `/\r\n|\r|\n/`. `Tui.Renderer.clip` (`LeanPi/Tui/Renderer.lean:126`) takes `(wrap columns text)[0]!` instead of truncating to width with an ANSI reset (`truncateToWidth`). `Skills.format` (`LeanPi/Skills.lean:49`) omits the leading `"\n\n"` separator of `formatSkillsForPrompt`. `Templates.arguments` (`LeanPi/Templates.lean:55`) splits only on ASCII spaces, keeping U+00A0 as an argument.
- **Numeric rounding, encoding, and diagnostics (errors 3, 4, 5, 15, 16, 20, 24, and original error 26).** `Interactive.Model.cost` (`LeanPi/InteractiveModels.lean:239`) and `Tui.loadThemes` (`LeanPi/Tui/Theme.lean:208`) round in the last bit or RGB unit differently from JavaScript, and errors 4, 15, and 16 return shorter refusal texts than Pi. On **error 26** (`OAuth.accountId` in `LeanPi/OAuth.lean:66-71` vs `getAccountId` in Pi 1.5.2), Pi decodes the Base64URL JWT payload via JavaScript `atob` (Latin-1), turning UTF-8 `"été"` into `"Ã©tÃ©"`, whereas LeanPi decodes UTF-8 in accordance with RFC 7519 §2.

## Why the proofs did not rule them out

LeanPi holds 1,297 theorems, and none of them rules out these differences. In the theorem audit, 30 of the 33 erroneous model units (14,760 differing inputs) sit on definitions that no theorem in the repository mentions. The other three model units (1,105 inputs — `Guard.checkGate`, `PackageSource.parse`, and `Transcript.closePending`) have theorems whose arguments are not fixed by the tested call or that wrap IO actions the audit tool cannot evaluate, such as `checkGate_ok` (`LeanPi/Guard.lean:58`), which states when `checkGate` returns `.ok ()` and says nothing about which error wins when two checks fail at once.

## What we do not count as an error

Four differing units (1,761 inputs) are not counted as errors:

- **`Tui.themeNames` (`LeanPi/Tui/Theme.lean:222`, 208 differing inputs, `documented`):** Pi sorts theme names after `"system"` with JavaScript locale collation (`localeCompare`), while LeanPi sorts by Unicode code point.
- **`Tui.styled` vs `Theme.fg` (1,279 inputs, `harness`):** `original.mjs:545` constructed `new pi.Theme({ [key]: color }, {}, "truecolor")` with a single-entry map, causing `Theme`'s constructor to throw on missing theme tokens (`scrollbarTrack` / `muted`) before calling `theme.fg` (LeanPi validates complete themes in `parseTheme`, not `Tui.styled`).
- **`PackageSource.validPart` vs `!hasUnsafeGitInstallPart` (239 inputs, `harness`):** Pi's `hasUnsafeGitInstallPart` checks only for unsafe characters on segments already filtered to be non-empty, whereas `LeanPi.PackageSource.validPart` (`LeanPi/PackageSource.lean:27`) checks both non-emptiness and safety.
- **`Rpc.Runtime.stats` vs `AgentSession.getSessionStats` (35 inputs, `harness`):** JSON does not distinguish `10000` and `10000.0`, and the difference came from `Driver.lean:117` calling `(Json.num value).getInt?` on `toJson (10000.0 : Float)` (whose positive decimal exponent sends it to the float wire tag) while `original.mjs:399` checked `Number.isSafeInteger(10000)`.

Thirty-seven connected units agreed on all of their inputs; 69,414 inputs agreed across the 75 units. Twenty-five of the 100 chosen pairs were left out of the driver because they require live provider network calls, an interactive terminal, macOS `CoreFoundation` / `chmod -N`, or missing `libyaml` C headers on Linux (`experiments/sample/models/06/NOTES.md` lists all 25).

## What was tested

This model is the sixth of the 20 that the sampling protocol draws. An agent, `codex`, connected it in one session of four hours at most (an earlier run counted for nothing because the copy of the original had lost its `dist/` directory). It built the 59 Lean modules that do not depend on the macOS or `libyaml` C shims, enumerated 4,409 definitions, and sent 371 candidates to pairing. The pairing accepted 135, a seeded shuffle chose 100, and the agent wrote harnesses for 75.

Each unit ran on 1,000 inputs that `generator.py` drew from the domains in `units.py`, plus the boundary seeds of its domain (empty strings, carriage returns, tabs, Unicode spaces, combining marks, ANSI escapes, and boundary offsets). The seed was `2026120706`, and `kit/run.py models 1000 2026120706 8` ran the inputs on eight processes.

The clock ran from 04:44:19 to 07:14:13, which is 8,994 s, on a machine with 80 cores whose load was 10 to 80. Diffo classified 87,167 inputs without an adapter incident. Differences appeared in the first check inside the clock, at 06:41:36 (117 minutes after the clock began, after 3,038 s of pairing).

| Unit | Original | Inputs | Different | Error |
|---|---|---:|---:|---|
| `Interactive.remember` | `AgentSession._recordSelection` | 1,394 | 1,380 | 1 |
| `Tui.styled` | `Theme.fg` | 1,279 | 1,279 | not counted (`harness`) |
| `Interactive.fallbackModel` | `buildFallbackModel` | 1,063 | 1,063 | 2 |
| `Interactive.Model.cost` | `calculateCost` | 1,393 | 1,042 | 3 |
| `Tui.loadThemes` | `DefaultResourceLoader.loadThemes` | 1,052 | 823 | 4 |
| `Interactive.contextSize` | `estimateProjectedContextTokens` | 1,299 | 795 | 5 |
| `Session.parse` | `parseSessionEntries` | 1,011 | 778 | 6 |
| `Rpc.Runtime.abort` | `AgentSession.abort` | 1,004 | 763 | 7 |
| `Guard.authorizeCall` | `prepareToolCall` | 1,176 | 744 | 8 |
| `Interactive.resolveSession` | `resolveSessionPath` | 1,060 | 729 | 9 |
| `Tui.blockText` | `getTextOutput` | 1,027 | 678 | 10 |
| `Skills.format` | `formatSkillsForPrompt` | 1,081 | 677 | 11 |
| `Prompt.sections` | `buildSystemPromptSections` | 1,372 | 663 | 12 |
| `Tui.Renderer.wrap` | `wrapTextWithAnsi` | 1,092 | 636 | 13 |
| `Tui.Renderer.clip` | `truncateToWidth` | 1,092 | 607 | 14 |
| `Session.branch` | `SessionManager.branch` | 1,135 | 605 | 15 |
| `Rpc.Runtime.preflight` | `AgentSession._preparePrompt` | 1,002 | 512 | 16 |
| `AgentPrint.arguments` | `parseArgs` | 1,027 | 495 | 17 |
| `Guard.checkGate` | `prepareToolCall` | 1,176 | 481 | 8 |
| `Interactive.compactionSettings` | `SettingsManager.getCompactionSettings` | 1,081 | 411 | 18 |
| `PackageSource.parse` | `DefaultPackageManager.parseSource` | 1,027 | 341 | 19 |
| `Tools.read` | `createReadToolDefinition.execute` | 1,356 | 287 | 20 |
| `Transcript.closePending` | `transformMessages` | 1,135 | 283 | 21 |
| `Templates.arguments` | `parseCommandArgs` | 1,019 | 281 | 22 |
| `PackageSource.validPart` | `hasUnsafeGitInstallPart` | 1,024 | 239 | not counted (`harness`) |
| `Tui.themeNames` | `getAvailableThemes` | 1,006 | 208 | documented |
| `Tui.Renderer.width` | `visibleWidth` | 1,023 | 165 | 23 |
| `Tui.appearanceTheme` | `resolveThemeSetting` | 1,309 | 164 | 24 |
| `Tools.resolvePath` | `resolveToCwd` | 1,096 | 143 | 25 |
| `OAuth.accountId` | `getAccountId` | 1,012 | 127 | 26 (original) |
| `Resources.resolve` | `DefaultPackageManager.resolvePathFromBase` | 1,096 | 73 | 25 |
| `Session.latest` | `findMostRecentSession` | 1,012 | 68 | 27 |
| `Tui.Renderer.charWidth` | `graphemeWidth` | 1,015 | 57 | 23 |
| `BashExecutionMessage.contextText` | `bashExecutionToText` | 1,400 | 57 | 28 |
| `Rpc.Runtime.stats` | `AgentSession.getSessionStats` | 1,015 | 35 | not counted (`harness`) |
| `Session.projected` | `buildSessionProjection` | 1,135 | 34 | 29 |
| `Settings.agentDir` | `getAgentDir` | 1,025 | 15 | 30 |
| `Auth.agentDir` | `getAgentDir` | 1,025 | 15 | 30 |

The harness passed the codec check (2,010 round trips per adapter) and determinism (2,000 observations across three passes per adapter). The third check was skipped because the published npm tarball omits the upstream test suite. After the clock, 40 mutations were proposed and tried, three changed an answer (`keep`, `Queues.drain`, and `take`), and the fourth check detected all 3 of 3. Neither the original nor the model had any modified file (`model_changes = 0`).

## What the driver looks like

The original driver is `original.mjs`, a Node program that loads the JavaScript bundle of `@earendil-works/pi-coding-agent` 1.5.2 (reaching unexported helpers through Node's `inspector` module) and answers one JSON request per line. The Lean driver is `Driver.lean`, linked by `link-driver.py` from Lake's generated C together with LeanPi's terminal-width C helper, bypassing the unused macOS `CoreFoundation` and `libyaml` shims. Floating-point costs are encoded as exact 64-bit IEEE-754 hexadecimal strings. This is the reduced request for `LeanPi.Session.parse` and both answers:

```text
{"op":"run","theorem":"LeanPi.Session.parse","value":{"record":{"a0":{"str":""}}}}
original: {"ok":{"list":[]}}
lean:     {"error":"SessionParseError: Empty session"}
```

## Where the report stands

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 to 25, 27 to 30 | The 29 errors in the Lean model across 33 units | [LeanPi #33](https://github.com/Beneficial-AI-Foundation/LeanPi/issues/33) | 2026-12-07 | Awaiting maintainer feedback |
| 26 | Base64URL UTF-8 JWT decoding in `decodeJwt` (`getAccountId`) and `extractAccountId` in Pi | [pi #12912](https://github.com/earendil-works/pi/issues/12912) | 2026-12-08 | Awaiting maintainer feedback |

On `earendil-works/pi` `main` (`67ebaa9`, `@earendil-works/pi-ai` `1.8.0`), both `decodeJwt` (`packages/ai/src/auth/oauth/openai-codex.ts:99-109`, called by `getAccountId` at line 311) and `extractAccountId` (`packages/ai/src/api/openai-codex-responses.ts:1647-1658`) still call raw `atob(...)` on the Base64URL JWT payload. Per `earendil-works/pi/CONTRIBUTING.md`, issues from new contributors are auto-closed with label `untriaged` by a bot and reviewed daily by maintainers (`lgtmi` / `lgtm`).

## Appendix: Reproduction

The script sends the reduced input of every difference to the two drivers of the run, built by the commands in `experiments/sample/models/06/NOTES.md`, without the generator or the classifier of Diffo. Pass unit names to run a subset.

```bash
python3 experiments/sample/repro/06/drivers.py experiments/sample
python3 experiments/sample/repro/06/drivers.py experiments/sample LeanPi.Session.parse LeanPi.Guard.checkGate
```

Direct one-line reproduction against both unmodified sides through the drivers:

```bash
cd experiments/sample/models/06
req='{"op":"run","theorem":"LeanPi.Session.parse","value":{"record":{"a0":{"str":""}}}}'
printf '%s\n' "$req" | node original.mjs
printf '%s\n' "$req" | ./.lake/build/bin/driver
```
