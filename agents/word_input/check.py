"""Qualify the generated input worker independently of either function under comparison."""

import argparse
import json
from pathlib import Path
import random
import re
import subprocess
import tomllib

UNIT = 'apply_words'
LABEL = 'bounded_words'
MAX_WORD = 2**32 - 1
UINT = re.compile(r'0|[1-9][0-9]{0,9}')


def require(ok, message):
    if not ok:
        raise ValueError(message)


def unpack(v, max_len=16):
    """Return a hashable (xs, key), or None for a malformed or out-of-domain tagged value."""
    if not isinstance(v, dict) or v.keys() != {'tuple'}:
        return None
    pair = v['tuple']
    if not isinstance(pair, list) or len(pair) != 2:
        return None
    seq, key = pair
    if not isinstance(seq, dict) or seq.keys() != {'list'}:
        return None
    xs = seq['list']
    if not isinstance(xs, list) or len(xs) > max_len:
        return None
    ints = []
    for w in [*xs, key]:
        if not isinstance(w, dict) or w.keys() != {'int'}:
            return None
        text = w['int']
        if not isinstance(text, str) or not UINT.fullmatch(text) or int(text) > MAX_WORD:
            return None
        ints.append(int(text))
    return tuple(ints[:-1]), ints[-1]


def exchange(target, command, rows):
    payload = ''.join(json.dumps(row) + '\n' for row in rows)
    reply = subprocess.run(command, cwd=target, input=payload, text=True, stdout=subprocess.PIPE,
                           check=True, timeout=30).stdout
    frames = reply.splitlines()
    require(len(frames) == len(rows) and reply.endswith('\n'), 'missing or unsolicited generator reply')
    return [json.loads(frame) for frame in frames]


# This script runs ONLY inside the registered generator sandbox, never in the
# host interpreter. Import its declared strategy, not its protocol handlers,
# and ask the SDK to decode the identical byte buffers. Merely hashing bytes
# into a random seed would vary and replay but would not pass this comparison.
SDK_REPLAY = '''import json, runpy, sys
from diffo_hypothesis import encode_value, fuzz_one_input
words = runpy.run_path(sys.argv[1])['WORDS']
for line in sys.stdin:
    buf = bytes.fromhex(json.loads(line))
    pair = fuzz_one_input(words, buf)
    reply = ({'protocol_error': f'no sample for apply_words in {len(buf)} bytes'} if pair is None
             else {'sample': encode_value(pair)})
    print(json.dumps(reply))
'''


def check_fuzz(rows, oracle):
    require(rows == oracle, 'fuzz replies differ from independent Hypothesis SDK byte draws')
    accepted = [unpack(r['sample']) for r in rows if 'sample' in r]
    require(None not in accepted and len(set(accepted)) > 1, 'expected varied in-domain byte draws')
    return len(accepted)


def samples(row, count):
    require(isinstance(row, dict) and row.keys() == {'samples'} and isinstance(row['samples'], list)
            and len(row['samples']) == count, f'expected exactly {count} samples')
    return row['samples']


def qualify(target, cmd):
    rng = random.Random(718)
    bufs = [rng.randbytes(n).hex() for n in (0, 1, 4, 16, 64, 128) * 12]
    ops = [{'op': 'describe'}, {'op': 'seeds'}, {'op': 'generate', 'seed': 472, 'count': 64},
           {'op': 'generate', 'seed': 473, 'count': 64}, {'op': 'generate', 'seed': 472, 'count': 0},
           {'op': 'violate', 'restriction': LABEL}, *[{'op': 'fuzz', 'data': b} for b in bufs]]
    requests = [dict(r, unit=UNIT) for r in ops]
    rows = exchange(target, cmd, requests)
    require(rows == exchange(target, cmd, requests), 'fresh generator process did not replay')
    describe, seeds_row, draws_row, alternate_row, empty_row, violate_row, *fuzz_rows = rows
    restrictions = describe.get('restrictions')
    require(isinstance(restrictions, list) and len(restrictions) == 1, 'expected one restriction')
    restriction, = restrictions
    require(restriction.get('id') == LABEL and restriction.get('kind') == 'budget'
            and isinstance(restriction.get('source'), str) and restriction['source'].startswith('generator_codex.py:'),
            'missing bounded_words budget declaration or source')

    seeds = samples(seeds_row, 8)
    boundary = [unpack(v) for v in seeds]
    require(None not in boundary and len(set(boundary)) == 8, 'expected distinct in-domain seeds')
    lists, keys = zip(*boundary)
    require(() in lists and max(map(len, lists)) == 16 and 0 in keys and MAX_WORD in keys
            and any(MAX_WORD in xs for xs in lists) and any(len(xs) != len(set(xs)) for xs in lists)
            and any(any(a > b for a, b in zip(xs, xs[1:])) for xs in lists)
            and any(k in xs for xs, k in boundary) and any(k not in xs for xs, k in boundary),
            'seeds omitted a length, u32, order, duplicate, or membership boundary')
    draws, alternate = samples(draws_row, 64), samples(alternate_row, 64)
    for batch in (draws, alternate):
        pairs = [unpack(v) for v in batch]
        require(None not in pairs, 'generate returned an out-of-domain draw')
        lists, keys = zip(*pairs)
        require(len(set(lists)) > 1 and len(set(keys)) > 1, 'generated lists and keys must both vary')
    require(draws != alternate and empty_row == {'samples': []}, 'generate ignored seed or count')
    witness, = samples(violate_row, 1)
    broken = unpack(witness, max_len=17)
    require(broken is not None and len(broken[0]) == 17, 'expected one-element-over-budget witness')

    malformed = [{'list': []}, {'tuple': [{'list': []}, {'int': 0}]},
                 {'tuple': [{'list': [{'int': '01'}]}, {'int': '0'}]},
                 {'tuple': [{'list': []}, {'int': '-1'}]}, {'tuple': [{'list': []}, {'int': '4294967296'}]},
                 {'tuple': [{'list': [], 'other': []}, {'int': '0'}]},
                 {'tuple': [{'list': []}, {'int': '0', 'other': ''}]}]
    probes = [*seeds, *draws, witness, *malformed]
    checks = exchange(target, cmd, [{'op': 'check', 'unit': UNIT, 'value': v} for v in probes])
    for v, row in zip(probes, checks, strict=True):
        expected = unpack(v) is not None
        require(row == {'holds': {LABEL: expected}} and row['holds'][LABEL] is expected,
                f'wrong check result for {v!r}: {row!r}')
    invalid = [{'op': 'fuzz', 'unit': UNIT, 'data': s} for s in ('0', 'AA', 'xx')]
    invalid += [{'op': 'seeds', 'unit': 'unknown'}, {'op': 'violate', 'unit': UNIT, 'restriction': 'unknown'}]
    for reply in exchange(target, cmd, invalid):
        require(isinstance(reply, dict) and reply.keys() == {'protocol_error'} and isinstance(reply['protocol_error'], str),
                'invalid generator request was not rejected')

    require(cmd[-1].endswith('.py'), 'expected Python generator script as the final sandbox argument')
    oracle = exchange(target, [*cmd[:-1], '-c', SDK_REPLAY, cmd[-1]], bufs)
    accepted = check_fuzz(fuzz_rows, oracle)
    return {'seeds': len(seeds), 'draws': len(draws) + len(alternate), 'buffers': len(bufs), 'accepted': accepted,
            'sdk_byte_replay': 'matched', 'replay': 'pass', 'restriction': LABEL}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--target', type=Path, required=True)
    parser.add_argument('--generator', required=True)
    args = parser.parse_args()
    with (args.target / 'diffo.toml').open('rb') as f:
        config = tomllib.load(f)
    require([entry['name'] for entry in config['unit']] == [UNIT], 'wrong unit for word generator')
    print(json.dumps(qualify(args.target, config['generators'][args.generator])))


if __name__ == '__main__':
    main()
