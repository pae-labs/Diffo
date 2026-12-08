"""Bridge tagged exact cycles to one isolated persistent native row observer."""

import json
from pathlib import Path
import sys

if __name__ == '__main__':
    # -I omits the script directory. Only add the prepared adapter directory.
    sys.path.append(str(Path(__file__).resolve().parent))

import interval_worker as bridge

MAX_FRAME = bridge.MAX_FRAME


def sequence(value):
    nodes = bridge.field(value, 'list')
    if not isinstance(nodes, list):
        raise ValueError('expected a list of positions')
    if len(nodes) not in (2, 4, 6, 8):
        raise bridge.DomainError('cycle needs 2, 4, 6, or 8 positions')
    seq = []
    for i, item in enumerate(nodes):
        text = bridge.field(item, 'int')
        if not isinstance(text, str) or not bridge.DECIMAL.fullmatch(text):
            raise ValueError('expected canonical signed ASCII decimal')
        lo, hi = (-8, 0) if i % 2 else (1, 8)
        if len(text) > 2 or not lo <= (n := int(text)) <= hi:
            raise bridge.DomainError(f'position {i} outside [{lo}, {hi}]')
        seq.append(n)
    return seq


def native_result(frame, count):
    if len(frame) > MAX_FRAME or not frame.endswith(b'\n') or b'\n' in frame[:-1]:
        raise ValueError('expected one bounded, complete native observation')
    rows = json.loads(frame.decode('ascii'))
    if not isinstance(rows, list):
        raise ValueError('expected an array of native constraint rows')
    tagged = []
    prior = None
    for row in rows:
        if (not isinstance(row, list) or not row or any(type(i) is not int for i in row)
                or (row[0], len(row)) not in ((0, 7), (1, 11))
                or any(not 0 <= i < count for i in row[1:])):
            raise ValueError('invalid native row kind, arity, or crease index')
        pairs = list(zip(row[3::2], row[4::2], strict=True))
        if any(a > b for a, b in zip(pairs, pairs[1:])) or (prior is not None and prior > row):
            raise ValueError('native rows and oriented term pairs must be in lexicographic order')
        tagged.append({'list': [{'int': str(i)} for i in row]})
        prior = row
    return {'ok': {'list': tagged}}


def handle(side, worker, request):
    return bridge.handle(side, worker, request, decode=sequence, result=native_result)


if __name__ == '__main__':
    if len(sys.argv) != 2 or sys.argv[1] not in ('original', 'lean'):
        sys.exit('usage: cycle_worker.py original|lean')
    try:
        bridge.serve(sys.argv[1], handler=handle, python_original=True)
    except (OSError, ValueError) as exc:
        sys.exit(f'{sys.argv[1]} adapter: {exc}')
