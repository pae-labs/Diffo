"""Bridge Diffo JSONL to one persistent native text worker in an isolated filesystem."""

import binascii
import json
from pathlib import Path
import re
import subprocess
import sys


# Allow two hex digits per byte of diffo-core's 8 MiB JSONL reply limit.
MAX_FRAME = 2 * (8 * 1024 * 1024) + 2
SOME_FRAME = re.compile(rb'\+([0-9a-f]*)\n')


def decode_frame(frame: bytes) -> str | None:
    if frame == b'-\n':
        return None
    match = SOME_FRAME.fullmatch(frame)
    if match is None:
        raise ValueError('expected a complete - or +lowercase-hex native frame')
    return binascii.unhexlify(match[1]).decode('utf-8')


def sandbox(binary: Path) -> list[str]:
    return ['bwrap', '--die-with-parent', '--new-session', '--unshare-all', '--clearenv',
            '--ro-bind', '/usr/lib', '/usr/lib', '--symlink', 'usr/lib', '/lib',
            '--ro-bind-try', '/usr/lib64', '/usr/lib64', '--symlink', 'usr/lib64', '/lib64',
            '--ro-bind', str(binary), '/worker', '--dev', '/dev', '--proc', '/proc',
            '--tmpfs', '/tmp', '--chdir', '/tmp', '--setenv', 'HOME', '/tmp', '/worker']


def handle(side: str, worker: subprocess.Popen, request: dict) -> dict:
    if not isinstance(request, dict):
        return {'protocol_error': 'expected an object'}
    op = request.get('op')
    if op not in ('echo', 'run', 'check_q'):
        return {'protocol_error': 'unknown operation'}
    if op != 'echo' and request.get('theorem') != 'observation':
        return {'protocol_error': 'unknown theorem'}
    if op == 'check_q':
        if side != 'lean':
            return {'protocol_error': 'check_q is only available on the Lean side'}
        return {'q': 'unchecked', 'why': 'observation only; no theorem conclusion supplied'}
    value = request.get('value')
    if not isinstance(value, dict) or value.keys() != {'str'} or not isinstance(value['str'], str):
        return {'rejected': 'setup' if side == 'original' else 'type'}
    text = value['str']
    if len(text) > 16 or any(not (' ' <= c <= '~' or c in 'é界🙂') for c in text):
        return {'rejected': 'budget' if side == 'original' else 'precondition'}

    worker.stdin.write((b'e' if op == 'echo' else b'r') + text.encode('utf-8') + b'\n')
    worker.stdin.flush()
    frame = worker.stdout.readline(MAX_FRAME + 1)
    if len(frame) > MAX_FRAME:
        raise ValueError('native frame exceeded transport limit')
    result = decode_frame(frame)
    if op == 'echo' and result is None:
        raise ValueError('native echo returned None instead of text')
    return {'ok': {'none': None} if result is None else {'str': result}}


def serve(side: str) -> None:
    binary = Path(__file__).resolve().parent / 'build' / f'{side}-worker'
    with subprocess.Popen(sandbox(binary), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          env={'PATH': '/usr/bin:/bin'}) as worker:
        try:
            for line in sys.stdin.buffer:
                try:
                    request = json.loads(line.decode('utf-8'))
                except ValueError:
                    answer = {'protocol_error': 'expected UTF-8 JSON'}
                else:
                    answer = handle(side, worker, request)
                print(json.dumps(answer, separators=(',', ':')), flush=True)
            worker.stdin.close()
            if worker.stdout.read(1):
                raise ValueError('unsolicited native output after last request')
            if worker.wait() != 0:
                raise ValueError(f'native process exited with status {worker.returncode}')
        finally:
            if worker.poll() is None:
                worker.kill()


if __name__ == '__main__':
    if len(sys.argv) != 2 or sys.argv[1] not in ('original', 'lean'):
        sys.exit('usage: text_worker.py original|lean')
    try:
        serve(sys.argv[1])
    except (OSError, ValueError) as error:
        sys.exit(f'{sys.argv[1]} adapter: {error}')
