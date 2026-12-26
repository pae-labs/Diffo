# What Diffo found in raft-lean-squad

**Date:** 2026-12-03

## TL;DR

[raft-lean-squad](https://github.com/dsyme/raft-lean-squad) contains the Rust library `raft`, which keeps a log identical on several machines, and a Lean model with proofs about it. Diffo ran 44 tests that call 90 definitions of the model and the Rust code of the same commit. It found five errors, all in the model. The most important one concerns a follower that repairs a wrong log: the model keeps old entries that Rust removes, so the safety proof that builds on this step does not cover such repairs. Three proved theorems are false about the Rust code. We reproduced all five with both sides unmodified, without using Diffo. The project already knew number 3. We reported the others on 2026-12-03 in three issues.

| # | Definition in the model | Wrong inputs | Example | Rust | Model |
|---|---|---|---|---|---|
| 1 | `applyAppendEntries` | New entries that conflict with the log, when the log goes on behind them | Log with terms 3, 4, 5; put term 6 at position 1 | only 6 | 6, 4, 5 |
| 2 | `Progress.resetState`, used by three state changes | Every change of state while the window is full | Full window, then `become_replicate` | not paused | paused |
| 3 | `compact` of `MemStorage` | The whole log is compacted | One entry, then `compact(2)` | first index 1, last index 0 | first index 2, last index 1 |
| 4 | `matchTerm`, and `findConflict` and `maybeAppend` through it | Term 0 at a position outside the log | Empty log, `match_term(5, 0)` | true | false |
| 5 | `limitSizeCount` | Lists that start with an entry of size 0 | Sizes 0 and 104, limit 50 | keeps 2 | keeps 1 |

Both sides are at commit `ab7a184fbdfe22ac3b894e92791fb9f324e2ccbc`. Lean files are in `formal-verification/lean/FVSquad`.

## Why the model keeps entries that Rust removes

In Raft a leader sends log entries to the other machines, the followers. If a follower already has another entry at one of these positions, its log is wrong from there on. Rust removes everything from the first conflict and adds the new entries. The model only writes the new entries and leaves the rest as it was:

```lean
-- ConcreteTransitions.lean:161, writeEntries
match listGet? entries offset with
| some e => some e
| none   => log i
```

The comment says that there is "no truncation beyond the new entries, matching Raft's semantics for non-conflicting entries". It does not say what happens for conflicting ones. The project's list of known differences, `CORRESPONDENCE.md`, mentions the missing truncation for another definition, `maybeAppend`, but not for this one.

## What this means for the proofs

The proof of safety describes a step of the protocol with `ValidAEStep` (`ConcreteProtocolStep.lean:152`). One of its conditions is that the follower's new log is exactly the result of `applyAppendEntries`. When Rust removes old entries behind the new ones, its new log is another one, so the real step is not a `ValidAEStep`. The theorems about such steps stay true, but they say nothing about the steps in which Raft repairs a log this way. Seven files use `ValidAEStep`. The more general definition `RaftReachable.step` does not have this restriction.

We proved this in Lean for one example. The follower has the terms 3, 4 and 5, and the leader has only term 6 and sends it. Then no new state makes the step a `ValidAEStep`. The condition that fails is `hcand_eq`: behind the point where the two logs meet, the follower's new log must equal the leader's log everywhere. The same condition leaves out another kind of step, a message with only a part of the entries that the follower is missing. Fixing error 1 does not change that. Both proofs are in `Excluded.lean`.

For error 2, both answers satisfy the `becomeReplicate` theorems in `Progress.lean`. PR1 sets the state to Replicate, PR4 and PR25 give the indices, PR8 clears the `paused` field, and PR19 gives well-formed indices. The `paused` field is not what `isPaused` reads in Replicate. PR12 says it reads `ins_full`, but it does not say whether a transition clears that flag. The tracker theorem PT8 only lifts PR19 to the tracker. We found no theorem that requires `resetState` to empty the window. For the named transition theorems the reason is "too weak": `Reasons.lean` checks that they allow both the recorded Rust answer and the model's answer.

Error 3 makes a proved theorem false about the Rust code. `MS4_compact_preserves_lastIndex` (`MemStorage.lean:180`) says that `compact` never changes the last index, for every position up to one past the end. Rust allows the same positions. For the last of them its last index falls back to the position of the last snapshot, from 1 to 0 in the example. This behaviour of Rust is surprising and may be an oversight, and `MemStorage` is meant for tests and examples. The theorem still says something else than the code. The project knows about this case: its [pull request #257](https://github.com/dsyme/raft-lean-squad/pull/257) calls it a "known divergence" and leaves it out of the Rust test. We found no mention of it in the files of the repository.

Error 5 makes a second theorem false about the Rust code. `limitSize_size_bound` (`LimitSize.lean:388`) says that the result has one entry or fits the limit, and Rust keeps two entries with 104 bytes for a limit of 50. It has no precondition.

Error 4 makes a third theorem false about the Rust code. `matchTerm_implies_log_has_term` (`RaftProtocol.lean:209`) says that a match means that the log has an entry with this term, and Rust finds a match for term 0 outside the log. Its hypothesis is the model's own `matchTerm`, which answers `false` at this input. A claim about the Rust code has to be about what Rust's `match_term` returns, also in the hypothesis (see the [problem definition](../method/problem-definition.md#why-does-the-precondition-need-the-answer)). It returns `true` and the log has no such entry, so the claim is false. A normal run reaches neither input, with term 0 outside the log or with an entry of size 0, because real entries have a term of at least 1 and a size above 0.

## Why the other four answers are wrong

2. Rust's `reset_state` empties the window of messages in flight. The model clears two other fields but not `ins_full`, its flag for a full window (`Progress.lean:74`). No operation of the model ever clears the flag, so the follower stays paused.
3. After the whole log is compacted, Rust has no entry left from which to read the position (`MemStorage.lean:102` keeps it).
4. Rust's `term` answers 0 outside the log, so term 0 matches there (`FindConflict.lean:54`). `CORRESPONDENCE.md` calls the two "semantically identical (both return `false` for out-of-range indices)". Real entries have a term of at least 1, so a normal run does not reach this.
5. The model always keeps the first entry of a list. Rust keeps every entry until the total size is above 0 (`LimitSize.lean:65`). An entry with only default values has size 0.

## Why the project's tests missed them

- Number 1: we found no test of the definition.
- Number 2: there are three test states, and none has a full window.
- Number 3: the Lean test contains the wrong answer: `#guard compact (mk 4 [5, 5]) 7 == mk 6 []` (`MemStorageCorrespondence.lean:97`). The Rust test that should have the same cases leaves this one out.
- Numbers 4 and 5: the tests have no term 0 outside the log and no entry of size 0.

We suspected all five while we read both sides to write the driver, and the first run showed them. Running found nothing that reading had not suggested.

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 | `applyAppendEntries` | [raft-lean-squad #262](https://github.com/dsyme/raft-lean-squad/issues/262) | 2026-12-03 | Awaiting maintainer feedback; fix offered in [raft-lean-squad pull request #265](https://github.com/dsyme/raft-lean-squad/pull/265) on 2026-12-25 |
| 2 | `Progress.resetState` | [raft-lean-squad #263](https://github.com/dsyme/raft-lean-squad/issues/263) | 2026-12-03 | Awaiting maintainer feedback; fix offered in [raft-lean-squad pull request #266](https://github.com/dsyme/raft-lean-squad/pull/266) on 2026-12-25 |
| 4, 5 | `matchTerm` and `limitSize` | [raft-lean-squad #264](https://github.com/dsyme/raft-lean-squad/issues/264) | 2026-12-03 | Awaiting maintainer feedback |
| 3 | `compact` | [pull request #257](https://github.com/dsyme/raft-lean-squad/pull/257), not by us | no need | Known before |

The issues for errors 1 and 2 suggest a fix. With each fix alone (`fix-262.diff`, `fix-263.diff`) and with both together the whole Lean project builds cleanly with zero `sorry`. Error 1 needs `[DecidableEq E]` in the statements of seven theorems, and no proof script had to change. For errors 4 and 5 the issue suggests writing down the limits.

## How to fix

| # | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 | `FVSquad/ConcreteTransitions.lean:161` (`writeEntries`, `applyAppendEntries`) and `:248..393`, `FVSquad/ElectionReachability.lean:396` | Add `[DecidableEq E]` and, for indices past `startIdx + entries.length`, return `none` whenever any entry in `entries` differs from `log (startIdx + k)` (`fix-262.diff`). | Rust's `RaftLog::append` finds the first conflicting index and truncates the suffix behind the new entries while keeping entries beyond a non-conflicting prefix. | `lake build` in `formal-verification/lean` from a clean checkout (all 79 modules build, 0 `sorry`), `repro/03/run.sh` against Rust `raft`, and the 100,299-input `applyAppendEntries` run (0 differences). | `ValidAEStep`'s `hcand_eq` still excludes partial-suffix steps (`Excluded.lean`); Rust workspace `cargo test` was not needed as no Rust file changed. |
| 2 | `FVSquad/Progress.lean:74` (`Progress.resetState`) | Clear `ins_full := false` alongside `paused := false` and `pending_snapshot := 0` (`fix-263.diff`). | Rust's `Progress::reset_state` calls `self.ins.reset()`, emptying the inflight window so `is_paused()` becomes `false` on `become_replicate`. | `lake build` in `formal-verification/lean` from a clean checkout (79 modules, 0 `sorry`), `repro/03/run.sh`, and the 100,001-input `progress` run (0 differences). | Stronger transition theorems stating `resetState` clears `ins_full` could also be added. |
| 3 | `FVSquad/MemStorage.lean:102, 180` (`compact`, `MS4_compact_preserves_lastIndex`) | No patch saved (already tracked by upstream [PR #257](https://github.com/dsyme/raft-lean-squad/pull/257)): either restrict `MS4_compact_preserves_lastIndex` to `compactIdx ≤ lastIndex s` and document the full-compaction case in `CORRESPONDENCE.md`, or reset the offset when all entries are compacted. | Rust's `MemStorageCore::compact` drains all entries when `compact_index == last_index + 1`, leaving `last_index()` equal to the snapshot index. | Reproduced without Diffo in `repro/03/run.sh` (case D). | Upstream design choice between narrowing the theorem and changing `MemStorage` / `#guard` tests. |
| 4 | `FVSquad/FindConflict.lean:54` (`matchTerm`) and `FVSquad/RaftProtocol.lean:209` (`matchTerm_implies_log_has_term`) | No patch saved: either add `term ≠ 0` to `matchTerm_implies_log_has_term` and `CORRESPONDENCE.md`, or change `matchTerm` to compare `(log idx).getD 0 == term`. | Rust's `RaftLog::term` returns `Ok(0)` out of bounds, so `match_term(idx, 0)` returns `true` outside the log. | Prototype model change checked on the `matchTerm`, `findConflict`, and `maybeAppend` runs; not saved as a patch because real Raft entries have `term ≥ 1`. | Maintainer decision in [#264](https://github.com/dsyme/raft-lean-squad/issues/264) on documenting `term ≥ 1` vs changing `matchTerm`. |
| 5 | `FVSquad/LimitSize.lean:65, 388` (`limitSizeCount`, `limitSize_size_bound`) | No patch saved: either require `size e > 0` on `limitSize_size_bound` and document it in `CORRESPONDENCE.md`, or keep taking entries while the running total is `0`. | Rust's `limit_size` always takes index 0 and continues taking entries while `size == 0` before checking the byte limit. | Prototype model change checked on the 100,060-input `limitSize` run (0 differences); not saved as a patch because serialized Raft entries have positive size. | Maintainer decision in [#264](https://github.com/dsyme/raft-lean-squad/issues/264) on adding the `size e > 0` hypothesis vs changing `limitSizeCount`. |

## What we do not count as an error

`processVoteRequest` gives a vote to a request with an older term, and Rust does not (9,491 of 100,001 inputs). The comment on the definition says that "message filtering" is left out, and Rust ignores such requests in that filter. The Rust test for this definition calls a copy of the model written in Rust, not the real code.

These differences are documented by the project, and we left the inputs out: an empty set of voters, voters that are in both halves of a joint configuration, adding to a full window, limits of 0, and numbers without an upper bound. For `maybeAppend`, where the missing truncation is documented, we compared only positions up to the last new entry.

## What was tested

Ten of the 44 tests run a sequence of operations on one object, such as the window, the progress of a follower, the unstable part of the log or the storage, and compare what can be seen after every step. The others are single calls on a generated log, configuration or table of votes. Most positions and terms are drawn near those of the generated log, because purely random ones rarely fit. `units.py` has the details, and the shared settings apply.

The recorded run used seed 31: 4,407,065 inputs in 206 seconds on 14 processes. 36 tests agree on every input that was compared.

114,920 of the inputs break a documented precondition, in `restore`, `maybePersistSnap`, `applyAppendEntries`, `maybeAppend` and `commitTo`: one that `raft` enforces with a panic or an assertion, or, in `applyAppendEntries`, the model's own requirement that the previous index lies in the log. They are counted separately and excluded from comparison. The recorded run did not separate them: both drivers answered with the same error, so 114,621 counted as agreement. In the other 299, all in `maybeAppend` with term 0, only Rust saw the precondition broken, because its `match_term` accepts term 0 where the model's does not (error 4), and they counted as differences. We repeated the run with seed 31 on 2026-12-05 and separated them. Every other input gave the same answers as in the recorded run.

| Test | Inputs | Different | First | Error |
|---|---:|---:|---:|---|
| `applyAppendEntries` | 100,299 | 5,726 | 303rd | 1 |
| `progress` | 100,001 | 19,842 | 3rd | 2 |
| `memStorage` | 100,050 | 17,491 | 51st | 3 |
| `matchTerm` | 100,150 | 2,343 | 6th | 4 |
| `findConflict` | 100,288 | 771 | 2nd | 4 |
| `maybeAppend` | 100,400 | 2,681 | 1st | 4 (in 1,788 of them Rust stops) |
| `limitSize` | 100,060 | 648 | 85th | 5 |

We also changed the definitions in a copy of the model. All differences in the table were then gone, except for the 1,788 inputs where Rust stops.

## What the driver looks like

Both sides build the same log from the first argument, apply the entries and print the terms at positions 0 to 60.

```rust
// p/03/rust/src/main.rs
let r = l.maybe_append(idx, term, ca, &e);
if name != "maybeAppend" { return Ok(view(&l, 60)) }
```

```lean
-- p/03/Driver.lean, applyAE
ok (view (applyAppendEntries Nat l.term ⟨9, 2, idx, (l.term idx).getD 0, ts, ca⟩) 60)
```

In this exchange the log has the terms 2 and 3, and an entry with term 1 arrives for position 1. The answers are shortened: both go on with zeros, which stand for "no entry".

```text
request:  {"op":"run","theorem":"applyAppendEntries","value":{"record":{"a0":{"tuple":[{"int":"0"},{"int":"2"},{"list":[{"int":"2"}]},{"int":"7"},{"list":[{"int":"3"}]},{"list":[]}]},"a1":{"int":"2"},"a2":{"int":"1"},"a3":{"int":"0"},"a4":{"int":"2"},"a5":{"list":[{"int":"1"}]},"a6":{"int":"0"}}}
Rust:     {"ok":{"list":[{"int":"0"},{"int":"1"},{"int":"0"},{"int":"0"}, ...
Lean:     {"ok":{"list":[{"int":"0"},{"int":"1"},{"int":"3"},{"int":"0"}, ...
```

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 03 && sh build.sh 03
sh repro/03/run.sh                      # without Diffo; writes rust-output.txt and lean-output.txt
(cd p/03 && lake env lean ../../repro/03/Excluded.lean)   # the two steps that ValidAEStep leaves out
python3 kit/run.py p/03 100000 31 14    # the recorded run
```

In the two output files, A is error 2, B is error 4, C is error 1, D is error 3 and F is error 5. E is the vote that we do not count.

The proof for error 2 uses the saved `progress` case with ID 32. From the directory containing `out-31-100000`, this prints its input and both answers:

```sh
zcat out-31-100000/progress/primary/progress.jsonl.gz | head -n 32 | tail -n 1 | jq -c '{id,value,original,lean}'
```

From the repository root, run the proofs against the unmodified model:

```sh
sh lean/check-finding.sh experiments/lean-models/p/03 experiments/lean-models/repro/03/Reasons.lean
```

## Second pass (2026-12-05)

A second pass tested the three pairs that the pairing review found missing — the configuration constructor, the empty configuration and the joint voter union — in new units with the new seed 57 (never 31). The units went into the existing harnesses (`Driver.lean`, `rust/src/main.rs`, `units.py`); each ran with 100,000 random inputs on top of the boundary samples. All three agree on every input; rows are in `units-secondpass.tsv`.

| Unit | Pair | Inputs | Differences |
|---|---|---:|---:|
| `mkConfiguration` | `tracker::Configuration::new` | 100,048 | 0 |
| `emptyConfiguration` | `Configuration::default` | 100,012 | 0 |
| `allVoters` | `joint::Configuration::ids` | 100,021 | 0 |

A note on the harness: the `tracker` module of the raft crate is private, so `Configuration::new` cannot be called from outside. The `mkConfiguration` unit reads the configuration that `apply_conf` builds from the same lists, with voters non-empty and disjoint from the learners as `Configuration::new` documents, and compares membership in the resulting sets and the `auto_leave` flag; the `emptyConfiguration` unit reads the configuration of a fresh tracker, which is `Configuration::default`; `allVoters` builds the joint configuration with `enter_joint` and reads `ids()`, comparing membership after sorting and removing duplicates, not order.
