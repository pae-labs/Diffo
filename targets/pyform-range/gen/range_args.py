"""Primary RangeSlice input generator (pinned CPython sources, no port input).

Doc/builtins/stdtypes.rst, "Ranges", gives integer and omitted arguments,
empty directions, negative indices and the len overflow boundary.
Objects/rangeobject.c (validate_step, range_subscript, range_contains,
range_count, range_index) distinguishes exact int and generic search.
Lib/test/test_range.py (test_large_range, test_strided_limits, test_slice)
suggests probing both sides of endpoints, stride residues and large indices.
Lib/test/test_slice.py and Objects/sliceobject.c distinguish negative length
from zero stride and show the significance of omitted vs. negative bounds.

Only protocol.py's budget predicates filter submission. The integer magnitude
cap and bounded list/search work are sampling decisions, not limits of range.
The random stream and the explicit seed corpus are separate operations.
"""

import random
import sys

from hypothesis import strategies as st
from hypothesis.control import BuildContext
from hypothesis.internal.conjecture.data import ConjectureData

from protocol import FIELDS, MAX_BITS, MAX_LIST, MAX_SCAN, serve

LIMIT = (1 << MAX_BITS) - 1
# Include both signs and both neighbours, not just the powers themselves.
EDGES = tuple(sorted({0, 1, -1} | {
    sign * (pivot + offset)
    for pivot in (1 << 31, 1 << 63, 1 << 64, sys.maxsize)
    for sign in (-1, 1) for offset in (-1, 0, 1)
}))
ATOM = st.one_of(st.integers(-32, 32), st.sampled_from(EDGES), st.integers(-LIMIT, LIMIT))


def _column(rng, size):
    # The pinned Hypothesis 6.170.17 backend supplies independent, seeded,
    # non-shrinking strategy draws. No .example(), database or corpus replay.
    # Each column has its own backend and stays well below its example buffer.
    data = ConjectureData(random=random.Random(rng.getrandbits(128)))
    with BuildContext(data, wrapped_test=_column):
        values = tuple(data.draw(ATOM) for _ in range(size))
    data.freeze()
    return values


def _clamp(value):
    return min(LIMIT, max(-LIMIT, value))


def _step(rng, atom, field):
    mode = rng.randrange(8)
    return (None, 0, 1, -1)[mode] if mode < 4 else atom(field)


def _short_stop(rng, start, step):
    """Choose a possibly nonaligned stop; no filtering or iteration required."""
    length = rng.randrange(MAX_SCAN + 1)
    if length == 0:
        return _clamp(start - step * rng.randrange(4))
    distance = abs(step) * (length - 1) + rng.randint(1, abs(step))
    return _clamp(start + (distance if step > 0 else -distance))


def _index(rng, atom, field, length):
    if rng.randrange(2):
        return atom(field)
    return _clamp(rng.choice((-length - 1, -length, -1, 0, length - 1, length)))


def _row(unit, rng, atom):
    a, s = atom("a"), _step(rng, atom, "s")
    # When s=0 there is no range; b is still unconstrained inside the bit budget.
    d = 1 if s is None else s
    if d and (unit == "search" or rng.randrange(3) == 0):
        b = _short_stop(rng, a, d)
    else:
        b = atom("b")
    row = dict(a=a, b=b, s=s)
    length = max(0, -((a - b) // d)) if d else 0
    if unit == "get":
        row["i"] = _index(rng, atom, "i", length)
    elif unit == "search":
        if length and rng.randrange(2):
            # Exercise hits throughout a strided range and neighbours off its grid.
            x = a + rng.randrange(length) * d + rng.choice((0, 0, 0, -1, 1))
        else:
            x = rng.choice((a, b, atom("x")))
        row["x"] = _clamp(x)
    elif unit in ("slice", "errors"):
        for field in "uv":
            row[field] = None if rng.randrange(4) == 0 else _index(rng, atom, field, length)
        row["t"] = _step(rng, atom, "t")
        if unit == "errors":
            row["n"] = rng.randrange(MAX_LIST + 1) if rng.randrange(2) else -max(1, abs(atom("n")))
    return row


def draw(unit, seed, count):
    """Every block of <=256 rows draws separate Hypothesis argument pools per field
    (up to 32 draws from small ints | signed boundary neighbours | broad 256-bit
    ints). For each new row a seeded PRNG independently combines these columns
    with replacement, giving an explicit boundary atom a further 1/8 chance.
    These are correlated/weighted draws, not uniform ints or independent whole
    Hypothesis examples. Pools are refreshed, and no complete row is replayed.
    Steps favour None, zero and both signs. Stops are independent or (1/3 chance,
    always for a valid search) constructed within 32 steps; other units have no
    range-length cap. Indices mix independent ints with endpoint neighbours;
    probes mix arbitrary ints, endpoints, members and adjacent values. Slice
    bounds may be None. Error lengths mix negatives and 0..32 equally."""
    rng = random.Random(f"range-primary:{unit}:{seed}")
    for start in range(0, count, 256):
        size = min(256, count - start)
        columns = {field: _column(rng, min(32, size)) for field in FIELDS[unit]}

        def atom(field):
            return rng.choice(EDGES if rng.randrange(8) == 0 else columns[field])

        for _ in range(size):
            yield _row(unit, rng, atom)


def seeds(unit):
    """Explicit public-API boundary examples; never counted as random draws."""
    def record(a, b, s, *, i=0, x=0, u=None, v=None, t=None, n=0):
        fields = dict(a=a, b=b, s=s, i=i, x=x, u=u, v=v, t=t, n=n)
        return {key: fields[key] for key in FIELDS[unit]}

    for e in EDGES:
        if unit == "search":
            yield record(e, e - 5, -2, x=e - 4)  # last member
            yield record(e - 5, e, 2, x=e)       # exclusive end
        else:
            yield record(0, e, None, i=e, u=-e, v=e, t=1, n=-abs(e))
            yield record(e, 0, -1, i=-e, u=e, v=None, t=-1, n=MAX_LIST)
        yield record(e, e + 1, e, x=e, i=-1, u=None, v=-1, t=e)
    yield record(0, 0, None)                     # empty
    yield record(0, 1, None, i=-1)               # singleton, last index
    yield record(5, -2, 0)                       # constructor error or rejected setup
    if unit == "get":
        for i in (-5, -4, -1, 0, 3, 4):
            yield record(8, 0, -2, i=i)
        yield record(0, 2 * sys.maxsize, 1, i=sys.maxsize + 1)
    elif unit == "search":
        for x in (-1, 0, 1, 30, 31, 32):
            yield record(0, 32, 2, x=x)
    elif unit in ("slice", "errors"):
        for n, t in ((-1, 0), (-1, None), (0, 0), (MAX_LIST, 0), (1, None), (1, -1)):
            yield record(0, 7, 2, u=None, v=None, t=t, n=n)
        yield record(0, 7, 2, u=None, v=-1, t=-1, n=4)
        yield record(0, 2 * sys.maxsize, None, u=None, v=None, t=-1, n=0)


if __name__ == "__main__":
    serve(draw, seeds)
