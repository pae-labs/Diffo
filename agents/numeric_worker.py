"""Bridge tagged numeric requests to one sandboxed, persistent native executable."""

import json
from pathlib import Path
import re
import subprocess
import sys


I8 = (-128, 127)
I32 = (-2**31, 2**31 - 1)
U64 = (0, 2**64 - 1)
I128 = (-2**127, 2**127 - 1)
POSITIVE_F64_BITS = (1, 0x7fefffffffffffff)
DIGIT_CAP = 256
JULIA_ERRORS = ('OverflowError', 'DivideError', 'DomainError', 'InexactError')
INPUTS = {'i32-f64': (I32,), 'u64-bezout': (U64, U64), 'f64-digits-out': (POSITIVE_F64_BITS,),
          'julia-int8-pair': (I8, I8)}
# None denotes the exact digit string, not an integer in decimal notation.
OUTPUTS = {'i32-f64': (U64,), 'u64-bezout': (U64, I128, I128),
           'f64-digits-out': ((0, I32[1]), None, I32), 'julia-int8-pair': (I8,)}
# The Lean carriers here are Nat and Int. A model result that the original's type
# cannot hold is a disagreement to report, not a malformed frame.
UNBOUNDED = (float('-inf'), float('inf'))
LEAN_OUTPUTS = {**OUTPUTS, 'u64-bezout': (UNBOUNDED,) * 3, 'f64-digits-out': ((0, I32[1]), None, UNBOUNDED)}
LEAN_INTEGER_CAP = 1000  # Characters, sign included.
DECIMAL = re.compile(r'0|-?[1-9][0-9]*')
MAX_FRAME = 20 + 1 + 40 + 1 + 40 + 1  # Signed Bezout result triple including LF.


def output_bounds(abi, side):
    return (LEAN_OUTPUTS if side == 'lean' else OUTPUTS).get(abi)


def frame_limit(abi, side='original'):
    if side == 'lean' and UNBOUNDED in (output_bounds(abi, side) or ()):
        return 3 * (LEAN_INTEGER_CAP + 1)  # Either triple, separators and LF included.
    if abi == 'f64-digits-out':
        return 10 + 1 + DIGIT_CAP + 1 + 11 + 1  # Length, digits, signed decpt, LF.
    return MAX_FRAME


def load_abi(target):
    abi = json.loads((target/'numeric-abi.json').read_bytes())
    if (not isinstance(abi, dict) or abi.keys() != {'abi'} or not isinstance(abi['abi'], str)
            or abi['abi'] not in INPUTS):
        raise ValueError('expected a supported numeric ABI')
    return abi['abi']


class DomainError(ValueError):
    """A correctly spelled integer outside its ABI domain."""


def decimal(text, bounds):
    if not isinstance(text, str) or DECIMAL.fullmatch(text) is None:
        raise ValueError('expected a canonical ASCII decimal string')
    lo, hi = bounds
    if len(text) > (LEAN_INTEGER_CAP if bounds is UNBOUNDED else 40) or not lo <= int(text) <= hi:
        raise DomainError(f'integer outside [{lo}, {hi}]')
    return text


def field(node, tag):
    if not isinstance(node, dict) or node.keys() != {tag}:
        raise ValueError(f'expected a single {tag} tag')
    return node[tag]


def wire_args(v, abi):
    bounds = INPUTS[abi]
    if len(bounds) == 1:
        nodes = [v]
    else:
        nodes = field(v, 'tuple')
        if not isinstance(nodes, list) or len(nodes) != len(bounds):
            raise ValueError('expected a pair of arguments')
    args = (decimal(field(n, 'int'), b) for n, b in zip(nodes, bounds, strict=True))
    return (' '.join(args) + '\n').encode('ascii')


def native_result(frame, abi, side='original'):
    if not frame.endswith(b'\n'):
        raise ValueError('expected LF-terminated native result')
    raw = frame[:-1].decode('ascii')
    if abi == 'julia-int8-pair' and raw.startswith('!'):
        if raw[1:] not in JULIA_ERRORS:
            raise ValueError(f'undeclared Julia exception: {raw!r}')
        # Diffo requires "Class: message"; this ABI observes the class only.
        return {'error': raw[1:] + ': '}
    pieces = raw.split(' ')
    bounds = output_bounds(abi, side)
    if len(bounds) != len(pieces):
        raise ValueError(f'wrong native result arity for {abi}')
    parts = []
    for p, b in zip(pieces, bounds, strict=True):
        if b is None:
            if len(p) > DIGIT_CAP or any(c < '0' or c > '9' for c in p):
                raise ValueError('expected a bounded ASCII digit string')
            parts.append({'str': p})
        else:
            parts.append({'int': decimal(p, b)})
    return {'ok': parts[0] if len(parts) == 1 else {'tuple': parts}}


def handle(side, abi, worker, request):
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
        args = wire_args(v, abi)
    except DomainError:
        return {'rejected': 'budget' if side == 'original' else 'precondition'}
    except ValueError:
        return {'rejected': 'setup' if side == 'original' else 'type'}
    worker.stdin.write((b'e ' if op == 'echo' else b'r ') + args)
    worker.stdin.flush()
    frame = worker.stdout.readline(frame_limit(abi, side) + 1)
    if op == 'echo':
        if frame != args:
            raise ValueError(f'native echo changed argument frame: {frame!r}')
        return {'ok': v}
    return native_result(frame, abi, side)


def distinct(pairs):
    obj = dict(pairs)
    if len(obj) != len(pairs):
        raise ValueError('duplicate JSON key')
    return obj


def lean_runtime_mounts(build):
    # Compiled binaries need no extra mounts. An interpreted Lean closure has
    # a trusted build receipt listing the installed toolchain and package oleans.
    manifest = build/'lean-runtime.json'
    if not manifest.exists():
        return []
    runtime = json.loads(manifest.read_bytes(), object_pairs_hook=distinct)
    if (not isinstance(runtime, dict) or runtime.keys() != {'toolchain', 'packages'}
            or not isinstance(runtime['toolchain'], str) or not isinstance(runtime['packages'], dict)):
        raise ValueError('invalid Lean runtime mount receipt')
    root = Path(runtime['toolchain'])
    if (not root.is_absolute() or not (root/'bin/lean').is_file()
            or not (root/'lib/lean/Init.olean').is_file()):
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


def julia_runtime_mounts(build):
    runtime = json.loads((build/'julia-runtime.json').read_bytes(), object_pairs_hook=distinct)
    if not isinstance(runtime, dict) or runtime.keys() != {'root'} or not isinstance(runtime['root'], str):
        raise ValueError('invalid Julia runtime mount receipt')
    root = Path(runtime['root'])
    if (not root.is_absolute() or root == Path('/') or
            not all((root/p).is_file() for p in ('bin/julia', 'lib/libjulia.so', 'lib/julia/sys.so'))):
        raise ValueError('expected an installed Julia runtime')
    return ['--ro-bind', str(root), '/julia', '--ro-bind', str(build), '/build',
            '--ro-bind', str(Path('/bin/sh').resolve()), '/bin/sh']


def serve(side):
    target = Path(__file__).resolve().parent
    abi = load_abi(target)
    binary = target / 'build' / f'{side}-worker'
    mounts = []
    if abi in ('f64-digits-out', 'julia-int8-pair') and side == 'lean':
        mounts = lean_runtime_mounts(binary.parent)
    elif abi == 'julia-int8-pair' and side == 'original':
        mounts = julia_runtime_mounts(binary.parent)
    cmd = ['bwrap', '--die-with-parent', '--new-session', '--unshare-all', '--clearenv',
           '--ro-bind', '/usr/lib', '/usr/lib', '--symlink', 'usr/lib', '/lib',
           '--ro-bind-try', '/usr/lib64', '/usr/lib64', '--symlink', 'usr/lib64', '/lib64',
           *mounts, '--ro-bind', str(binary), '/worker', '--dev', '/dev', '--proc', '/proc',
           '--tmpfs', '/tmp', '--chdir', '/tmp', '--setenv', 'HOME', '/tmp', '/worker']
    with subprocess.Popen(cmd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          env={'PATH': '/usr/bin:/bin'}) as worker:
        try:
            for line in sys.stdin.buffer:
                try:
                    request = json.loads(line.decode('utf-8'), object_pairs_hook=distinct)
                except ValueError:
                    reply = {'protocol_error': 'expected unambiguous UTF-8 JSON'}
                else:
                    reply = handle(side, abi, worker, request)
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
        sys.exit('usage: numeric_worker.py original|lean')
    try:
        serve(sys.argv[1])
    except (OSError, ValueError) as exc:
        sys.exit(f'{sys.argv[1]} adapter: {exc}')
