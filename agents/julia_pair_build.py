"""Build a Julia Base Int8 pair and its verbatim, separately pinned Lean model, offline."""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import tempfile

from c_out_build import _QUAL, _compile_model, _direct, _modules, _packages, _runtime_box, _save
from julia_discovery import INPUTS, OUTPUT, PUBLIC_INT8_OPS, upstream_revision
from numeric_build import _render
from numeric_worker import julia_runtime_mounts
from text_adapter_build import _run
from word_build import _selected, _toolchain


_ABI = 'julia-int8-pair'
_FILE_LIMIT = 4 * 1024**2
_CLOSURE_LIMIT = 64 * 1024**2
_LAUNCHER = b'''#!/bin/sh
export JULIA_LOAD_PATH=@stdlib JULIA_DEPOT_PATH=/tmp/julia-depot OPENBLAS_NUM_THREADS=1
exec /julia/bin/julia --startup-file=no --history-file=no --threads=1 /build/Worker.jl "$@"
'''


def _workers(name, module, lean, probes):
    if name not in PUBLIC_INT8_OPS:
        raise ValueError(f'not an allowed public Base Int8 operation: {name!r}')
    if not re.fullmatch(_QUAL, module) or not re.fullmatch(_QUAL, lean['name']):
        raise ValueError('invalid Lean module or endpoint identifier')
    if not probes or not all(isinstance(p, tuple) and len(p) == 2 and all(
            type(n) is int and -128 <= n <= 127 for n in p) for p in probes):
        raise ValueError('expected signed Int8 direct probe pairs')
    literals = ', '.join(f'({a}, {b})' for a, b in probes)
    return (_render(_ABI + '.jl.in', endpoint=name, probes=literals),
            _render(_ABI + '.lean.in', module=module, endpoint=lean['name'], probes=literals))


def _dispatch_proof(raw, entry, revision):
    fields = raw.decode('ascii').split('\n')
    if (len(fields) != 7 or not fields[0] or fields[1:] !=
            [revision, 'Base', entry['name'], entry['path'], str(entry['line']), '']):
        raise ValueError(f'Julia runtime revision or (Int8, Int8) dispatch disagrees with pinned method: {raw!r}')
    return {'version': fields[0], 'revision': fields[1], 'module': fields[2], 'name': fields[3],
            'path': fields[4], 'line': int(fields[5]), 'arguments': ['Int8', 'Int8']}


def _installed_root():
    configured = os.environ.get('DIFFO_JULIA_BIN')
    if not configured:
        raise ValueError('requires an installed Julia via DIFFO_JULIA_BIN; no downloads or fallback')
    binary = Path(configured).resolve(strict=True)
    if binary.parts[-2:] != ('bin', 'julia') or not binary.is_file():
        raise ValueError('DIFFO_JULIA_BIN must name an installed bin/julia')
    return binary.parent.parent


def _file_digest(path):
    with path.open('rb') as f:
        return hashlib.file_digest(f, 'sha256').hexdigest()


def build(target, project, catalog, original, lean, probes, abi):
    if abi != _ABI:
        raise ValueError(f'unsupported Julia ABI: {abi}')
    dest = Path(target) / 'build'
    if dest.exists():
        raise ValueError(f'refusing to overwrite build: {dest}')
    if not os.environ.get('DIFFO_JULIA_SOURCE'):
        raise ValueError('requires a local upstream Git checkout via DIFFO_JULIA_SOURCE')
    upstream = Path(os.environ['DIFFO_JULIA_SOURCE']).resolve(strict=True)
    original_rev = upstream_revision(upstream)
    model_rev = catalog['revision']
    j, _, j_origin = _selected(upstream, {**catalog, 'revision': original_rev}, original, ('julia',),
                               max_bytes=_FILE_LIMIT)
    l, _, l_origin = _selected(project, catalog, lean, ('lean',), max_bytes=_FILE_LIMIT)
    if (any(tuple(e['inputs']) != INPUTS or e['output'] != OUTPUT or
            e['upstream_revision'] != original_rev for e in (j, l)) or j['lean_binding'] != l['name']):
        raise ValueError('expected mutually bound Julia and Lean Int8 endpoints at the pinned upstream revision')
    j_origin['revision'], l_origin['revision'] = original_rev, model_rev
    path = PurePosixPath(j['path'])
    if path.parts[:1] != ('base',) or path.suffix != '.jl':
        raise ValueError('expected a Julia Base source file')
    julia_root = _installed_root()
    installed = (julia_root / 'share/julia' / path).resolve(strict=True)
    if (not installed.is_relative_to(julia_root) or not installed.is_file() or
            installed.stat().st_size > _FILE_LIMIT or _file_digest(installed) != j_origin['blob_sha256']):
        raise ValueError(f'installed Julia Base source differs from pinned Git blob: {path}')

    module = l['module']
    julia_worker, lean_worker = _workers(j['name'], module, l, probes)
    rel = PurePosixPath(l['path'])
    suffix = PurePosixPath(*module.split('.')).with_suffix('.lean')
    if rel.parts[-len(suffix.parts):] != suffix.parts:
        raise ValueError('inventory module differs from its pinned source path')
    base = rel.parents[len(suffix.parts) - 1]
    root, pin, version, pin_input = _toolchain(project, model_rev, l['path'])
    _, modules = _modules(project, model_rev, base, l, max_file_bytes=_FILE_LIMIT, max_total_bytes=_CLOSURE_LIMIT)
    packages, manifest = _packages(project, model_rev, base)
    if manifest and manifest['revisions']:
        raise ValueError('Julia Int8 profile requires a Lean closure using only project sources and the toolchain')

    with tempfile.TemporaryDirectory(dir=target, prefix='.julia-int8-') as temp:
        stage = Path(temp).resolve()
        ready, work = stage / 'ready', stage / 'lean'
        ready.mkdir()
        work.mkdir()
        _save(ready, 'julia-runtime.json', (json.dumps({'root': str(julia_root)}) + '\n').encode())
        _save(ready, 'Worker.jl', julia_worker.encode())
        _save(ready, 'original-worker', _LAUNCHER)
        (ready / 'original-worker').chmod(0o755)
        mounts = julia_runtime_mounts(ready)
        runtime = _runtime_box(ready, 'original', mounts)
        proof = _dispatch_proof(_run(runtime, ['/worker', '--dispatch'], 'checking Julia Base dispatch'), j, original_rev)
        original_values = _direct(ready, 'original', len(probes), abi=abi, mounts=mounts)
        lean_version = _compile_model(work, ready, root, version, packages, modules, lean_worker)
        model_values = _direct(ready, 'lean', len(probes), abi=abi)
        hashes = {str(p.relative_to(ready)): _file_digest(p) for p in ready.rglob('*') if p.is_file()}
        ready.rename(dest)
    return {'abi': abi, 'revision': model_rev, 'upstream_revision': original_rev,
            'lean_toolchain': pin, 'lean_toolchain_source': pin_input, 'inputs': [j_origin, l_origin],
            'compilers': {'julia': proof['version'], 'lean': lean_version}, 'artifacts_sha256': hashes,
            'direct': {'original': original_values, 'lean': model_values},
            'original_projection': {'mode': 'installed Julia Base dispatch on (Int8, Int8)', 'dispatch': proof,
                                    'source_sha256': j_origin['blob_sha256']},
            'lean_projection': {'mode': 'verbatim pinned transitive project modules', 'module': module,
                                'modules': [e for _, _, e in modules.values()], 'manifest': manifest}}
