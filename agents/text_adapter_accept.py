"""Accept the manifest workers against their separate direct executions, not each other."""

import asyncio
import json
from pathlib import Path
import tomllib


SIDES = ('original', 'lean')
THEOREM = 'observation'
MAX_REPLY = 8 * 1024 * 1024  # diffo-core's JSONL transport ceiling


def _result(text: str | None) -> dict:
    return {'ok': {'none': None} if text is None else {'str': text}}


def _distinct_fields(pairs):
    result = {}
    for key, value in pairs:
        if key in result:
            raise ValueError(f'duplicate reply key {key!r}')
        result[key] = value
    return result


async def _session(target, command, side, probes, direct, order):
    proc = await asyncio.create_subprocess_exec(*command, cwd=target, stdin=asyncio.subprocess.PIPE,
                                                stdout=asyncio.subprocess.PIPE, limit=MAX_REPLY)

    async def request(op, value, **fields):
        message = {'op': op, 'value': value, **fields}
        if op != 'echo':
            message['theorem'] = THEOREM
        proc.stdin.write(json.dumps(message).encode('ascii') + b'\n')
        try:
            await proc.stdin.drain()
            frame = await proc.stdout.readline()
            if not frame.endswith(b'\n'):
                raise ValueError('missing complete JSONL reply')
            return json.loads(frame.decode('utf-8'), object_pairs_hook=_distinct_fields)
        except (ValueError, OSError) as exc:
            raise ValueError(f'{side} {op} on {value!r}: {exc}') from exc

    async def expect(op, value, expected):
        reply = await request(op, value)
        if reply != expected:
            raise ValueError(f'{side} {op} on {value!r}: expected {expected!r}, got {reply!r}')
        return reply

    observed = [None] * len(probes)
    try:
        for i in order:
            value = {'str': probes[i]}
            await expect('echo', value, {'ok': value})
            answer = await expect('run', value, _result(direct[side][i]))
            observed[i] = answer['ok'].get('str')
            if side == 'lean':
                q = await request('check_q', value, output=_result(direct['original'][i]))
                if (not isinstance(q, dict) or q.get('q') != 'unchecked' or q.keys() - {'q', 'why'}
                        or ('why' in q and not isinstance(q['why'], str))):
                    raise ValueError(f'{side} check_q on {value!r}: expected unchecked, got {q!r}')
        for invalid in ('x' * 17, '\n', '☃'):
            await expect('run', {'str': invalid},
                         {'rejected': 'budget' if side == 'original' else 'precondition'})
        await expect('run', {'int': '0'}, {'rejected': 'setup' if side == 'original' else 'type'})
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
                pass  # The worker exited between checking its return code and signaling it.
            # Drain any buffered oversized/unsolicited frame before waiting for exit.
            await proc.communicate()


def accept(target: Path, probes: list[str], direct: dict) -> dict:
    if not probes or any(not isinstance(text, str) for text in probes):
        raise ValueError('acceptance requires at least one text probe')
    for side in SIDES:
        results = direct.get(side)
        if (not isinstance(results, list) or len(results) != len(probes)
                or any(x is not None and not isinstance(x, str) for x in results)):
            raise ValueError(f'{side}: need one direct optional-text answer per probe')
    with (target / 'diffo.toml').open('rb') as f:
        manifest = tomllib.load(f)
    observed = {}
    sides = {}
    for side in SIDES:
        command = manifest[side]['run']
        if not isinstance(command, list) or not command or not all(isinstance(x, str) for x in command):
            raise ValueError(f'{side}: expected a manifest run command array')
        indexes = range(len(probes))
        for order in (indexes, reversed(indexes)):
            try:
                answers = asyncio.run(asyncio.wait_for(
                    _session(target, command, side, probes, direct, order), timeout=30))
            except (OSError, TimeoutError) as exc:
                raise ValueError(f'{side}: manifest worker failed or timed out: {exc}') from exc
            if side in observed and observed[side] != answers:
                raise ValueError(f'{side}: fresh-process run was not deterministic')
            observed[side] = answers
        sides[side] = {'command': command, 'direct_probes_matched': len(probes), 'fresh_processes': 2,
                       'echo': 'matched', 'budget': 'rejected', 'wrong_type': 'rejected'}
    mismatches = [{'input': s, 'original': orig, 'lean': lean}
                  for s, orig, lean in zip(probes, observed['original'], observed['lean']) if orig != lean]
    return {'accepted': True, 'probes': len(probes), 'sides': sides, 'theorem': 'unchecked',
            'mismatch_count': len(mismatches), 'mismatches': mismatches}
