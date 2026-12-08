"""Qualify each interval adapter against its own direct per-step native observations."""

import asyncio
import json
from pathlib import Path
import tomllib

from interval_input.check import invalid_inputs
from interval_worker import ENDPOINT, LIMIT, MAX_FRAME
from text_adapter_accept import MAX_REPLY, SIDES, THEOREM, _distinct_fields


PROBES = [
    [], [(0, 0)], [(4, -4)], [(-127, 127), (-127, 127)],
    [(5, 7), (-7, -5), (0, 0)], [(1, 2), (4, 5), (3, 3)],
    [(-2, 4), (0, 2), (4, 8), (-5, -2)],
    [(127, 127), (-127, -127), (-126, 126)],
    [(3, -3), (-1, 1), (2, -2), (-1, 1)],
    [(x, x) for x in (7, -7, 5, -5, 3, -3, 1, -1)],
]


def _pair(a, b):
    return {'tuple': [{'int': str(a)}, {'int': str(b)}]}


def value(seq):
    if not isinstance(seq, list) or len(seq) > LIMIT:
        raise ValueError('expected a list of at most eight insertions')
    pairs = []
    for p in seq:
        if (not isinstance(p, tuple) or len(p) != 2
                or any(type(n) is not int or not -ENDPOINT <= n <= ENDPOINT for n in p)):
            raise ValueError('expected an ordered pair of endpoints in [-127, 127]')
        pairs.append(_pair(*p))
    return {'list': pairs}


def answer(raw):
    if not isinstance(raw, str) or len(raw) >= MAX_FRAME or '\n' in raw:
        raise ValueError('expected a bounded native JSON observation string')
    steps = json.loads(raw)
    if not isinstance(steps, list) or len(steps) > LIMIT:
        raise ValueError('expected a trace of up to eight steps')
    encoded = []
    for s in steps:
        if (not isinstance(s, list) or len(s) != 2 or type(s[0]) is not bool or not isinstance(s[1], list)):
            raise ValueError('expected a [changed, ranges] step')
        ranges = s[1]
        if any(not isinstance(r, list) or len(r) != 2 or any(type(n) is not int for n in r) for r in ranges):
            raise ValueError('expected native integer endpoint pairs')
        encoded.append({'tuple': [{'bool': s[0]}, {'list': [_pair(*r) for r in ranges]}]})
    return {'ok': {'list': encoded}}


async def _session(target, command, side, inputs, expected, order, invalid):
    proc = await asyncio.create_subprocess_exec(*command, cwd=target, stdin=asyncio.subprocess.PIPE,
                                                stdout=asyncio.subprocess.PIPE, limit=MAX_REPLY)

    async def request(op, v, **extra):
        msg = {'op': op, 'value': v, **extra}
        if op != 'echo':
            msg['theorem'] = THEOREM
        try:
            proc.stdin.write(json.dumps(msg).encode('ascii') + b'\n')
            await proc.stdin.drain()
            line = await proc.stdout.readline()
            if not line.endswith(b'\n'):
                raise ValueError('missing complete JSONL reply')
            return json.loads(line.decode('utf-8'), object_pairs_hook=_distinct_fields)
        except (ValueError, OSError) as exc:
            raise ValueError(f'{side} {op} on {v!r}: {exc}') from exc

    async def expect(op, v, want):
        got = await request(op, v)
        # Python would otherwise accept a JSON 0/1 in place of a boolean flag.
        if json.dumps(got, sort_keys=True) != json.dumps(want, sort_keys=True):
            raise ValueError(f'{side} {op} on {v!r}: expected {want!r}, got {got!r}')
        return got

    observed = [None] * len(inputs)
    checks = [None] * len(inputs) if side == 'lean' else []
    try:
        for i in order:
            v = inputs[i]
            await expect('echo', v, {'ok': v})
            observed[i] = await expect('run', v, expected[side][i])
            if side == 'lean':
                q = await request('check_q', v, output=expected['original'][i])
                if (not isinstance(q, dict) or q.get('q') != 'unchecked' or q.keys() - {'q', 'why'}
                        or ('why' in q and not isinstance(q['why'], str))):
                    raise ValueError(f'{side} check_q on {v!r}: expected unchecked, got {q!r}')
                checks[i] = q
        outside, malformed = invalid
        for v in outside:
            await expect('run', v, {'rejected': 'budget' if side == 'original' else 'precondition'})
        for v in malformed:
            await expect('run', v, {'rejected': 'setup' if side == 'original' else 'type'})
        proc.stdin.close()
        if await proc.stdout.read(1):
            raise ValueError(f'{side}: unsolicited reply after last request')
        if await proc.wait() != 0:
            raise ValueError(f'{side}: manifest worker exited with status {proc.returncode}')
        return observed, checks
    finally:
        if proc.returncode is None:
            try:
                proc.kill()
            except ProcessLookupError:
                pass  # Already exited.
            await proc.communicate()


def accept(target: Path, probes, direct):
    inputs = [value(seq) for seq in probes]
    if not inputs:
        raise ValueError('expected nonempty interval probe set')
    expected = {}
    for side in SIDES:
        raw = direct.get(side)
        if not isinstance(raw, list) or len(raw) != len(inputs):
            raise ValueError(f'{side}: expected one independent native result per probe')
        expected[side] = [answer(row) for row in raw]
        if any(len(row['ok']['list']) != len(v['list']) for row, v in zip(expected[side], inputs, strict=True)):
            raise ValueError(f'{side}: expected one direct step per insertion')
    return qualify_sessions(target, inputs, direct, expected, invalid_inputs(), 'interval-set-trace')


def qualify_sessions(target, inputs, direct, expected, invalid, abi):
    with (target / 'diffo.toml').open('rb') as f:
        manifest = tomllib.load(f)
    sides = {}
    for side in SIDES:
        cmd = manifest[side]['run']
        if not isinstance(cmd, list) or not cmd or not all(isinstance(arg, str) for arg in cmd):
            raise ValueError(f'{side}: expected a manifest run command array')
        indices = range(len(inputs))
        for order in (indices, reversed(indices)):
            try:
                observed, checks = asyncio.run(asyncio.wait_for(
                    _session(target, cmd, side, inputs, expected, order, invalid), 30))
            except (OSError, TimeoutError) as exc:
                raise ValueError(f'{side}: manifest worker failed or timed out: {exc}') from exc
        sides[side] = {'command': cmd, 'raw_direct': direct[side], 'observed': observed,
                       'direct_probes_matched': len(inputs), 'fresh_processes': 2,
                       'echo': 'matched', 'budget': 'rejected', 'wrong_type': 'rejected'}
        if side == 'lean':
            sides[side]['check_q'] = checks
    mismatches = [{'input': v, 'original': a, 'lean': b, 'original_raw': direct['original'][i],
                   'lean_raw': direct['lean'][i]}
                  for i, (v, a, b) in enumerate(zip(inputs, sides['original']['observed'],
                                                      sides['lean']['observed'], strict=True)) if a != b]
    return {'accepted': True, 'abi': abi, 'probes': len(inputs), 'inputs': inputs,
            'sides': sides, 'theorem': 'unchecked', 'mismatch_count': len(mismatches), 'mismatches': mismatches}
