"""Check each manifest worker against its own native execution before comparing word bits."""

import asyncio
import json
from pathlib import Path
import tomllib

from text_adapter_accept import SIDES, THEOREM, _distinct_fields
from word_worker import MAX_WORD, abi_types, answer, validate_raw, value, wire_args


async def _session(target, command, side, probes, direct, order):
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
                raise ValueError('missing complete JSON reply')
            return json.loads(row.decode('utf-8'), object_pairs_hook=_distinct_fields)
        except (ValueError, OSError) as exc:
            raise ValueError(f'{side} {op} on {v!r}: {exc}') from exc

    async def expect(op, v, expected):
        actual = await request(op, v)
        if actual != expected:
            raise ValueError(f'{side} {op} on {v!r}: expected {expected!r}, got {actual!r}')
        return actual

    observed = [None] * len(probes)
    try:
        for i in order:
            v = probes[i]
            await expect('echo', v, {'ok': v})
            row = await expect('run', v, answer(direct[side][i]))
            observed[i] = int(row['ok']['int'])
            if side == 'lean':
                q = await request('check_q', v, output=answer(direct['original'][i]))
                if (not isinstance(q, dict) or q.get('q') != 'unchecked' or q.keys() - {'q', 'why'}
                        or ('why' in q and not isinstance(q['why'], str))):
                    raise ValueError(f'{side} check_q on {v!r}: expected unchecked, got {q!r}')
        for invalid in (value([0] * 17, 0), value([], -1), value([MAX_WORD + 1], 0)):
            await expect('run', invalid, {'rejected': 'budget' if side == 'original' else 'precondition'})
        for malformed in ({'list': []}, {'tuple': [{'list': []}, {'int': '01'}]}):
            await expect('run', malformed, {'rejected': 'setup' if side == 'original' else 'type'})
        proc.stdin.close()
        if await proc.stdout.read(1):
            raise ValueError(f'{side}: unexpected output after final reply')
        if await proc.wait() != 0:
            raise ValueError(f'{side}: manifest worker exited with status {proc.returncode}')
        return observed
    finally:
        if proc.returncode is None:
            try:
                proc.kill()
            except ProcessLookupError:
                pass  # Process exited before the kill.
            await proc.communicate()


def accept(target: Path, probes: list[tuple[list[int], int]], direct: dict) -> dict:
    if not probes:
        raise ValueError('at least one word probe is required')
    tagged = []
    for xs, key in probes:
        if type(xs) is not list or type(key) is not int or any(type(x) is not int for x in xs):
            raise ValueError('expected (list[int], int) probe')
        v = value(xs, key)
        wire_args(v)  # Validate the entire probe before starting either manifest worker.
        tagged.append(v)
    kinds = abi_types(target)
    with (target / 'diffo.toml').open('rb') as f:
        manifest = tomllib.load(f)
    sides = {}
    for side in SIDES:
        raw = direct.get(side)
        if not isinstance(raw, list) or len(raw) != len(probes):
            raise ValueError(f'{side}: need one raw native result per probe')
        for n in raw:
            validate_raw(n, kinds[side])
        command = manifest[side]['run']
        if not isinstance(command, list) or not command or not all(isinstance(arg, str) for arg in command):
            raise ValueError(f'{side}: expected manifest run command array')
        observed = None
        indexes = range(len(tagged))
        for order in (indexes, reversed(indexes)):
            try:
                fresh = asyncio.run(asyncio.wait_for(_session(target, command, side, tagged, direct, order), 30))
            except (OSError, TimeoutError) as exc:
                raise ValueError(f'{side}: manifest worker failed or timed out: {exc}') from exc
            if observed is not None and fresh != observed:
                raise ValueError(f'{side}: fresh process did not replay')
            observed = fresh
        sides[side] = {'command': command, 'raw_type': kinds[side], 'raw_direct': raw,
                       'word_bits': observed, 'direct_probes_matched': len(probes), 'fresh_processes': 2,
                       'echo': 'matched', 'budget': 'rejected', 'wrong_type': 'rejected'}
    mismatches = [{'input': tagged[i], 'original': a, 'lean': b,
                   'original_raw': direct['original'][i], 'lean_raw': direct['lean'][i]}
                  for i, (a, b) in enumerate(zip(sides['original']['word_bits'], sides['lean']['word_bits'], strict=True))
                  if a != b]
    return {'accepted': True, 'probes': len(tagged), 'inputs': tagged, 'sides': sides, 'theorem': 'unchecked',
            'mismatch_count': len(mismatches), 'mismatches': mismatches}
