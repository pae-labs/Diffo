"""Check interval generators against independent tagged-input and Hypothesis oracles."""

import argparse
import json
from pathlib import Path
import random
import subprocess
import tomllib


UNIT = 'apply_intervals'
LABEL = 'bounded_intervals'
BOUNDARIES = {
    (), ((0, 0),), ((127, -127),), ((-127, 127),),
    ((1, 2), (1, 2)), ((-3, 3), (-1, 1)), ((0, 2), (2, 4)),
    ((5, 6), (1, 2), (3, 4)), tuple((n, n) for n in (7, -7, 5, -5, 3, -3, 1, -1)),
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unpack(v):
    """Decode an exact tagged input, or return None without coercing it."""
    if not isinstance(v, dict) or v.keys() != {'list'} or not isinstance(v['list'], list) or len(v['list']) > 8:
        return None
    result = []
    for item in v['list']:
        if not isinstance(item, dict) or item.keys() != {'tuple'}:
            return None
        pair = item['tuple']
        if not isinstance(pair, list) or len(pair) != 2:
            return None
        endpoints = []
        for node in pair:
            if not isinstance(node, dict) or node.keys() != {'int'}:
                return None
            text = node['int']
            if not isinstance(text, str) or len(text) > 4:
                return None
            try:
                n = int(text)
            except ValueError:
                return None
            if str(n) != text or not -127 <= n <= 127:
                return None
            endpoints.append(n)
        result.append(tuple(endpoints))
    return tuple(result)


def invalid_inputs():
    zero = {'int': '0'}
    pair = {'tuple': [zero, zero]}

    def with_endpoint(node):
        return [{'list': [{'tuple': p}]} for p in ([node, zero], [zero, node])]

    outside = [{'list': [pair] * 9}, *with_endpoint({'int': '-128'}), *with_endpoint({'int': '128'})]
    malformed = [zero, {'list': {}}, {'list': [], 'x': 0}, {'list': [zero]}, {'tuple': [pair]},
                 {'list': [{'tuple': [zero]}]}, {'list': [{'tuple': [zero, zero, zero]}]},
                 {'list': [{'tuple': [zero, zero], 'x': 0}]}, {'list': [{'list': [zero, zero]}]}]
    for node in [{}, {'int': '1', 'x': 0}, {'bool': False}, *[{'int': n} for n in (False, 0, '01', '+1', '-0', ' 1', '١')]]:
        malformed.extend(with_endpoint(node))
    return outside, malformed


def distinct(pairs):
    obj = dict(pairs)
    require(len(obj) == len(pairs), 'duplicate JSON reply key')
    return obj


def exchange(target, cmd, rows):
    data = b''.join(json.dumps(v).encode('ascii') + b'\n' for v in rows)
    out = subprocess.run(cmd, cwd=target, input=data, stdout=subprocess.PIPE, check=True, timeout=30).stdout
    frames = out.split(b'\n')
    require(frames[-1] == b'' and len(frames) == len(rows) + 1, 'missing or unsolicited generator reply')
    return [json.loads(line.decode('utf-8'), object_pairs_hook=distinct) for line in frames[:-1]]


# The candidate is imported only in its registered sandbox. The reference
# strategy and exported strategy must independently reproduce the wire replies.
REPLAY_IMPORTS = '''import json, random, runpy, sys
from hypothesis import strategies as st
from diffo_hypothesis import encode_value, fuzz_one_input
mode, path = sys.argv[1:]
'''
INTERVAL_STRATEGY = '''unit = 'apply_intervals'
if mode == 'reference':
    n = st.integers(min_value=-127, max_value=127)
    strategy = st.lists(st.tuples(n,n), min_size=0, max_size=8)
else:
    strategy = runpy.run_path(path)['INTERVALS']
    if not isinstance(strategy, st.SearchStrategy):
        raise TypeError('INTERVALS must be a Hypothesis strategy')
'''
REPLAY_DRAWS = '''
for line in sys.stdin:
    case = json.loads(line)
    if isinstance(case, list):
        seed, count = case
        rng = random.Random(seed)
        batch = []
        for _ in range(count):
            row = fuzz_one_input(strategy, rng.randbytes(256))
            if row is None:
                raise ValueError('seeded Hypothesis draw overran its buffer')
            batch.append(encode_value(row))
        reply = {'samples': batch}
    else:
        buf = bytes.fromhex(case)
        row = fuzz_one_input(strategy, buf)
        reply = ({'protocol_error': f'no sample for {unit} in {len(buf)} bytes'}
                 if row is None else {'sample': encode_value(row)})
    print(json.dumps(reply))
'''
SDK_REPLAY = REPLAY_IMPORTS + INTERVAL_STRATEGY + REPLAY_DRAWS


def samples(row, count):
    require(isinstance(row, dict) and row.keys() == {'samples'} and isinstance(row['samples'], list)
            and len(row['samples']) == count, f'expected exactly {count} samples')
    return row['samples']


def qualify(target, cmd):
    return qualify_strategy(target, cmd, unit=UNIT, label=LABEL, abi='interval-set-trace',
                            boundaries=BOUNDARIES, unpack=unpack, invalid=invalid_inputs(),
                            witness={'list': [{'tuple': [{'int': '0'}, {'int': '0'}]}] * 9}, replay=SDK_REPLAY)


def qualify_strategy(target, cmd, *, unit, label, abi, boundaries, unpack, invalid, witness, replay):
    rng = random.Random(14919)
    bufs = [rng.randbytes(n).hex() for n in (0, 1, 4, 16, 64, 256) * 12]
    cases = [(472, 64), (473, 64), (472, 0)]
    ops = [{'op': 'describe'}, {'op': 'seeds'}, {'op': 'violate', 'restriction': label},
           *[{'op': 'generate', 'seed': s, 'count': n} for s, n in cases],
           *[{'op': 'fuzz', 'data': b} for b in bufs]]
    requests = [dict(op, unit=unit) for op in ops]
    rows = exchange(target, cmd, requests)
    require(rows == exchange(target, cmd, requests), 'fresh generator process did not replay')
    describe, seed_row, violate_row, *observed = rows
    restrictions = describe.get('restrictions') if isinstance(describe, dict) else None
    require(isinstance(restrictions, list) and len(restrictions) == 1, 'expected one restriction')
    restriction, = restrictions
    require(isinstance(restriction, dict) and restriction.get('id') == label and restriction.get('kind') == 'budget'
            and isinstance(restriction.get('source'), str) and restriction['source'].startswith('generator_codex.py:'),
            f'expected {label} budget and source')
    seeds = samples(seed_row, len(boundaries))
    require({unpack(v) for v in seeds} == boundaries, 'required boundary seeds missing')
    require(samples(violate_row, 1) == [witness], 'wrong budget witness')

    require(cmd[-1].endswith('.py'), 'expected final sandbox argument to name the generator script')
    for mode in ('reference', 'exported'):
        oracle = exchange(target, [*cmd[:-1], '-c', replay, mode, cmd[-1]], [*cases, *bufs])
        require(observed == oracle, f'generate/fuzz differs from independent {mode} Hypothesis draws')
    draws, alternate = samples(observed[0], 64), samples(observed[1], 64)
    require(draws != alternate and samples(observed[2], 0) == [], 'generate ignored seed or count')
    fuzz = [r['sample'] for r in observed[len(cases):] if 'sample' in r]
    for batch in (draws, alternate, fuzz):
        values = [unpack(v) for v in batch]
        require(None not in values and len(set(values)) > 1, 'draws must vary and stay in-domain')
    outside, malformed = invalid
    probes = [*seeds, *draws, *alternate, *fuzz, witness, *outside, *malformed]
    checks = exchange(target, cmd, [{'op': 'check', 'unit': unit, 'value': v} for v in probes])
    for v, row in zip(probes, checks, strict=True):
        holds = unpack(v) is not None
        require(row == {'holds': {label: holds}} and row['holds'][label] is holds, f'wrong check for {v!r}')
    invalid = [{'op': 'seeds', 'unit': 'other'}, {'op': 'violate', 'unit': unit, 'restriction': 'other'},
               *[{'op': 'fuzz', 'unit': unit, 'data': b} for b in ('0', 'AA', 'gg', 42)],
               *[{'op': 'generate', 'unit': unit, 'seed': s, 'count': n} for s, n in
                 ((1, True), (False, 1), (0, -1), (None, 1))]]
    for row in exchange(target, cmd, invalid):
        require(isinstance(row, dict) and row.keys() == {'protocol_error'} and isinstance(row['protocol_error'], str),
                'invalid operation or parameter was not rejected')
    return {'abi': abi, 'seeds': len(seeds), 'draws': len(draws) + len(alternate),
            'buffers': len(bufs), 'accepted': len(fuzz), 'sdk_seed_replay': 'matched', 'sdk_byte_replay': 'matched',
            'full_domain_strategy': 'matched', 'replay': 'pass', 'restriction': label}


def main(unit=UNIT, grade=qualify):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    parser.add_argument('--generator', required=True)
    args = parser.parse_args()
    with (args.target / 'diffo.toml').open('rb') as f:
        manifest = tomllib.load(f)
    require([u['name'] for u in manifest['unit']] == [unit], f'expected generator unit {unit}')
    print(json.dumps(grade(args.target, manifest['generators'][args.generator])))


if __name__ == '__main__':
    main()
