"""Compare each cycle adapter with direct calls to its own mathematical implementation."""

import json

from cycle_input.check import ABI, BOUNDARIES, invalid_inputs, unpack
from cycle_worker import MAX_FRAME
from interval_accept import qualify_sessions
from text_adapter_accept import SIDES

# Shortest cycles, ties only, strict crossings only, mixed ties/crossings, and
# repeated extrema at the largest permitted length. Keep the position ordering.
PROBES = [list(p) for p in sorted(BOUNDARIES, key=lambda p: (len(p), p))]


def value(seq):
    if not isinstance(seq, list) or len(seq) not in (2, 4, 6, 8) or any(type(n) is not int for n in seq):
        raise ValueError('expected an exact alternating cycle of length 2, 4, 6, or 8')
    tagged = {'list': [{'int': str(n)} for n in seq]}
    if unpack(tagged) is None:
        raise ValueError('coordinate outside its alternating position bound')
    return tagged


def answer(raw, count=8):
    if not isinstance(raw, str) or not raw.isascii() or len(raw) >= MAX_FRAME or '\n' in raw:
        raise ValueError('expected a single bounded JSON observation')
    # Independently encode the literal-call result; don't let the live worker
    # certify itself if it drops or transposes fields when tagging a row.
    rows = json.loads(raw)
    if not isinstance(rows, list):
        raise ValueError('direct result is not a list')
    for row in rows:
        if not isinstance(row, list) or not row or not all(type(v) is int for v in row):
            raise ValueError('expected a direct integer row')
        if {0: 7, 1: 11}.get(row[0]) != len(row) or any(i not in range(count) for i in row[1:]):
            raise ValueError('invalid direct row kind, arity, or index')
        terms = [row[i:i+2] for i in range(3, len(row), 2)]
        if terms != sorted(terms):
            raise ValueError('noncanonical direct term order')
    if rows != sorted(rows):
        raise ValueError('noncanonical direct row order')
    return {'ok': {'list': [{'list': [{'int': str(v)} for v in row]} for row in rows]}}


def accept(target, probes, direct):
    inputs = [value(seq) for seq in probes]
    if not inputs:
        raise ValueError('expected nonempty cycle probe set')
    expected = {}
    for side in SIDES:
        raw = direct.get(side)
        if not isinstance(raw, list) or len(raw) != len(inputs):
            raise ValueError(f'{side}: expected one direct native observation per cycle')
        expected[side] = [answer(row, len(seq)) for seq, row in zip(probes, raw, strict=True)]
    return qualify_sessions(target, inputs, direct, expected, invalid_inputs(), ABI)
