# Sources: vendored CPython Objects/rangeobject.c and Lib/test/test_range.py; public range API only.
import random
import sys


_LIMIT = (1 << 256) - 1
_EDGES = tuple(sorted({0, -1, 1} | {
    sign * center + delta
    for center in (sys.maxsize, 1 << 31, 1 << 63, 1 << 64)
    for sign in (-1, 1)
    for delta in (-1, 0, 1)
}))


def _clip(value):
    return min(_LIMIT, max(-_LIMIT, value))


def _integer(rng):
    mode = rng.randrange(3)
    if mode == 0:
        return rng.randint(-40, 40)
    if mode == 1:
        return rng.choice(_EDGES)
    return rng.choice((-1, 1)) * rng.getrandbits(rng.randint(1, 256))


def _length(a, b, step):
    if step < 0:
        a, b, step = b, a, -step
    return max(0, (b - a + step - 1) // step)


def _index(rng, size):
    if rng.randrange(4) == 0:
        return _integer(rng)
    if rng.randrange(3) == 0 and size:
        return _clip(rng.randrange(-size, size))
    return _clip(rng.choice((-size, 0, size)) + rng.randint(-1, 1))


def draw(unit, seed, count):
    """Mix small integers, signed word boundaries, and random magnitudes up to 256 bits.

    Search and error cases use short progressions; index and slice cases sample
    around the mathematical length as well as independently of the range.
    Only construction samples a zero range step; all receiver units start
    from a constructible range. A zero slice step is sampled separately.
    """
    rng = random.Random(seed)
    for _ in range(count):
        a = _integer(rng)
        s = rng.choice((None, -1, 1, -2, 2, _integer(rng) or 3))
        step = 1 if s is None else s
        if unit in ('search', 'errors') or rng.randrange(3) == 0:
            # Rounding toward the start and clipping can only shorten this range.
            k = rng.randint(-2, 32)
            tail = rng.randrange(abs(step)) if k > 0 else 0
            b = _clip(a + k * step - (tail if step > 0 else -tail))
        else:
            b = _integer(rng)
        size = _length(a, b, step)
        row = {'a': a, 'b': b, 's': s}
        if unit == 'get':
            row['i'] = _index(rng, size)
        elif unit == 'search':
            point = a + step * rng.randrange(size) if size else a
            row['x'] = _clip(rng.choice((point, point, point - 1, point + 1, b, _integer(rng))))
        elif unit in ('slice', 'errors'):
            for key in ('u', 'v'):
                row[key] = None if rng.randrange(4) == 0 else _index(rng, size)
            row['t'] = rng.choice((None, 1, -1, 2, -2, _integer(rng), 0))
            if unit == 'errors':
                row['n'] = rng.randint(-4, 32)
        elif unit not in ('new', 'len', 'bool'):
            raise ValueError(f'unknown unit: {unit}')
        if unit == 'new' and rng.randrange(8) == 0:
            row['s'] = 0
        yield row


def seeds(unit):
    if unit not in ('new', 'len', 'bool', 'get', 'search', 'slice', 'errors'):
        raise ValueError(f'unknown unit: {unit}')
    if unit == 'new':
        yield {'a': 0, 'b': 0, 's': 0}
    for j, edge in enumerate(_EDGES):
        sign = -1 if edge < 0 else 1
        if unit == 'search':
            # Exactly 32 members even when the stride is wider than a machine word.
            step = edge or 1
            a, b = -edge, -edge + 32 * step
            for probe in (a, a + 31 * step, a + sign, b):
                yield {'a': a, 'b': b, 's': step, 'x': probe}
            yield {'a': edge, 'b': edge, 's': None, 'x': edge}
        elif unit == 'errors':
            for n, t in ((-1, 0), (-1, None), (0, -1), (1, 1), (32, 0)):
                yield {'a': edge, 'b': edge + 7, 's': None, 'u': edge,
                       'v': None, 't': t, 'n': n}
        else:
            row = {'a': 0, 'b': edge, 's': None if sign > 0 else -1}
            if unit == 'get':
                for i in (edge, -edge, abs(edge) - 1, -abs(edge) - 1):
                    yield {**row, 'i': i}
            elif unit == 'slice':
                for u, v, t in ((None, None, -1), (None, -1, -1), (edge, -edge, None),
                                (-edge, edge, sign), (None, None, edge)):
                    yield {**row, 'u': u, 'v': v, 't': t}
            else:
                yield row
                yield {'a': edge, 'b': edge + sign, 's': -sign}
                yield {'a': edge, 'b': -edge, 's': (1, -1, 2, -2)[j % 4]}


if __name__ == '__main__':
    from protocol import serve

    serve(draw, seeds)
