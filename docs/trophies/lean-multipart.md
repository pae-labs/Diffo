# What Diffo found in lean-multipart

**Date:** 2026-12-03

## TL;DR

[lean-multipart](https://github.com/NitheeshWorks/lean-multipart) rewrites the Python library python-multipart, which reads uploaded forms and files, in Lean. Diffo ran 19 functions and call sequences on both sides and found one small error, in the model. `OctetStreamParser` reports a piece of data that is empty, where Python reports nothing. We reproduced it with both sides unmodified, without using Diffo. We reported it on 2026-12-03 in [lean-multipart #1](https://github.com/NitheeshWorks/lean-multipart/issues/1).

| Calls | When | Python | Model |
|---|---|---|---|
| `write(b'')`, then `write(b'x')` | A chunk is empty | start, data `x` | start, data empty, data `x` |
| `write(b'x')`, then `write(b'y')`, with `max_size=1` | The size limit is reached | start, data `x` | start, data `x`, data empty |

The model is at commit `5041f40c823db7f4a1ad4c18ab38fca18565f384`. It names python-multipart commit `51ff1a438146bc67740908c6e69df919c09cf7ca`, so we compared with that one.

## Why the model reports empty data

The parser calls a function of the user for each piece of data. Python returns early when the piece is empty:

```python
# python_multipart/multipart.py:687
if start is not None and start == end:
    return
```

```lean
-- LeanMultipart/RepoImpl/OctetStream.lean:55
(..., evs.push (.data (chunk.extract 0 n)), n)
```

The model always adds the event. A program that appends the pieces to a file does not notice. One that counts the calls, or takes empty data as the end, does.

No theorem mentions this parser. The theorem that the division into chunks does not matter is about `FormParser`, which has its own code for this kind of data. Three of the project's test cases run the parser, but none has an empty chunk or writes again after the limit.

## What we do not count as an error

- Versions. The release 0.0.32 handles base64 and quoted-printable parts differently from the commit that the model names. The model follows the commit.
- Position of an error. For a header that is too long, both sides refuse with the same error but name another position.
- Data in one piece or two. When a chunk ends in what could be a boundary, Python reports the data in two calls and the model in one. The bytes are the same, and Python promises only "a portion of a part's data". A stricter reader could count this.
- One side refuses. Finalizing a `FormParser` for this kind of data without a write raises `AssertionError` in Python and gives an empty file in the model.

## What was tested

Ten of the 19 tests feed a parser or a decoder, usually piece by piece: the input is a body and a list of chunks. Most of these compare the events and the return value after every single write. The others are single calls, such as `parse_options_header` and `quote`. Bodies are built from valid ones with changes, and empty chunks and very small limits are frequent on purpose. The documented deviations 1 to 12 in the project's `CONTRIBUTING.md` are left out. `units.py` has the details, and the shared settings apply.

The recorded run used seed 43: 1,900,497 inputs in 2 minutes 10 seconds on 12 processes. 14 tests agree on every input. The parser with the error had 100,115 inputs in 62 seconds, and 51,561 answers were wrong. The first was the 2nd input. Nobody had predicted the error.

## What the driver looks like

```python
# p/06/original.py
case 'octet_stream':
    mx, chunks = a
    return stream(lambda o: M.OctetStreamParser(callbacks({'start': ('start', 0), 'data': ('data', 1), 'end': ('finish', 0)}, o), mx or INF), chunks, lambda p, e: e)
```

```lean
-- p/06/Driver.lean, octetStream
| c :: cs => let (p, e, n) := p.write c; tup [int n, lst (e.toList.map ev)] :: go p cs
```

This is the exchange for one empty chunk without a size limit. The answer lists the events of each write, then those of the end.

```text
request:  {"op":"run","theorem":"octet_stream","value":{"record":{"a0":{"none":null},"a1":{"list":[{"bytes":""}]}}}}
Python:   {"ok":{"list":[{"tuple":[{"int":"0"},{"list":[{"str":"start"}]}]},{"list":[{"str":"finish"}]}]}}
Lean:     {"ok":{"list":[{"tuple":[{"int":"0"},{"list":[{"str":"start"},{"tuple":[{"str":"data"},{"str":""}]}]}]},{"list":[{"str":"finish"}]}]}}
```

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 | Empty pieces of data | [lean-multipart #1](https://github.com/NitheeshWorks/lean-multipart/issues/1) | 2026-12-03 | Awaiting maintainer feedback; fix offered in [lean-multipart pull request #2](https://github.com/NitheeshWorks/lean-multipart/pull/2) on 2026-12-25 |

## How to fix

| Error | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 (`OctetStreamParser.write`) | `LeanMultipart/RepoImpl/OctetStream.lean:55` | Push `.data (chunk.extract 0 n)` onto `evs` only when `n != 0` (`fix.diff`). | `python_multipart/multipart.py:687` returns early when `start == end`, emitting no `on_data` callback for an empty chunk or after `max_size` is reached. | `lake build`, `lake exe conformance` (219/219), `lake exe props` (19/19), and `lake exe axioms LeanMultipart` from a clean checkout before and after, plus `repro/06/run.sh` against `python-multipart` `51ff1a4`. | `tests/pbt` (needs external `plausible`) and 50 MB `scripts/bench.sh` were not run; maintainer review. |

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 06 && sh build.sh 06
zsh repro/06/run.sh                        # without Diffo; writes original.out, release.out and model.out
p/04/venv/bin/python kit/run.py p/06 100000 43 12    # the recorded run
```

The lines that start with 2 in `original.out` and `model.out` show the error.
