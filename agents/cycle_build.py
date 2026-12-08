"""Stage an exact cyclic-row probe against a pinned Python package and Lean module closure."""
import hashlib
import json
import keyword
import os
from pathlib import Path, PurePosixPath
import re
import tempfile

from c_out_build import _ID, _QUAL, _compile_model, _git, _modules, _packages, _runtime_box, _save
from cycle_accept import value
from cycle_worker import native_result
from numeric_build import _render
from text_adapter_build import _run, _sandbox
from word_build import _blob, _selected, _toolchain


_ABI = 'cyclic-constraint-rows'
_FILE_LIMIT = 4 * 1024**2
_SOURCE_LIMIT = 32 * 1024**2
_PYTHON = '/usr/bin/python3'


def _identifiers(entry, simple, qualified=(), *, python=False):
    names = {}
    for key in (*simple, *qualified):
        name = entry.get(key)
        if (not isinstance(name, str) or not re.fullmatch(_QUAL if key in qualified else _ID, name)
                or python and any(keyword.iskeyword(part) for part in name.split('.'))):
            raise ValueError(f'invalid {entry["language"]} identifier for {key}: {name!r}')
        names[key] = name
    return names


def _workers(original, lean, probes):
    py = _identifiers(original, ('receiver', 'property', 'tolerance', 'kind_field', 'creases_field',
                                 'tortilla_field', 'terms_field'), ('module',), python=True)
    relative = PurePosixPath(original['path']).relative_to(original['source_root'])
    py['module_file'] = repr(str(PurePosixPath('/build/python') / relative))
    if original['name'] != py['receiver'] + '.' + py['property']:
        raise ValueError('selected Python property does not match receiver and attribute')
    for key in ('tt_tag', 'tc_tag'):
        tag = original.get(key)
        if not isinstance(tag, str) or not tag or len(tag) > 128:
            raise ValueError(f'invalid Python row family tag: {tag!r}')
        py[key] = json.dumps(tag, ensure_ascii=True)
    if py['tt_tag'] == py['tc_tag']:
        raise ValueError('expected two distinct row families')
    model = _identifiers(lean, ('carrier_field', 'position_field', 'cardinality_field', 'zig_field'),
                         ('module', 'receiver', 'name', 'row_type', 'terms', 'tt_ctor', 'tc_ctor', 'prv', 'nxt'))
    model['endpoint'] = model.pop('name')
    if (model['tt_ctor'] == model['tc_ctor'] or any(model[k].rpartition('.')[0] != model['row_type']
                                                    for k in ('tt_ctor', 'tc_ctor'))):
        raise ValueError('expected two distinct constructors of the selected Lean row type')
    if not probes:
        raise ValueError('expected at least one literal cycle probe')
    for p in probes:
        value(p)  # Reject non-integer / out-of-domain probes before interpolating literals.
    literals = ['[' + ', '.join(map(str, p)) + ']' for p in probes]
    return (_render(_ABI + '.py.in', **py, probes=', '.join(literals)),
            _render(_ABI + '.lean.in', **model, probes=', '.join('#' + p for p in literals)))


def _stage_package(project, rev, entry, ready):
    root = PurePosixPath(entry['source_root'])
    module = PurePosixPath(*entry['module'].split('.'))
    source = PurePosixPath(entry['path'])
    if root.is_absolute() or '..' in root.parts or source not in (
            root / module.with_suffix('.py'), root / module / '__init__.py'):
        raise ValueError('selected Python path does not match its pinned import root and module')
    package = root / module.parts[0]
    tree = _git(project, 'ls-tree', '-rz', '--name-only', rev, '--', str(package))
    paths = [PurePosixPath(os.fsdecode(raw)) for raw in tree.split(b'\0') if raw.endswith(b'.py')]
    if not 0 < len(paths) <= 2048 or package / '__init__.py' not in paths or source not in paths:
        raise ValueError('expected a bounded regular Python package containing the selected source')
    files, total = [], 0
    for path in sorted(paths):
        relative = path.relative_to(root)
        if '..' in relative.parts or not path.is_relative_to(package):
            raise ValueError(f'file outside selected package: {path}')
        data, oid = _blob(project, rev, str(path), max_bytes=_FILE_LIMIT)
        total += len(data)
        if total > _SOURCE_LIMIT:
            raise ValueError('pinned Python package exceeds size limit')
        _save(ready / 'python', relative, data)
        files.append({'path': str(path), 'blob_oid': oid, 'sha256': hashlib.sha256(data).hexdigest()})
    return {'mode': 'regular .py blobs of the pinned package, isolated interpreter without site packages',
            'source_root': str(root), 'package': str(package), 'module': entry['module'], 'files': files}


def _python_box(ready):
    return _sandbox() + ['--ro-bind', str(ready), '/build', '--ro-bind', str(Path(_PYTHON).resolve(strict=True)),
                         _PYTHON, '--tmpfs', '/tmp', '--chdir', '/tmp', '--setenv', 'HOME', '/tmp',
                         '--remount-ro', '/', '--']


def _direct(box, argv, probes, side):
    raw = _run(box, [*argv, '--direct'], side + ' literal cyclic row probes', timeout=60)
    frames = raw.splitlines(keepends=True)
    if len(frames) != len(probes):
        raise ValueError(f'{side}: expected one native observation per literal cycle')
    for frame, p in zip(frames, probes, strict=True):
        native_result(frame, len(p))
    return [frame[:-1].decode('ascii') for frame in frames]


def build(target, project, catalog, original, lean, probes):
    dest = Path(target) / 'build'
    if dest.exists():
        raise ValueError(f'refusing to overwrite build: {dest}')
    rev = catalog['revision']
    py, _, p_input = _selected(project, catalog, original, ('python',), max_bytes=_FILE_LIMIT)
    model, _, l_input = _selected(project, catalog, lean, ('lean',), max_bytes=_FILE_LIMIT)
    if any(e['inputs'] != ['alternating-cycle'] or e['output'] != 'constraint-rows' for e in (py, model)):
        raise ValueError('expected cyclic constraint row endpoint shapes')
    python_worker, lean_worker = _workers(py, model, probes)
    root, pin, version, pin_input = _toolchain(project, rev, model['path'])
    base = PurePosixPath(pin_input['path']).parent
    module, modules = _modules(project, rev, base, model, max_file_bytes=_FILE_LIMIT, max_total_bytes=_SOURCE_LIMIT)
    if str(base) != model['root'] or module != model['module'] or module not in modules:
        raise ValueError('selected Lean module or root differs from its pinned project path')
    packages, manifest = _packages(project, rev, base)
    with tempfile.TemporaryDirectory(dir=target, prefix='.cycle-') as temp:
        stage = Path(temp).resolve()
        ready, work = stage / 'ready', stage / 'lean'
        ready.mkdir()
        work.mkdir()
        package = _stage_package(project, rev, py, ready)
        _save(ready, 'worker.py', python_worker.encode())
        box = _python_box(ready)
        python = [_PYTHON, '-IB', '-S']
        compilers = {'python': _run(box, [*python, '--version'], 'isolated Python version').decode().strip()}
        direct = {'original': _direct(box, [*python, '/build/worker.py'], probes, 'original')}
        compilers['lean'] = _compile_model(work, ready, root, version, packages, modules, lean_worker)
        direct['lean'] = _direct(_runtime_box(ready, 'lean'), ['/worker'], probes, 'lean')
        hashes = {}
        for path in ready.rglob('*'):
            if path.is_file():
                with path.open('rb') as stream:
                    hashes[str(path.relative_to(ready))] = hashlib.file_digest(stream, 'sha256').hexdigest()
        ready.rename(dest)
    return {'abi': _ABI, 'revision': rev, 'lean_toolchain': pin, 'lean_toolchain_source': pin_input,
            'inputs': [p_input, l_input], 'compilers': compilers, 'artifacts_sha256': hashes, 'direct': direct,
            'original_projection': package,
            'lean_projection': {'mode': 'recompiled transitive pinned modules with trusted offline Lake packages',
                                'module': module, 'modules': [item for _, _, item in modules.values()],
                                'manifest': manifest}}
