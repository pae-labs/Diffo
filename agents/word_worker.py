"""Bridge tagged (list[u32], u32) requests to a persistent native word worker."""

import json
from pathlib import Path
import re
import subprocess
import sys


MAX_WORD = 2**32 - 1
LIMIT = 16
BOUNDS = {'i32': (-2**31, 2**31 - 1), 'u32': (0, MAX_WORD)}
DECIMAL = re.compile(r'0|-?[1-9][0-9]*')
NATIVE_INT = re.compile(rb'(0|-?[1-9][0-9]{0,9})\n')
# Longest legal frame: key and 16 elements, 10 digits and a separator each.
MAX_FRAME = (LIMIT + 1) * 11


def sandbox(binary: Path) -> list[str]:
    return ['bwrap', '--die-with-parent', '--new-session', '--unshare-all', '--clearenv',
            '--ro-bind', '/usr/lib', '/usr/lib', '--symlink', 'usr/lib', '/lib',
            '--ro-bind-try', '/usr/lib64', '/usr/lib64', '--symlink', 'usr/lib64', '/lib64',
            '--ro-bind', str(binary), '/worker', '--dev', '/dev', '--proc', '/proc',
            '--tmpfs', '/tmp', '--chdir', '/tmp', '--setenv', 'HOME', '/tmp', '/worker']


def abi_types(target: Path) -> dict:
    with (target / 'word-abi.json').open() as f:
        abi = json.load(f)
    if (not isinstance(abi, dict) or abi.keys() != {'original_result', 'lean_result'}
            or abi['original_result'] not in ('i32', 'u32') or abi['lean_result'] != 'u32'):
        raise ValueError('invalid native word ABI; expected i32/u32 original and u32 Lean result')
    return {'original': abi['original_result'], 'lean': abi['lean_result']}


def value(xs, key):
    return {'tuple': [{'list': [{'int': str(x)} for x in xs]}, {'int': str(key)}]}


def answer(raw: int) -> dict:
    return {'ok': {'int': str(raw & MAX_WORD)}}


def validate_raw(raw, kind):
    lo, hi = BOUNDS[kind]
    if type(raw) is not int or not lo <= raw <= hi:
        raise ValueError(f'{raw!r} is not a native {kind} result')
    return raw


def native_result(frame: bytes, kind: str) -> int:
    match = NATIVE_INT.fullmatch(frame)
    if match is None:
        raise ValueError('expected one canonical native decimal followed by LF')
    return validate_raw(int(match[1]), kind)


class DomainError(ValueError):
    pass


def _field(node, tag):
    if not isinstance(node, dict) or node.keys() != {tag}:
        raise ValueError(f'expected a single {tag} tag')
    return node[tag]


def _word(node):
    text = _field(node, 'int')
    if not isinstance(text, str) or DECIMAL.fullmatch(text) is None:
        raise ValueError('expected canonical integer string')
    if text.startswith('-') or len(text) > 10 or int(text) > MAX_WORD:
        raise DomainError('expected u32')
    return text


def wire_args(v):
    pair = _field(v, 'tuple')
    if not isinstance(pair, list) or len(pair) != 2:
        raise ValueError('expected a pair')
    xs = _field(pair[0], 'list')
    if not isinstance(xs, list):
        raise ValueError('expected a list')
    if len(xs) > LIMIT:
        raise DomainError('list exceeds element budget')
    return ' '.join([_word(pair[1]), *map(_word, xs)]).encode('ascii') + b'\n'


def handle(side, kind, worker, request):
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
    v = request.get('value')
    try:
        args = wire_args(v)
    except DomainError:
        return {'rejected': 'budget' if side == 'original' else 'precondition'}
    except ValueError:
        return {'rejected': 'setup' if side == 'original' else 'type'}
    worker.stdin.write((b'e ' if op == 'echo' else b'r ') + args)
    worker.stdin.flush()
    frame = worker.stdout.readline(MAX_FRAME + 1)
    if op == 'echo':
        if frame != args:
            raise ValueError(f'native echo changed the argument frame: {frame!r}')
        return {'ok': v}
    return answer(native_result(frame, kind))


def serve(side):
    target = Path(__file__).resolve().parent
    kind = abi_types(target)[side]
    binary = target / 'build' / f'{side}-worker'
    with subprocess.Popen(sandbox(binary), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          env={'PATH': '/usr/bin:/bin'}) as worker:
        try:
            for line in sys.stdin.buffer:
                try:
                    request = json.loads(line.decode('utf-8'))
                except ValueError:
                    reply = {'protocol_error': 'expected UTF-8 JSON'}
                else:
                    reply = handle(side, kind, worker, request)
                print(json.dumps(reply, separators=(',', ':')), flush=True)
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
        sys.exit('usage: word_worker.py original|lean')
    try:
        serve(sys.argv[1])
    except (OSError, ValueError) as exc:
        sys.exit(f'{sys.argv[1]} adapter: {exc}')
