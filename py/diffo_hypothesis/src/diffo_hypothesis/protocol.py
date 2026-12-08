"""The generator process loop: one JSON object per line, both directions.

`serve` reads requests from a stream and answers each with one reply line;
a worker that cannot answer answers `{"protocol_error": "..."}` and never
guesses. `handle_request` implements the message format's generator ops over
a target's units, restrictions, and callables:

    {"op": "describe"}                                    -> every unit
    {"op": "describe", "unit": "new"}                     -> one unit
    {"op": "seeds", "unit": "new"}                        -> fixed boundary values
    {"op": "generate", "unit": "new", "seed": 17, "count": 500}
    {"op": "check", "unit": "new", "value": {...}}        -> {"holds": {...}}
    {"op": "violate", "unit": "new", "restriction": "..."}  one witness
    {"op": "fuzz", "unit": "new", "data": "789c4b4c"}     -> {"sample": {...}}

The `fuzz` op is what the fuzzer's executor (`diffo-fuzz`) sends: the
fuzzer's bytes in lowercase hex, answered with one wire-encoded sample. Wire
it by passing `fuzz`, a callable from unit and bytes to a plain input row or
None; without it the op is unknown. Target-specific ops (such as `a3` in
`targets/pyform-range`) arrive through `ops`, checked after the built-ins.

A worker that crashes, hangs, sends two lines, or sends a line that is not
one of these answers has not answered; that is the tool's incident, not a
reply this loop produces.
"""

import json
import re
import sys
from dataclasses import dataclass

from diffo_hypothesis.encoding import ProtocolError, decode_row, encode_row
from diffo_hypothesis.restrictions import applicable

#: The `fuzz` op's data: the fuzzer's bytes in lowercase hexadecimal.
HEX = re.compile(r"[0-9a-f]*")


@dataclass(frozen=True)
class Units:
    """The generator's units in compact one-letter field form.

    `fields` maps each unit name to its field letters (`{"new": "abs", ...}`);
    `optional` names the letters that may travel as `{"none": null}`.
    """

    fields: dict[str, str]
    optional: str = ""


def samples(units: Units, restrictions, unit: str, rows, count=None) -> dict:
    """Wire-encode `rows`, refusing budget violations and wrong counts.

    Budget checks run on the plain row, before encoding: an input that breaks
    a budget restriction never reaches the wire.
    """
    replies = []
    budgets = [r for r in applicable(restrictions, unit) if r.kind == "budget"]
    for row in rows:
        sample = encode_row(unit, units.fields[unit], row, units.optional)
        for r in budgets:
            if not r.holds(row):
                raise ProtocolError(f"generator violated {r.id}")
        replies.append(sample)
    if count is not None and len(replies) != count:
        raise ProtocolError(f"generator returned {len(replies)} samples, expected {count}")
    return {"samples": replies}


def handle_request(request, *, units: Units, restrictions, draw=None, seeds=None,
                   distribution=None, domain=None, violations=None, fuzz=None,
                   ops=None) -> dict:
    """One generator request, answered with one reply object.

    `draw(unit, seed, count)` yields plain input rows for `generate` and
    `seeds(unit)` for `seeds`; `distribution` is the draw's docstring, sent
    with `describe`; `domain` is the generator's input-domain description;
    `violations(unit, label)` produces the `violate` witness; `fuzz(unit,
    buffer)` maps the fuzzer's bytes to one plain row or None; `ops` maps
    target-specific op names to `request -> reply` callables, called with the
    already-validated unit.
    """
    if type(request) is not dict:
        raise ProtocolError("expected request object")
    op, unit = request.get("op"), request.get("unit")
    if op == "describe" and unit is None:
        return {"domain": domain, "fields": units.fields, "distribution": distribution,
                "restrictions": [r.describe() for r in restrictions]}
    if type(unit) is not str or unit not in units.fields:
        raise ProtocolError("unknown or missing unit")
    if op == "describe":
        return {"domain": domain, "fields": units.fields[unit], "distribution": distribution,
                "restrictions": [r.describe() for r in applicable(restrictions, unit)]}
    if op == "seeds":
        if seeds is None:
            raise ProtocolError("unknown op")
        return samples(units, restrictions, unit, seeds(unit))
    if op == "generate":
        if draw is None:
            raise ProtocolError("unknown op")
        seed, count = request.get("seed"), request.get("count")
        if type(seed) is not int or type(count) is not int or count < 0:
            raise ProtocolError("generate requires an integer seed and nonnegative integer count")
        return samples(units, restrictions, unit, draw(unit, seed, count), count)
    if op == "check":
        row = decode_row(unit, units.fields[unit], request.get("value"), units.optional)
        return {"holds": {r.id: r.holds(row) for r in applicable(restrictions, unit)}}
    if op == "violate":
        if violations is None:
            raise ProtocolError("unknown op")
        label = request.get("restriction")
        if type(label) is not str:
            raise ProtocolError("violate requires a restriction id")
        return samples(units, restrictions, unit, [violations(unit, label)])
    if op == "fuzz":
        if fuzz is None:
            raise ProtocolError("unknown op")
        data = request.get("data")
        if type(data) is not str or not HEX.fullmatch(data):
            raise ProtocolError("fuzz requires lowercase hexadecimal data")
        if len(data) % 2:
            raise ProtocolError("fuzz requires two hexadecimal digits per byte")
        sample = fuzz(unit, bytes.fromhex(data))
        if sample is None:
            raise ProtocolError(f"no sample for {unit} in {len(data) // 2} bytes")
        return {"sample": encode_row(unit, units.fields[unit], sample, units.optional)}
    if ops is not None and type(op) is str and op in ops:
        return ops[op](request, unit)
    raise ProtocolError("unknown op")


def serve(handle, *, stdin=None, stdout=None) -> None:
    """Answer one JSON object per input line with one reply line.

    `handle` maps a decoded request to its reply. Every `ProtocolError` and
    `ValueError` becomes a `{"protocol_error": ...}` line; the loop itself
    keeps running, and the next request is answered fresh. Defaults to
    `sys.stdin` and `sys.stdout`; tests pass wrappers instead.
    """
    reader = sys.stdin if stdin is None else stdin
    writer = sys.stdout if stdout is None else stdout
    for line in reader:
        try:
            reply = handle(json.loads(line))
        except (ProtocolError, ValueError) as exc:
            reply = {"protocol_error": str(exc)}
        writer.write(json.dumps(reply, separators=(",", ":")) + "\n")
        writer.flush()
