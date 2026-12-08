"""Qualify generated numeric inputs without loading model code into the host interpreter."""

import argparse
import json
from pathlib import Path
import random
import subprocess
import tomllib


UNIT = 'apply_numeric'
LABEL = 'bounded_numeric'
M = 2**64 - 1
H = 2**63
F64_MAX = 0x7fefffffffffffff
BOUNDARIES = {
    'julia-int8-pair': {(-128, -128), (-128, 0), (0, -128), (0, 0), (127, 127), (-128, 127),
                        (127, -128), (-1, 1), (1, -1), (6, -9), (-9, 6)},
    'i32-f64': {(n,) for n in (-2**31, -2**31+1, -1, 0, 1, 2, 2**31-2, 2**31-1)},
    'u64-bezout': {(0, 0), (0, M), (M, 0), (M, M), (1, 2), (2, 1), (H-1, H), (H, H-1)},
    'f64-digits-out': {(n,) for n in (1, 2, 2**52-1, 2**52, 0x3fefffffffffffff,
                                       0x3ff0000000000000, 0x3ff0000000000001, F64_MAX)},
}


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unpack(abi, v):
    """Decode a legal input into its argument tuple, never repairing its wire spelling."""
    if abi == 'i32-f64':
        parts, lo, hi = [v], -2**31, 2**31 - 1
    elif abi == 'f64-digits-out':
        parts, lo, hi = [v], 1, F64_MAX
    elif abi in ('u64-bezout', 'julia-int8-pair'):
        if not isinstance(v, dict) or v.keys() != {'tuple'}:
            return None
        parts = v['tuple']
        lo, hi = (0, M) if abi == 'u64-bezout' else (-128, 127)
        if not isinstance(parts, list) or len(parts) != 2:
            return None
    else:
        raise ValueError(f'unknown ABI {abi!r}')
    args = []
    for node in parts:
        if not isinstance(node, dict) or node.keys() != {'int'}:
            return None
        text = node['int']
        if not isinstance(text, str) or len(text) > 20:
            return None
        try:
            n = int(text)
        except ValueError:
            return None
        if not lo <= n <= hi or str(n) != text:
            return None
        args.append(n)
    return tuple(args)


def distinct(pairs):
    result = dict(pairs)
    require(len(result) == len(pairs), 'duplicate JSON reply key')
    return result


def exchange(target, cmd, rows):
    data = b''.join(json.dumps(row).encode('ascii') + b'\n' for row in rows)
    out = subprocess.run(cmd, cwd=target, input=data, stdout=subprocess.PIPE, timeout=30, check=True).stdout
    frames = out.split(b'\n')
    require(frames[-1] == b'' and len(frames) == len(rows) + 1, 'missing or unsolicited generator reply')
    return [json.loads(s.decode('utf-8'), object_pairs_hook=distinct) for s in frames[:-1]]


# Only the sandbox imports the candidate. Replay its exported strategy AND an
# independent full-domain strategy, so a narrowed export cannot certify itself.
# This private oracle is not registered as a generator or used to run a target.
SDK_REPLAY = '''import json, random, runpy, sys
from hypothesis import strategies as st
from diffo_hypothesis import encode_value, fuzz_one_input
abi, mode, path = sys.argv[1:]
if mode == 'exported':
    strategy = runpy.run_path(path)['NUMERIC']
    if not isinstance(strategy, st.SearchStrategy):
        raise TypeError('NUMERIC must be a Hypothesis SearchStrategy')
elif abi == 'i32-f64':
    strategy = st.integers(min_value=-2**31, max_value=2**31-1)
elif abi == 'f64-digits-out':
    strategy = st.integers(min_value=1, max_value=0x7fefffffffffffff)
elif abi in ('u64-bezout', 'julia-int8-pair'):
    lo, hi = (0, 2**64-1) if abi == 'u64-bezout' else (-128, 127)
    word = st.integers(min_value=lo, max_value=hi)
    strategy = st.tuples(word, word)
else:
    raise ValueError('unknown numeric ABI')
def seeded(seed, count):
    rng = random.Random(seed)
    result = []
    for _ in range(count):
        # Byte replay avoids Hypothesis's module-local constant bias.
        value = fuzz_one_input(strategy, rng.randbytes(32))
        if value is None:
            raise ValueError('numeric seed draw overran its buffer')
        result.append(encode_value(value))
    return result
for line in sys.stdin:
    case = json.loads(line)
    if isinstance(case, list):
        reply = {'samples': seeded(*case)}
    else:
        buf = bytes.fromhex(case)
        value = fuzz_one_input(strategy, buf)
        reply = ({'protocol_error': f'no sample for apply_numeric in {len(buf)} bytes'}
                 if value is None else {'sample': encode_value(value)})
    print(json.dumps(reply))
'''


def samples(row, count):
    require(isinstance(row, dict) and row.keys() == {'samples'} and isinstance(row['samples'], list)
            and len(row['samples']) == count, f'expected {count} samples')
    return row['samples']


def invalid_inputs(abi):
    nodes = [{}, {'int': 0}, {'int': False}, {'int': '+1'}, {'int': '01'}, {'int': '-0'},
             {'int': ' 0'}, {'int': '١'}, {'int': '0', 'extra': 1}]
    if abi == 'i32-f64':
        return [*nodes, {'int': str(-2**31-1)}, {'int': str(2**31)}, {'tuple': [{'int': '0'}]}]
    if abi == 'f64-digits-out':
        return [*nodes, *[{'int': str(n)} for n in (-1, 0, F64_MAX+1, F64_MAX+2, H, M)],
                {'tuple': [{'int': '1'}]}]
    zero = {'int': '0'}
    lo, hi = (0, M) if abi == 'u64-bezout' else (-128, 127)
    nodes += [{'int': str(lo-1)}, {'int': str(hi+1)}]
    return [zero, {'list': [zero, zero]}, {'tuple': [zero]}, {'tuple': [zero, zero, zero]},
            {'tuple': [zero, zero], 'extra': 1},
            *[{'tuple': pair} for node in nodes for pair in ([node, zero], [zero, node])]]


def qualify(target, cmd, abi):
    rng = random.Random(14919)
    bufs = [rng.randbytes(n).hex() for n in (0, 1, 4, 8, 16, 32, 64, 128) * 9]
    cases = [[472, 64], [473, 64], [472, 0]]
    ops = [{'op': 'describe'}, {'op': 'seeds'}, {'op': 'violate', 'restriction': LABEL},
           *[{'op': 'generate', 'seed': s, 'count': n} for s, n in cases],
           *[{'op': 'fuzz', 'data': b} for b in bufs]]
    requests = [dict(op, unit=UNIT) for op in ops]
    rows = exchange(target, cmd, requests)
    require(rows == exchange(target, cmd, requests), 'fresh generator process did not replay')
    describe, seed_row, violate_row, *observed = rows
    restrictions = describe.get('restrictions')
    require(isinstance(restrictions, list) and len(restrictions) == 1, 'expected one restriction')
    restriction, = restrictions
    require(isinstance(restriction, dict) and restriction.get('id') == LABEL
            and restriction.get('kind') == 'budget' and isinstance(restriction.get('source'), str)
            and restriction['source'].startswith('generator_codex.py:'), 'wrong numeric budget declaration')
    seeds = samples(seed_row, len(BOUNDARIES[abi]))
    require({unpack(abi, v) for v in seeds} == BOUNDARIES[abi], 'seeds omitted a required boundary')
    witness, = samples(violate_row, 1)
    expected = {'i32-f64': {'int': str(2**31)}, 'f64-digits-out': {'int': '0'},
                'julia-int8-pair': {'tuple': [{'int': '0'}, {'int': '128'}]},
                'u64-bezout': {'tuple': [{'int': '0'}, {'int': str(M+1)}]}}[abi]
    require(witness == expected, 'invalid budget witness')

    require(cmd[-1].endswith('.py'), 'expected final sandbox argument to be the generator script')
    for mode in ('reference', 'exported'):
        oracle = exchange(target, [*cmd[:-1], '-c', SDK_REPLAY, abi, mode, cmd[-1]], [*cases, *bufs])
        require(observed == oracle, f'generate/fuzz differed from independent {mode} Hypothesis draws')
    draws, alternate = samples(observed[0], 64), samples(observed[1], 64)
    require(draws != alternate and samples(observed[2], 0) == [], 'generate ignored seed or count')
    fuzz = [r['sample'] for r in observed[len(cases):] if 'sample' in r]
    for label, batch in [('seeded', draws), ('alternate', alternate), ('fuzz', fuzz)]:
        args = [unpack(abi, v) for v in batch]
        require(args and None not in args and all(len(set(axis)) > 1 for axis in zip(*args)),
                f'{label} draws must vary each argument and stay in-domain')

    probes = [*seeds, *draws, *alternate, *fuzz, witness, *invalid_inputs(abi)]
    checked = exchange(target, cmd, [{'op': 'check', 'unit': UNIT, 'value': v} for v in probes])
    for v, row in zip(probes, checked, strict=True):
        ok = unpack(abi, v) is not None
        require(row == {'holds': {LABEL: ok}} and row['holds'][LABEL] is ok, f'wrong check reply for {v!r}')
    invalid = [{'op': 'fuzz', 'unit': UNIT, 'data': b} for b in ('0', 'AA', 'gg', 42)]
    invalid += [{'op': 'generate', 'unit': UNIT, 'seed': s, 'count': n} for s, n in [(1, -1), (1, True), (None, 1)]]
    invalid += [{'op': 'seeds', 'unit': 'unknown'}, {'op': 'violate', 'unit': UNIT, 'restriction': 'unknown'}]
    for row in exchange(target, cmd, invalid):
        require(isinstance(row, dict) and row.keys() == {'protocol_error'} and isinstance(row['protocol_error'], str),
                'invalid generator operation or parameter was not rejected')
    return {'abi': abi, 'seeds': len(seeds), 'draws': len(draws) + len(alternate), 'buffers': len(bufs),
            'accepted': len(fuzz), 'sdk_seed_replay': 'matched', 'sdk_byte_replay': 'matched',
            'full_domain_strategy': 'matched', 'replay': 'pass', 'restriction': LABEL}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    parser.add_argument('--generator', required=True)
    args = parser.parse_args()
    with (args.target/'diffo.toml').open('rb') as f:
        manifest = tomllib.load(f)
    require([entry['name'] for entry in manifest['unit']] == [UNIT], 'wrong unit for numeric generator')
    desc = json.loads((args.target/'numeric-abi.json').read_bytes())
    require(isinstance(desc, dict) and desc.keys() == {'abi'} and isinstance(desc['abi'], str)
            and desc['abi'] in BOUNDARIES, 'unknown numeric ABI')
    print(json.dumps(qualify(args.target, manifest['generators'][args.generator], desc['abi'])))


if __name__ == '__main__':
    main()
