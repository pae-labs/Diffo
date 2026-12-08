"""Build the positive-binary64/digit-buffer ABI from pinned C and Lean modules, offline."""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import shutil
import stat
import subprocess
import tempfile

from numeric_build import _render
from numeric_worker import DIGIT_CAP, lean_runtime_mounts, native_result
from pair_inventory import MAX_FILE_BYTES
from text_adapter_build import _compiler_box, _run, _sandbox
from word_build import _blob, _selected, _toolchain

_ID = r'[A-Za-z_][A-Za-z_0-9]*'
_QUAL = rf'{_ID}(?:\.{_ID})*'
_PACKAGE = r'[A-Za-z_][A-Za-z_0-9-]*'
_FILE = r'[A-Za-z_0-9][A-Za-z_0-9.-]*'
_ABI = 'f64-digits-out'


def _git(repo, *args):
    return subprocess.check_output(['git', '--no-replace-objects', '--literal-pathspecs', '-C', str(repo), *args],
                                   timeout=15, env={'PATH': os.defpath, 'GIT_NO_LAZY_FETCH': '1',
                                                    'GIT_ALLOW_PROTOCOL': '', 'GIT_TERMINAL_PROMPT': '0'})


def _save(root, name, data):
    path = root / name
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data)


def _collect_c(project, rev, entry, source):
    path = PurePosixPath(entry['path'])
    header = PurePosixPath(entry['header'])
    if (path.suffix != '.c' or not re.fullmatch(_FILE, path.name) or header.parent != path.parent
            or header.suffix != '.h' or not re.fullmatch(_FILE, header.name)
            or not re.fullmatch(_ID, entry['name']) or not re.fullmatch(_ID, entry['capacity_macro'])
            or type(entry['capacity']) is not int or not 2 <= entry['capacity'] <= DIGIT_CAP + 1):
        raise ValueError('expected same-directory C source, header and documented bounded buffer capacity')
    tree = rev if path.parent == PurePosixPath('.') else f'{rev}:{path.parent}'
    files = {path.name: source.encode('utf-8')}
    evidence = []
    for raw in _git(project, 'ls-tree', '-z', '--name-only', tree).split(b'\0'):
        if not raw.endswith(b'.h'):
            continue
        name = os.fsdecode(raw)
        if not re.fullmatch(_FILE, name):
            raise ValueError(f'unsupported header name: {name!r}')
        rel = str(path.parent / name)
        data, oid = _blob(project, rev, rel)
        files[name] = data
        evidence.append({'path': rel, 'blob_oid': oid, 'sha256': hashlib.sha256(data).hexdigest()})
    if header.name not in files:
        raise ValueError('selected header missing from pinned source directory')
    return files, evidence


def _header_imports(source):
    """Read Lean's initial module/prelude/import commands, not its declaration language."""
    tokens = re.compile(rf'\s+|--[^\n]*|/-|{_QUAL}|.', re.S)
    delimiters = re.compile(r'/-|-/')

    def header_tokens():
        pos = 0
        while pos < len(source):
            match = tokens.match(source, pos)
            token, pos = match[0], match.end()
            if token == '/-':
                depth = 1
                for delim in delimiters.finditer(source, pos):
                    depth += 1 if delim[0] == '/-' else -1
                    if depth == 0:
                        pos = delim.end()
                        break
                else:
                    raise ValueError('unterminated Lean header comment')
            elif not token.isspace() and not token.startswith('--'):
                yield token

    stream = header_tokens()
    token = next(stream, None)
    for keyword in ('module', 'prelude'):
        if token == keyword:
            token = next(stream, None)
    while True:
        for keyword in ('public', 'meta'):
            if token == keyword:
                token = next(stream, None)
        if token != 'import':
            return
        name = next(stream, '')
        if name == 'all':
            name = next(stream, '')
        if not re.fullmatch(_QUAL, name):
            raise ValueError(f'unsupported Lean import: {name!r}')
        yield name
        token = next(stream, None)


def _modules(project, rev, base, lean, *, max_file_bytes=MAX_FILE_BYTES, max_total_bytes=None):
    """Topologically order only local imports, reading every source from the pinned Git tree."""
    rel = PurePosixPath(lean['path']).relative_to(base)
    module = '.'.join(rel.with_suffix('').parts)
    if not re.fullmatch(_QUAL, module):
        raise ValueError(f'unsupported Lean module path: {rel}')
    modules, active = {}, set()
    total = 0

    def visit(name):
        nonlocal total
        if name in active:
            raise ValueError(f'cyclic local module dependency: {name}')
        if name in modules:
            return
        relpath = PurePosixPath(*name.split('.')).with_suffix('.lean')
        path = str(base / relpath)
        blob = _blob(project, rev, path, max_bytes=max_file_bytes)
        if blob is None:
            return  # External modules are resolved only by the compiler from its pinned search path.
        data, oid = blob
        total += len(data)
        if max_total_bytes is not None and total > max_total_bytes:
            raise ValueError('Lean source closure byte limit exceeded')
        active.add(name)
        for dep in _header_imports(data.decode('utf-8')):
            visit(dep)
        active.remove(name)
        modules[name] = (str(relpath), data, {'path': path, 'blob_oid': oid, 'sha256': hashlib.sha256(data).hexdigest()})

    visit(module)
    return module, modules


def _packages(project, rev, base):
    path = str(base / 'lake-manifest.json')
    manifest = _blob(project, rev, path)
    if manifest is None:
        return {}, None
    data, oid = manifest
    cache = Path(os.environ.get('DIFFO_LAKE_PACKAGES', Path(project) / base / '.lake/packages')).resolve()
    packages, pins = {}, {}
    for pkg in json.loads(data)['packages']:
        name, pin = pkg['name'], pkg.get('rev', '')
        if (not re.fullmatch(_PACKAGE, name) or name in pins or pkg['type'] != 'git' or pkg.get('subDir')
                or not re.fullmatch(r'[0-9a-f]{40}|[0-9a-f]{64}', pin)):
            raise ValueError(f'requires uniquely named, Git-pinned Lean packages: {name}')
        checkout = cache / name
        if (not (checkout / '.git').exists() or checkout.resolve() != checkout
                or _git(checkout, 'rev-parse', '--verify', 'HEAD').decode().strip() != pin):
            raise ValueError(f'requires trusted offline Lake cache for {name}@{pin} in {cache}')
        lib = checkout / '.lake/build/lib/lean'
        if lib.resolve() != lib:
            raise ValueError(f'package library escapes trusted cache: {lib}')
        if lib.is_dir():
            packages[name] = str(lib)
        pins[name] = pin
    return packages, {'path': path, 'blob_oid': oid, 'sha256': hashlib.sha256(data).hexdigest(), 'revisions': pins}


def _package_mounts(packages):
    return [arg for name, lib in packages.items() for arg in ('--ro-bind', lib, '/packages/' + name)]


def _publish(work, ready, rel, dest):
    file = work / rel
    if file.resolve() != file or not stat.S_ISREG(file.lstat().st_mode):
        raise ValueError(f'not a regular compiled output: {rel}')
    out = ready / dest
    out.parent.mkdir(parents=True, exist_ok=True)
    shutil.copyfile(file, out)


def _compile_model(work, ready, root, expected_version, packages, modules, worker):
    libs = ''.join(':/packages/' + n for n in packages)
    box = _compiler_box(work, root, 'lean')
    at = box.index('--remount-ro')
    box[at:at] = _package_mounts(packages)
    box[-1:-1] = ['--setenv', 'LEAN_PATH', '/work' + libs]
    compiler = '/lean/bin/lean'
    version = _run(box, [compiler, '--version'], 'Lean version').decode().strip()
    if not version.startswith(f'Lean (version {expected_version},'):
        raise ValueError(f'expected Lean {expected_version}, got {version}')
    for rel, data, _ in modules.values():
        _save(work, rel, data)
        _save(ready, 'lean-src/' + rel, data)
    for rel, _, _ in modules.values():
        stem = rel[:-5]
        _run(box, [compiler, '-o', stem + '.olean', rel], 'compiling pinned ' + rel, timeout=300)
        _publish(work, ready, stem + '.olean', 'model/' + stem + '.olean')
        for suffix in ('.olean.private', '.olean.server', '.ir'):
            if (work / (stem + suffix)).exists():
                _publish(work, ready, stem + suffix, 'model/' + stem + suffix)
    # Only library paths from the trusted, revision-checked cache appear in this fixed shell command.
    _save(ready, 'Worker.lean', worker.encode())
    _save(ready, 'lean-worker', ('#!/bin/sh\nexport LEAN_PATH=/build/model' + libs +
                                 '\ncd /build || exit 1\nexec /lean/bin/lean --run Worker.lean "$@"\n').encode())
    (ready / 'lean-worker').chmod(0o755)
    runtime = {'toolchain': str(root), 'packages': packages}
    _save(ready, 'lean-runtime.json', (json.dumps(runtime, sort_keys=True) + '\n').encode())
    return version


def _runtime_box(ready, side, mounts=()):
    box = _sandbox() + ['--ro-bind', str(ready / (side + '-worker')), '/worker', *mounts]
    if side == 'lean':
        box += lean_runtime_mounts(ready)
    return box + ['--tmpfs', '/tmp', '--chdir', '/tmp', '--setenv', 'HOME', '/tmp', '--remount-ro', '/', '--']


def _direct(ready, side, count, *, abi=_ABI, mounts=()):
    raw = _run(_runtime_box(ready, side, mounts), ['/worker', '--direct'], side + ' direct probes', 60)
    lines = raw.split(b'\n')
    if len(lines) != count + 1 or lines[-1]:
        raise ValueError('expected one newline-terminated direct observation per probe')
    for line in lines[:-1]:
        native_result(line + b'\n', abi, side)
    return [line.decode('ascii') for line in lines[:-1]]


def build(target, project, catalog, original, lean, probes, abi):
    if abi != _ABI:
        raise ValueError(f'unsupported C ABI: {abi}')
    rev = catalog['revision']
    c, source, c_origin = _selected(project, catalog, original, ('c',))
    l, _, l_origin = _selected(project, catalog, lean, ('lean',))
    if any(e['inputs'] != ['positive-f64-bits'] or e['output'] != 'decimal-digits-out' for e in (c, l)):
        raise ValueError(f'expected {_ABI} endpoint shapes')
    if not re.fullmatch(_QUAL, l['name']) or set(l['fields']) != {'digits', 'decpt', 'sign'} or not all(
            re.fullmatch(_ID, name) for name in l['fields'].values()):
        raise ValueError('unsupported Lean endpoint or field identifiers')
    if not probes or not all(isinstance(p, tuple) and len(p) == 1 and type(p[0]) is int
                             and 0 < p[0] <= 0x7fefffffffffffff for p in probes):
        raise ValueError('expected positive finite binary64 direct probes')
    files, headers = _collect_c(project, rev, c, source)
    root, pin, version, pin_input = _toolchain(project, rev, l['path'])
    base = PurePosixPath(pin_input['path']).parent
    module, modules = _modules(project, rev, base, l)
    packages, manifest = _packages(project, rev, base)
    cworker = _render(abi + '.c.in', header=PurePosixPath(c['header']).name, capacity=c['capacity'],
                      capacity_macro=c['capacity_macro'], endpoint=c['name'], probes=', '.join(f'UINT64_C({v})' for v, in probes))
    lworker = _render(abi + '.lean.in', module=module, endpoint=l['name'], **l['fields'], probes=', '.join(str(v) for v, in probes))
    dest = Path(target) / 'build'
    if dest.exists():
        raise ValueError(f'refusing to overwrite build: {dest}')
    direct, compilers, hashes = {}, {}, {}
    with tempfile.TemporaryDirectory(dir=target, prefix='.c-out-') as temp:
        stage = Path(temp).resolve()
        ready, cw, lw = (stage / name for name in ('ready', 'original', 'lean'))
        for path in (ready, cw, lw):
            path.mkdir()
        for directory in (cw, ready):
            for name, data in files.items():
                _save(directory, 'csrc/' + name, data)
            _save(directory, 'Worker.c', cworker.encode())
        box = _compiler_box(cw, root, 'lean')
        cc = Path('/usr/bin/cc').resolve(strict=True)
        if cc.parent != Path('/usr/bin'):
            raise ValueError(f'C compiler not in sandboxed /usr/bin: {cc}')
        compilers['cc'] = _run(box, [str(cc), '--version'], 'C compiler version').decode().splitlines()[0]
        _run(box, [str(cc), '-std=c11', '-O2', 'Worker.c', 'csrc/' + PurePosixPath(c['path']).name,
                   '-o', 'original-worker', '-lm'], 'C compilation (pinned source and same-directory headers)')
        _publish(cw, ready, 'original-worker', 'original-worker')
        (ready / 'original-worker').chmod(0o755)
        direct['original'] = _direct(ready, 'original', len(probes))
        compilers['lean'] = _compile_model(lw, ready, root, version, packages, modules, lworker)
        direct['lean'] = _direct(ready, 'lean', len(probes))
        for path in ready.rglob('*'):
            if path.is_file():
                with path.open('rb') as stream:
                    hashes[str(path.relative_to(ready))] = hashlib.file_digest(stream, 'sha256').hexdigest()
        ready.rename(dest)
    return {'abi': abi, 'revision': rev, 'lean_toolchain': pin, 'lean_toolchain_source': pin_input,
            'inputs': [c_origin, l_origin], 'compilers': compilers, 'artifacts_sha256': hashes, 'direct': direct,
            'original_projection': {'mode': 'verbatim C translation unit and same-directory headers', 'headers': headers,
                                    'capacity_macro': c['capacity_macro'], 'capacity': c['capacity']},
            'lean_projection': {'mode': 'verbatim transitive project modules, pinned offline packages',
                                'modules': [evidence for _, _, evidence in modules.values()], 'manifest': manifest}}
