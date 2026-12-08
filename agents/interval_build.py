"""Build a bounded insertion-trace adapter against two independent, commit-pinned projects."""
import hashlib
import json
import os
from pathlib import Path, PurePosixPath
import re
import tempfile
import tomllib

from c_out_build import (_ID, _QUAL, _compile_model, _git, _modules, _packages,
                         _publish, _runtime_box, _save)
from interval_discovery import historical_pin
from interval_worker import ENDPOINT, LIMIT, native_result
from numeric_build import _render
from text_adapter_build import _compiler_box, _run, _rust_root
from word_build import _blob, _selected, _toolchain


_ABI = 'interval-set-trace'
_REGISTRY = 'registry+https://github.com/rust-lang/crates.io-index'
_FILE_LIMIT = 4 * 1024**2
_SOURCE_LIMIT = 32 * 1024**2
_DRIVER = 'diffo-interval-worker'


def _workers(original, lean, probes):
    rust_names = {key: original[key] for key in ('method', 'receiver_type', 'observer', 'constructor')}
    lean_names = {key: lean[key] for key in ('module', 'state_type', 'range_type', 'ranges_field', 'lo_field', 'hi_field')}
    if (not all(re.fullmatch(_ID, value) for value in rust_names.values()) or
            original['name'] != original['receiver_type'] + '::' + original['method'] or
            not re.fullmatch(_QUAL, lean['name']) or not all(
                re.fullmatch(_ID if key.endswith('_field') else _QUAL, value) for key, value in lean_names.items())):
        raise ValueError('invalid interval endpoint identifiers')
    rust_sig = rf"pub\s+fn\s+{original['method']}\s*\(\s*&mut\s+self\s*,\s*{_ID}\s*:\s*RangeInclusive<{_ID}>\s*\)\s*->\s*bool\b"
    lean_sig = (rf"def\s+{lean['name'].rsplit('.', 1)[-1]}\s+\({_ID}\s*:\s*{re.escape(lean['state_type'])}\)\s+"
                rf"\({_ID}\s*:\s*{re.escape(lean['range_type'])}\)\s*:\s*{re.escape(lean['state_type'])}\s*:=")
    if not re.match(rust_sig, original['source']) or not re.match(lean_sig, lean['source']):
        raise ValueError('interval endpoint identifier or argument shape differs from pinned declaration')
    if not probes or any(not isinstance(row, list) or len(row) > LIMIT or any(
            not isinstance(pair, tuple) or len(pair) != 2 or any(type(n) is not int or abs(n) > ENDPOINT for n in pair)
            for pair in row) for row in probes):
        raise ValueError('expected bounded lists of signed integer pairs for direct interval probes')
    rows = ['[' + ', '.join(f'({lo}, {hi})' for lo, hi in row) + ']' for row in probes]
    return (_render(_ABI + '.rs.in', **rust_names, probes=', '.join('&' + row for row in rows)),
            _render(_ABI + '.lean.in', **lean_names, endpoint=lean['name'], probes=', '.join(rows)))


def _required(repo, rev, path):
    blob = _blob(repo, rev, str(path), max_bytes=_FILE_LIMIT)
    if blob is None:
        raise ValueError(f'missing pinned crate input: {path}')
    data, oid = blob
    return data, {'path': str(path), 'blob_oid': oid, 'sha256': hashlib.sha256(data).hexdigest()}


def _relative(value):
    rel = PurePosixPath(value)
    if not rel.parts or rel.is_absolute() or '..' in rel.parts or any(p.startswith('.') for p in rel.parts):
        raise ValueError(f'unsupported Cargo package path: {value!r}')
    return rel


def _stage_crate(repo, rev, original, subject):
    manifest_path = _relative(original['manifest'])
    if manifest_path.name != 'Cargo.toml':
        raise ValueError('expected a Cargo package manifest')
    base = manifest_path.parent
    manifest, manifest_input = _required(repo, rev, manifest_path)
    meta = tomllib.loads(manifest.decode())
    package = meta['package']
    name = package['name']
    if not re.fullmatch(r'[A-Za-z0-9_-]+', name) or name == _DRIVER:
        raise ValueError(f'unsupported Cargo package name: {name}')
    lib = _relative(meta.get('lib', {}).get('path', 'src/lib.rs'))
    if not lib.parent.parts or not PurePosixPath(original['path']).is_relative_to(base / lib.parent):
        raise ValueError('expected the selected method in the pinned library source directory')
    lock, lock_input = _required(repo, rev, base / 'Cargo.lock')
    _save(subject, 'Cargo.toml', manifest)
    _save(subject, 'Cargo.lock', lock)

    # Copy the regular library blobs, declared readme and optional build script, not
    # a checkout with potentially dirty source, .cargo settings or target artifacts.
    paths = set()
    tree = _git(repo, 'ls-tree', '-rz', '--name-only', rev, '--', str(base / lib.parent))
    for raw in tree.split(b'\0'):
        if raw:
            paths.add(_relative(PurePosixPath(os.fsdecode(raw)).relative_to(base)))
    if lib not in paths or PurePosixPath(original['path']).relative_to(base) not in paths:
        raise ValueError('missing pinned library entry or selected implementation')
    readme = package.get('readme')
    if isinstance(readme, str):
        paths.add(_relative(readme))
    build_script = package.get('build', True)
    if build_script is not False:
        script = _relative('build.rs' if build_script is True else build_script)
        if isinstance(build_script, str) or _git(repo, 'ls-tree', rev, '--', str(base / script)):
            paths.add(script)
    if len(paths) > 2048:
        raise ValueError('pinned Cargo library exceeds file count limit')
    files, size = [], 0
    for path in sorted(paths):
        data, record = _required(repo, rev, base / path)
        size += len(data)
        if size > _SOURCE_LIMIT:
            raise ValueError('pinned Cargo library exceeds size limit')
        _save(subject, path, data)
        files.append(record)
    return name, lock, {'package': name, 'manifest': manifest_input, 'lock': lock_input, 'files': files}


def _digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def _locked_packages(metadata, original_lock, driver_lock, registry, package):
    # The driver's extra path dependency changes Cargo.lock. Permit Cargo to prune
    # the upstream dev/workspace graph, never to choose a new registry version.
    def keys(data):
        return {(p['name'], p['version'], p.get('source'), p.get('checksum'))
                for p in tomllib.loads(data.decode())['package']}

    upstream = keys(original_lock)
    resolved = keys(driver_lock)
    dependencies = []
    for item in metadata['packages']:
        name, version, source = item['name'], item['version'], item['source']
        path = PurePosixPath(item['manifest_path'])
        if source is None:
            if ((name == _DRIVER and path == PurePosixPath('/work/driver/Cargo.toml')) or
                    (name == package and path == PurePosixPath('/subject/Cargo.toml') and
                     (name, version, None, None) in upstream)):
                continue
            raise ValueError(f'unexpected Cargo path dependency: {path}')
        if source != _REGISTRY or not path.is_relative_to('/work/cargo-home/registry/src'):
            raise ValueError(f'expected an offline crates.io dependency: {name}@{version}')
        relative = path.relative_to('/work/cargo-home/registry/src')
        if len(relative.parts) != 3 or relative.parts[1:] != (f'{name}-{version}', 'Cargo.toml'):
            raise ValueError(f'unexpected unpacked Cargo registry path: {path}')
        archive = registry / 'cache' / relative.parts[0] / (relative.parts[1] + '.crate')
        if archive.resolve(strict=True) != archive:
            raise ValueError(f'symlink in Cargo archive cache: {archive}')
        checksum = _digest(archive)
        key = name, version, source, checksum
        if key not in upstream or key not in resolved:
            raise ValueError(f'Cargo archive not covered by pinned lockfile: {name}@{version}')
        dependencies.append({'name': name, 'version': version, 'source': source, 'sha256': checksum})
    return dependencies


def _compile_crate(work, ready, subject, package, original_lock, worker):
    registry = (Path(os.environ.get('CARGO_HOME', Path.home() / '.cargo')) / 'registry').resolve(strict=True)
    driver = work / 'driver'
    manifest = (f'[package]\nname = "{_DRIVER}"\nversion = "0.0.0"\nedition = "2021"\n'
                f'\n[dependencies]\nsubject = {{ package = "{package}", path = "/subject" }}\n\n[workspace]\n')
    _save(driver, 'Cargo.toml', manifest.encode())
    _save(driver, 'Cargo.lock', original_lock)
    _save(driver, 'src/main.rs', worker.encode())
    _save(ready, 'Worker.rs', worker.encode())
    root = _rust_root()
    box = _compiler_box(work, root, 'rust')
    at = box.index('--remount-ro')
    mounts = ['--ro-bind', str(subject), '/subject']
    for part in ('index', 'cache'):
        source = registry / part
        if not source.is_dir() or source.resolve() != source:
            raise ValueError(f'requires a local offline Cargo registry {part}: {source}')
        mounts += ['--ro-bind', str(source), f'/work/cargo-home/registry/{part}']
    box[at:at] = mounts
    # /usr/bin/cc can be an alternatives symlink into /etc, outside the sandbox.
    linker = Path('/usr/bin/cc').resolve(strict=True)
    if linker.parent != Path('/usr/bin'):
        raise ValueError(f'system linker outside /usr/bin: {linker}')
    box[-1:-1] = ['--chdir', '/work/driver', '--setenv', 'CARGO_HOME', '/work/cargo-home',
                  '--setenv', 'CARGO_TARGET_DIR', '/work/target', '--setenv', 'CARGO_NET_OFFLINE', 'true',
                  '--setenv', 'RUSTFLAGS', f'-C linker={linker}']
    cargo = '/rust/bin/cargo'
    versions = {tool: _run(box, ['/rust/bin/' + tool, '--version', '--verbose'], tool + ' version').decode().strip()
                for tool in ('rustc', 'cargo')}
    metadata = json.loads(_run(box, [cargo, 'metadata', '--offline', '--format-version', '1'],
                               'resolving pinned Cargo path dependency'))
    locked = (driver / 'Cargo.lock').read_bytes()
    dependencies = _locked_packages(metadata, original_lock, locked, registry, package)
    at = box.index('--remount-ro')
    box[at:at] = ['--ro-bind', str(driver), '/work/driver']
    registry_src = work / 'cargo-home/registry/src'
    if registry_src.exists():
        box[at:at] = ['--ro-bind', str(registry_src), '/work/cargo-home/registry/src']
    _run(box, [cargo, 'build', '--offline', '--locked', '--release', '--bin', _DRIVER],
         'building real pinned library and interval worker', timeout=180)
    _publish(work, ready, 'target/release/' + _DRIVER, 'original-worker')
    (ready / 'original-worker').chmod(0o755)
    _save(ready, 'driver/Cargo.toml', manifest.encode())
    _save(ready, 'driver/Cargo.lock', locked)
    return versions, dependencies


def _direct(ready, side, probes):
    raw = _run(_runtime_box(ready, side), ['/worker', '--direct'], side + ' literal interval probes', timeout=60)
    frames = raw.splitlines(keepends=True)
    if len(frames) != len(probes):
        raise ValueError(f'{side}: expected one direct native trace per probe')
    for frame, row in zip(frames, probes, strict=True):
        native_result(frame, len(row))
    return [frame[:-1].decode('ascii') for frame in frames]


def build(target, project, catalog, original, lean, probes):
    dest = Path(target) / 'build'
    if dest.exists():
        raise ValueError(f'refusing to overwrite build: {dest}')
    configured = os.environ.get('DIFFO_INTERVAL_SOURCE')
    if not configured:
        raise ValueError('requires an independent local Git repository via DIFFO_INTERVAL_SOURCE')
    upstream = Path(configured).resolve(strict=True)
    model_rev = catalog['revision']
    rev, evidence = historical_pin(Path(project), model_rev, upstream)
    r, _, r_input = _selected(upstream, {**catalog, 'revision': rev}, original, ('rust',), max_bytes=_FILE_LIMIT)
    l, _, l_input = _selected(project, catalog, lean, ('lean',), max_bytes=_FILE_LIMIT)
    if (r['source_root'] != str(upstream) or r['upstream_revision'] != rev or
            any(e['inputs'] != ['interval-sequence'] or e['output'] != 'interval-trace' for e in (r, l))):
        raise ValueError('wrong external revision, checkout or interval endpoint shape')
    r_input['revision'], l_input['revision'] = rev, model_rev
    rust, model = _workers(r, l, probes)
    root, pin, version, pin_input = _toolchain(project, model_rev, l['path'])
    base = PurePosixPath(pin_input['path']).parent
    module, modules = _modules(project, model_rev, base, l, max_file_bytes=_FILE_LIMIT, max_total_bytes=_SOURCE_LIMIT)
    if module != l['module'] or module not in modules:
        raise ValueError('Lean module differs from its pinned project path')
    packages, lake_manifest = _packages(project, model_rev, base)

    with tempfile.TemporaryDirectory(dir=target, prefix='.interval-') as temp:
        stage = Path(temp).resolve()
        ready, rw, lw, subject = [stage / name for name in ('ready', 'rust', 'lean', 'subject')]
        for path in (ready, rw, lw, subject):
            path.mkdir()
        package, lock, crate = _stage_crate(upstream, rev, r, subject)
        compilers, dependencies = _compile_crate(rw, ready, subject, package, lock, rust)
        direct = {'original': _direct(ready, 'original', probes)}
        compilers['lean'] = _compile_model(lw, ready, root, version, packages, modules, model)
        direct['lean'] = _direct(ready, 'lean', probes)
        hashes = {str(path.relative_to(ready)): _digest(path) for path in ready.rglob('*') if path.is_file()}
        ready.rename(dest)
    return {'abi': _ABI, 'revision': model_rev, 'upstream_revision': rev, 'upstream_pin': evidence,
            'inputs': [r_input, l_input], 'lean_toolchain': pin, 'lean_toolchain_source': pin_input,
            'compilers': compilers, 'artifacts_sha256': hashes, 'direct': direct,
            'original_projection': {'mode': 'pinned Cargo path dependency, i16, default features, locked offline',
                                    **crate, 'dependencies': dependencies},
            'lean_projection': {'mode': 'recompiled pinned project modules with trusted offline Lake packages',
                                'module': module, 'modules': [rec for _, _, rec in modules.values()],
                                'manifest': lake_manifest}}
