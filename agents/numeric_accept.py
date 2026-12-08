"""Qualify each manifest adapter against its own independent native observations."""

import asyncio
import json
from pathlib import Path
import tomllib

from numeric_worker import (DIGIT_CAP, I32, INPUTS, JULIA_ERRORS, LEAN_INTEGER_CAP, POSITIVE_F64_BITS, U64,
                            frame_limit, load_abi, output_bounds)
from text_adapter_accept import SIDES, THEOREM, _distinct_fields


def value(args, abi=None):
    if not isinstance(args, tuple) or len(args) not in (1, 2):
        raise ValueError('expected a one- or two-integer probe tuple')
    if abi is None:
        abi = 'i32-f64' if len(args) == 1 else 'u64-bezout'
    bounds = INPUTS.get(abi)
    if bounds is None or len(bounds) != len(args):
        raise ValueError(f'invalid probe shape for {abi}')
    if any(type(n) is not int or not lo <= n <= hi for n, (lo, hi) in zip(args, bounds, strict=True)):
        raise ValueError('invalid numeric probe argument')
    nodes = [{'int': str(n)} for n in args]
    return nodes[0] if len(nodes) == 1 else {'tuple': nodes}


def answer(raw, abi=None, side='original'):
    if not isinstance(raw, str) or len(raw) >= frame_limit(abi, side):
        raise ValueError('expected a canonical numeric observation string')
    if abi == 'julia-int8-pair' and raw.startswith('!'):
        if raw[1:] not in JULIA_ERRORS:
            raise ValueError(f'undeclared Julia exception: {raw!r}')
        return {'error': raw[1:] + ': '}
    parts = raw.split(' ')
    if abi is None:
        abi = 'i32-f64' if len(parts) == 1 else 'u64-bezout'
    bounds = output_bounds(abi, side)
    if bounds is None or len(parts) != len(bounds):
        raise ValueError(f'unexpected native result shape for {abi}')
    nodes = []
    for text, bound in zip(parts, bounds, strict=True):
        if bound is None:
            if len(text) > DIGIT_CAP or any(c not in '0123456789' for c in text):
                raise ValueError('invalid native digit string')
            nodes.append({'str': text})
        else:
            lo, hi = bound
            if len(text) > LEAN_INTEGER_CAP:
                raise ValueError('native integer exceeds the transport limit')
            n = int(text)
            if str(n) != text or not lo <= n <= hi:
                raise ValueError(f'noncanonical or out-of-range native result: {raw!r}')
            nodes.append({'int': text})
    return {'ok': nodes[0] if len(nodes) == 1 else {'tuple': nodes}}


def rejected_probes(abi):
    if abi == 'i32-f64':
        return ([{'int': str(n)} for n in (I32[0] - 1, I32[1] + 1)],
                [{'int': '-0'}, {'tuple': [{'int': '0'}]}])
    if abi == 'f64-digits-out':
        return ([{'int': str(n)} for n in (-1, 0, POSITIVE_F64_BITS[1] + 1, 1 << 63, U64[1])],
                [{'int': '01'}, {'tuple': [{'int': '1'}]}])
    (lo, hi), _ = INPUTS[abi]
    return ([{'tuple': [{'int': str(a)}, {'int': str(b)}]} for a, b in
             [(lo-1, 0), (0, lo-1), (hi+1, 0), (0, hi+1)]],
            [{'int': '0'}, {'tuple': [{'int': '0'}, {'int': '01'}]}])


async def _session(target, command, abi, side, inputs, expected, order):
    proc = await asyncio.create_subprocess_exec(*command, cwd=target, stdin=asyncio.subprocess.PIPE,
                                                stdout=asyncio.subprocess.PIPE, limit=16 * 1024)

    async def request(op, v, **extra):
        msg = {'op': op, 'value': v, **extra}
        if op != 'echo':
            msg['theorem'] = THEOREM
        try:
            proc.stdin.write(json.dumps(msg).encode('ascii') + b'\n')
            await proc.stdin.drain()
            row = await proc.stdout.readline()
            if not row.endswith(b'\n'):
                raise ValueError('missing complete reply')
            return json.loads(row.decode('utf-8'), object_pairs_hook=_distinct_fields)
        except (OSError, ValueError) as exc:
            raise ValueError(f'{side} {op} on {v!r}: {exc}') from exc

    async def expect(op, v, want):
        got = await request(op, v)
        if got != want:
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
        outside, malformed = rejected_probes(abi)
        for v in outside:
            await expect('run', v, {'rejected': 'budget' if side == 'original' else 'precondition'})
        for v in malformed:
            await expect('run', v, {'rejected': 'setup' if side == 'original' else 'type'})
        proc.stdin.close()
        if await proc.stdout.read(1):
            raise ValueError(f'{side}: unsolicited reply after final request')
        if await proc.wait() != 0:
            raise ValueError(f'{side}: worker exited with status {proc.returncode}')
        return observed, checks
    finally:
        if proc.returncode is None:
            try:
                proc.kill()
            except ProcessLookupError:
                pass  # The worker exited before the signal.
            await proc.communicate()


def accept(target: Path, probes, direct):
    abi = load_abi(target)
    inputs = [value(args, abi) for args in probes]
    if not inputs:
        raise ValueError(f'expected nonempty {abi} probe set')
    expected = {}
    for side in SIDES:
        raw = direct.get(side)
        if not isinstance(raw, list) or len(raw) != len(inputs):
            raise ValueError(f'{side}: expected one independent native result for each probe')
        expected[side] = [answer(s, abi, side) for s in raw]
    with (target/'diffo.toml').open('rb') as f:
        manifest = tomllib.load(f)
    sides = {}
    for side in SIDES:
        cmd = manifest[side]['run']
        if not isinstance(cmd, list) or not cmd or not all(isinstance(arg, str) for arg in cmd):
            raise ValueError(f'{side}: expected a manifest run command array')
        indexes = range(len(inputs))
        for order in (indexes, reversed(indexes)):
            try:
                observed, checks = asyncio.run(asyncio.wait_for(
                    _session(target, cmd, abi, side, inputs, expected, order), 30))
            except (OSError, TimeoutError) as exc:
                raise ValueError(f'{side}: manifest worker failed or timed out: {exc}') from exc
        # Both orders had to match the same independent answer at every index.
        sides[side] = {'command': cmd, 'raw_direct': direct[side], 'observed': observed,
                       'direct_probes_matched': len(inputs), 'fresh_processes': 2,
                       'echo': 'matched', 'budget': 'rejected', 'wrong_type': 'rejected'}
        if side == 'lean':
            sides[side]['check_q'] = checks
    mismatches = [{'input': v, 'original': a, 'lean': b, 'original_raw': direct['original'][i],
                   'lean_raw': direct['lean'][i]}
                  for i, (v, a, b) in enumerate(zip(inputs, sides['original']['observed'],
                                                      sides['lean']['observed'], strict=True)) if a != b]
    return {'accepted': True, 'abi': abi, 'probes': len(inputs), 'inputs': inputs, 'sides': sides,
            'theorem': 'unchecked', 'mismatch_count': len(mismatches), 'mismatches': mismatches}
