"""Build a bounded list[u32], u32 ABI from selected, pinned source; never run project builds."""
import hashlib
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
from string import Template
import subprocess
import tempfile

from pair_inventory import MAX_FILE_BYTES, _mask
from text_adapter_build import _compiler_box, _run, _rust_root, _sandbox


_TEMPLATES = Path(__file__).with_name('word_adapters')
_ID = r'[A-Za-z_][A-Za-z0-9_]*'
_LEAN_NAME = rf'{_ID}(?:\.{_ID})*[?!]?'
_RUST = re.compile(rf'pub\s+(?:const\s+)?fn\s+({_ID})\s*\(\s*(?:mut\s+)?{_ID}\s*:\s*'
                   rf'&\s*\[\s*u32\s*\]\s*,\s*(?:mut\s+)?{_ID}\s*:\s*u32\s*,?\s*\)\s*->\s*([iu]32)\s*\{{')
_GO = re.compile(rf'func\s+({_ID})\s*\(\s*{_ID}\s+\[\s*\]\s*uint32\s*,\s*{_ID}\s+uint32\s*,?\s*\)'
                 r'\s*(u?int32)\s*\{')
_LEAN = re.compile(rf'(?:public\s+)?def\s+({_LEAN_NAME})\s*\(\s*{_ID}\s*:\s*(?:List\s+UInt32|'
                   rf'\(\s*List\s+UInt32\s*\))\s*\)\s*\(\s*{_ID}\s*:\s*UInt32\s*\)\s*:\s*UInt32\s*:=')
_PIN = re.compile(r'leanprover/lean4:v(\d+\.\d+\.\d+(?:-rc\d+)?)')


def _blob(project, revision, path, *, max_bytes=MAX_FILE_BYTES):
    """Read one regular file by object ID, bypassing worktree, filters and repository scripts."""
    if (not re.fullmatch(r'(?:[a-f0-9]{40}|[a-f0-9]{64})', revision) or PurePosixPath(path).is_absolute()
            or '..' in PurePosixPath(path).parts):
        raise ValueError('invalid pinned source coordinates')
    env = {'PATH': os.defpath, 'GIT_ALLOW_PROTOCOL': '', 'GIT_NO_LAZY_FETCH': '1', 'GIT_TERMINAL_PROMPT': '0'}
    git = ['git', '--no-replace-objects', '--literal-pathspecs', '-C', os.fspath(project)]

    def read(*args):
        return subprocess.check_output([*git, *args], env=env, timeout=15)

    row = read('ls-tree', '-zl', revision, '--', path)
    if not row:
        return None
    meta, name = row.removesuffix(b'\0').split(b'\t', 1)
    mode, kind, oid, size = meta.split()
    if (name != os.fsencode(path) or mode not in (b'100644', b'100755') or kind != b'blob'
            or int(size) > max_bytes):
        raise ValueError(f'not a regular bounded pinned blob: {path}')
    return read('cat-file', 'blob', oid.decode()), oid.decode()


def _selected(project, catalog, request, languages, *, max_bytes=MAX_FILE_BYTES):
    matches = [entry for entry in catalog['endpoints'] if entry['id'] == request['id']]
    if len(matches) != 1 or matches[0]['language'] not in languages:
        raise ValueError(f'missing or ambiguous inventory endpoint: {request["id"]}')
    entry = matches[0]
    blob = _blob(project, catalog['revision'], entry['path'], max_bytes=max_bytes)
    if blob is None:
        raise ValueError(f'missing pinned blob: {entry["path"]}')
    data, oid = blob
    source = data.decode('utf-8')
    # A source may start after other code on its original line (e.g. an inline Rust module).
    lines = source.split('\n', entry['line'])
    if entry['line'] < 1 or len(lines) < entry['line']:
        raise ValueError(f'invalid pinned source line: {entry["id"]}')
    tail = '\n'.join(lines[entry['line'] - 1:])
    pos = tail.find(entry['source'])
    if not entry['source'] or pos < 0 or '\n' in tail[:pos]:
        raise ValueError(f'declaration differs from pinned source: {entry["id"]}')
    provenance = {key: entry[key] for key in ('id', 'language', 'path', 'line', 'name')}
    provenance.update(blob_oid=oid, blob_sha256=hashlib.sha256(data).hexdigest(),
                      source_sha256=hashlib.sha256(entry['source'].encode()).hexdigest())
    return entry, source, provenance


def _toolchain(project, revision, lean_path):
    for directory in PurePosixPath(lean_path).parents:
        name = str(directory / 'lean-toolchain')
        blob = _blob(project, revision, name)
        if blob is not None:
            data, oid = blob
            pin = data.decode('ascii').strip()
            match = _PIN.fullmatch(pin)
            if not match:
                raise ValueError(f'unsupported pinned Lean toolchain in {name}: {pin!r}')
            root = (Path(os.environ.get('ELAN_HOME', Path.home() / '.elan')) / 'toolchains' /
                    pin.replace('/', '--').replace(':', '---')).resolve()
            if not all((root / 'bin' / tool).is_file() for tool in ('lean', 'leanc')):
                raise ValueError(f'requires installed {pin}; no downloads or version substitution')
            return root, pin, match[1], {'path': name, 'blob_oid': oid, 'sha256': hashlib.sha256(data).hexdigest()}
    raise ValueError(f'no pinned lean-toolchain above {lean_path}')


def _render(ext, **values):
    return Template((_TEMPLATES / f'Worker.{ext}.in').read_text(encoding='utf-8')).substitute(values)


def _sources(original, lean, lean_file, probes):
    for xs, key in probes:
        if not isinstance(xs, list) or len(xs) > 16 or any(type(n) is not int or not 0 <= n < 2**32 for n in (*xs, key)):
            raise ValueError('invalid direct probe: expected at most 16 u32 elements and one u32 key')
    language, name = original['language'], original['name']
    header = _mask(original['source'], language)
    if language == 'rust':
        m = _RUST.match(header)
        if not m or not re.fullmatch(rf'{_ID}(?:::{_ID})*', name) or name.split('::')[-1] != m[1]:
            raise ValueError(f'unsupported Rust signature: {original["id"]}')
        result = m[2]
        code = original['source']
        for scope in reversed(name.split('::')[:-1]):
            code = f'pub mod {scope} {{\n{code}\n}}'
        literals = ','.join(f'(&[{",".join(map(str, xs))}], {key})' for xs, key in probes)
        files = {'Worker.rs': _render('rs', declarations=code, result=result, endpoint=name, probes=literals)}
    else:
        m = _GO.match(header)
        if not m or m[1] != name:
            raise ValueError(f'unsupported Go signature: {original["id"]}')
        result = {'int32': 'i32', 'uint32': 'u32'}[m[2]]
        literals = ','.join('{[]uint32{' + ','.join(map(str, xs)) + '}, ' + str(key) + '}' for xs, key in probes)
        files = {'Subject.go': 'package main\n' + original['source'] + '\n',
                 'Worker.go': _render('go', result=m[2], endpoint=name, probes=literals)}
    m = _LEAN.match(_mask(lean['source'], 'lean'))
    if (not m or not re.fullmatch(_LEAN_NAME, lean['name']) or not ('.' + lean['name']).endswith('.' + m[1])):
        raise ValueError(f'unsupported Lean signature: {lean["id"]}')
    literals = ','.join(f'([{",".join(map(str, xs))}], {key})' for xs, key in probes)
    return files, {'Subject.lean': lean_file, 'Worker.lean': _render('lean', endpoint=lean['name'], probes=literals)}, result


def _compile_original(work, language, binary):
    if language == 'rust':
        box = _compiler_box(work, _rust_root(), 'rust')
        version = _run(box, ['/rust/bin/rustc', '-vV'], 'Rust version')
        linker = Path('/usr/bin/cc').resolve(strict=True)
        if not linker.is_relative_to('/usr/bin'):
            raise ValueError(f'system linker outside /usr/bin: {linker}')
        _run(box, ['/rust/bin/rustc', '--edition=2021', '-O', '-C', f'linker={linker}', 'Worker.rs', '-o', binary],
             'Rust compilation (standalone pinned declaration)')
    else:
        go = shutil.which('go')
        if not go:
            raise ValueError('requires an installed Go compiler')
        root = Path(go).resolve().parents[1]
        box = _sandbox()
        # Debian splits its GOROOT across /usr/lib and /usr/share via relative symlinks.
        for name in ('bin/go', 'pkg/tool', 'pkg/include', 'src', 'go.env', 'VERSION'):
            src = root / name
            if not src.exists():
                raise ValueError(f'missing Go toolchain component: {src}')
            box += ['--ro-bind', str(src.resolve()), '/go/' + name]
        box += ['--bind', str(work), '/work', '--tmpfs', '/tmp', '--chdir', '/work', '--remount-ro', '/',
                '--setenv', 'HOME', '/tmp', '--setenv', 'GOROOT', '/go', '--setenv', 'GOCACHE', '/tmp/cache',
                '--setenv', 'CGO_ENABLED', '0', '--setenv', 'GOWORK', 'off', '--setenv', 'GOENV', 'off',
                '--setenv', 'GO111MODULE', 'off', '--setenv', 'GOPROXY', 'off', '--setenv', 'GOTOOLCHAIN', 'local', '--']
        version = _run(box, ['/go/bin/go', 'version'], 'Go version')
        _run(box, ['/go/bin/go', 'build', '-trimpath', '-buildvcs=false', '-o', binary, 'Subject.go', 'Worker.go'],
             'Go compilation (standalone pinned declaration)')
    return version.decode().strip()


def _compile_lean(work, root, version_number, binary):
    box = _compiler_box(work, root, 'lean')
    version = _run(box, ['/lean/bin/lean', '--version'], 'Lean version').decode().strip()
    if not version.startswith(f'Lean (version {version_number},'):
        raise ValueError(f'expected pinned Lean {version_number}, got {version}')
    # Compile every declaration and proof in the original module before importing it from the driver.
    _run(box, ['/lean/bin/lean', '-c', 'Subject.c', '-o', 'Subject.olean', 'Subject.lean'], 'Lean pinned module compilation')
    _run(box, ['/usr/bin/env', 'LEAN_PATH=/work', '/lean/bin/lean', '-c', 'Worker.c', 'Worker.lean'], 'Lean adapter compilation')
    _run(box, ['/lean/bin/leanc', '-O2', '-o', binary, 'Worker.c', 'Subject.c'], 'Lean native link')
    return version


def _observations(raw, count, result):
    bounds = (-2**31, 2**31) if result == 'i32' else (0, 2**32)
    lines = raw.split(b'\n')
    if len(lines) != count + 1 or lines[-1] != b'':
        raise ValueError('expected exactly one newline-terminated raw decimal per direct probe')
    values = []
    for line in lines[:-1]:
        if not re.fullmatch(rb'0|-?[1-9][0-9]{0,9}', line) or not bounds[0] <= (n := int(line)) < bounds[1]:
            raise ValueError(f'invalid native {result} direct observation: {line!r}')
        values.append(n)
    return values


def build(target, project, catalog, original, lean, probes):
    """Compile, directly probe and atomically publish two offline native workers."""
    original, _, o_input = _selected(project, catalog, original, ('rust', 'go'))
    lean, l_file, l_input = _selected(project, catalog, lean, ('lean',))
    o_files, l_files, result = _sources(original, lean, l_file, probes)
    root, pin, version, pin_input = _toolchain(project, catalog['revision'], lean['path'])
    dest = Path(target) / 'build'
    if dest.exists():
        raise ValueError(f'refusing to overwrite build: {dest}')
    direct, compilers, hashes = {}, {}, {}
    with tempfile.TemporaryDirectory(dir=target, prefix='.words-') as temp:
        stage = Path(temp).resolve()
        ready = stage / 'ready'
        ready.mkdir()
        for side, files, form in [('original', o_files, result), ('lean', l_files, 'u32')]:
            work = stage / side
            work.mkdir()
            for filename, text in files.items():
                data = text.encode('utf-8')
                (work / filename).write_bytes(data)
                (ready / filename).write_bytes(data)
                hashes[filename] = hashlib.sha256(data).hexdigest()
            binary = side + '-worker'
            if side == 'original':
                language = original['language']
                compilers['rustc' if language == 'rust' else 'go'] = _compile_original(work, language, binary)
            else:
                compilers['lean'] = _compile_lean(work, root, version, binary)
            exe = work / binary
            if not stat.S_ISREG(exe.lstat().st_mode):
                raise ValueError(f'compiler produced non-regular executable: {binary}')
            runtime = _sandbox() + ['--ro-bind', str(exe), '/worker', '--tmpfs', '/tmp', '--chdir', '/tmp',
                                    '--setenv', 'HOME', '/tmp', '--remount-ro', '/', '--']
            direct[side] = _observations(_run(runtime, ['/worker', '--direct'], side + ' direct probes', 15), len(probes), form)
            with exe.open('rb') as f:
                hashes[binary] = hashlib.file_digest(f, 'sha256').hexdigest()
            exe.rename(ready / binary)
        ready.rename(dest)
    return {'revision': catalog['revision'], 'lean_toolchain': pin, 'lean_toolchain_source': pin_input,
            'inputs': [o_input, l_input], 'compilers': compilers, 'artifacts_sha256': hashes,
            'original_result': result, 'lean_result': 'u32', 'direct': direct}
