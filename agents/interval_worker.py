"""Bridge tagged interval sequences to one sandboxed native JSONL process."""

import json
from pathlib import Path
import re
import subprocess
import sys


LIMIT = 8
ENDPOINT = 127
MAX_FRAME = 16 * 1024  # A full eight-step trace of eight signed-byte pairs fits in 1 KiB.
DECIMAL = re.compile(r'0|-?[1-9][0-9]*')


class DomainError(ValueError):
    """A well-typed input exceeds the generator budget."""


def distinct(pairs):
    result = dict(pairs)
    if len(result) != len(pairs):
        raise ValueError('duplicate JSON key')
    return result


def field(node, tag):
    if not isinstance(node, dict) or node.keys() != {tag}:
        raise ValueError(f'expected a single {tag} tag')
    return node[tag]


def endpoint(node):
    text = field(node, 'int')
    if not isinstance(text, str) or not DECIMAL.fullmatch(text):
        raise ValueError('expected a canonical signed decimal string')
    if len(text) > 4 or not -ENDPOINT <= (n := int(text)) <= ENDPOINT:
        raise DomainError('endpoint outside [-127, 127]')
    return n


def sequence(value):
    pairs = field(value, 'list')
    if not isinstance(pairs, list):
        raise ValueError('expected a list')
    if len(pairs) > LIMIT:
        raise DomainError('too many insertions')
    seq = []
    for tagged in pairs:
        pair = field(tagged, 'tuple')
        if not isinstance(pair, list) or len(pair) != 2:
            raise ValueError('expected an ordered pair of endpoints')
        seq.append((endpoint(pair[0]), endpoint(pair[1])))
    return seq


def tagged_pair(lo, hi):
    return {'tuple': [{'int': str(lo)}, {'int': str(hi)}]}


def native_result(frame, count):
    if len(frame) > MAX_FRAME or not frame.endswith(b'\n'):
        raise ValueError('incomplete or oversized native observation')
    trace = json.loads(frame.decode('ascii'))
    if not isinstance(trace, list) or len(trace) != count:
        raise ValueError('expected one observed step per insertion')
    tagged = []
    for entry in trace:
        if not isinstance(entry, list) or len(entry) != 2:
            raise ValueError('expected a [changed, ranges] step')
        changed, ranges = entry
        if type(changed) is not bool or not isinstance(ranges, list):
            raise ValueError('expected a boolean and a range list')
        pairs = []
        for pair in ranges:
            if not isinstance(pair, list) or len(pair) != 2 or not all(type(i) is int for i in pair):
                raise ValueError('expected a native integer pair')
            # Preserve even overlapping, reversed, duplicate, or out-of-domain output ranges.
            pairs.append(tagged_pair(*pair))
        tagged.append({'tuple': [{'bool': changed}, {'list': pairs}]})
    return {'ok': {'list': tagged}}


def handle(side, worker, request, *, decode=sequence, result=native_result):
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
    try:
        seq = decode(request.get('value'))
    except DomainError:
        return {'rejected': 'budget' if side == 'original' else 'precondition'}
    except ValueError:
        return {'rejected': 'setup' if side == 'original' else 'type'}
    if op == 'echo':
        return {'ok': request['value']}
    worker.stdin.write(json.dumps(seq, separators=(',', ':')).encode('ascii') + b'\n')
    worker.stdin.flush()
    return result(worker.stdout.readline(MAX_FRAME + 1), len(seq))


def lean_runtime_mounts(build):
    # This adapter ships standalone under python -IB. Match the installed
    # toolchain/package receipt used by the other interpreted Lean workers.
    manifest = build / 'lean-runtime.json'
    if not manifest.exists():
        return []
    runtime = json.loads(manifest.read_bytes(), object_pairs_hook=distinct)
    if (not isinstance(runtime, dict) or runtime.keys() != {'toolchain', 'packages'}
            or not isinstance(runtime['toolchain'], str) or not isinstance(runtime['packages'], dict)):
        raise ValueError('invalid Lean runtime mount receipt')
    root = Path(runtime['toolchain'])
    if not root.is_absolute() or not (root/'bin/lean').is_file() or not (root/'lib/lean/Init.olean').is_file():
        raise ValueError('expected an installed Lean toolchain')
    mounts = ['--ro-bind', str(root), '/lean', '--ro-bind', str(build), '/build',
              '--ro-bind', str(Path('/bin/sh').resolve()), '/bin/sh']
    for name, path in runtime['packages'].items():
        if not re.fullmatch(r'[A-Za-z0-9_-]+', name) or not isinstance(path, str):
            raise ValueError('invalid Lean package mount')
        source = Path(path)
        if not source.is_absolute() or source.parts[-4:] != ('.lake', 'build', 'lib', 'lean') or not source.is_dir():
            raise ValueError('expected a Lean package build library')
        mounts.extend(['--ro-bind', str(source), f'/packages/{name}'])
    return mounts


def serve(side, *, handler=handle, python_original=False):
    build = Path(__file__).resolve().parent / 'build'
    mounts = lean_runtime_mounts(build) if side == 'lean' else []
    if python_original and side == 'original':
        python = '/usr/bin/python3'
        mounts = ['--ro-bind', str(build), '/build', '--ro-bind', str(Path(python).resolve(strict=True)), python]
        executable = [python, '-IB', '-S', '/build/worker.py']
    else:
        mounts += ['--ro-bind', str(build / f'{side}-worker'), '/worker']
        executable = ['/worker']
    cmd = ['bwrap', '--die-with-parent', '--new-session', '--unshare-all', '--clearenv',
           '--ro-bind', '/usr/lib', '/usr/lib', '--symlink', 'usr/lib', '/lib',
           '--ro-bind-try', '/usr/lib64', '/usr/lib64', '--symlink', 'usr/lib64', '/lib64',
           *mounts, '--dev', '/dev', '--proc', '/proc',
           '--tmpfs', '/tmp', '--chdir', '/tmp', '--setenv', 'HOME', '/tmp', *executable]
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE, env={'PATH': '/usr/bin:/bin'}) as worker:
        try:
            for line in sys.stdin.buffer:
                try:
                    msg = json.loads(line.decode('utf-8'), object_pairs_hook=distinct)
                except ValueError:
                    reply = {'protocol_error': 'expected unambiguous UTF-8 JSON'}
                else:
                    reply = handler(side, worker, msg)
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
        sys.exit('usage: interval_worker.py original|lean')
    try:
        serve(sys.argv[1])
    except (OSError, ValueError) as exc:
        sys.exit(f'{sys.argv[1]} adapter: {exc}')
