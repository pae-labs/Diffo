"""Build the two native text adapters from the raw, commit-pinned inventory only."""
import hashlib
import os
from pathlib import Path
import re
import shutil
import stat
from string import Template
import subprocess
import tempfile

from pair_inventory import _mask, rust_local_calls


TEMPLATES = Path(__file__).with_name('text_adapters')
LEAN_TOOLCHAIN = 'leanprover/lean4:v4.18.0'
_ID = r'[A-Za-z_][A-Za-z0-9_]*'
_LEAN_NAME = rf'{_ID}(?:\.{_ID})*[?!]?'
_RUST_HEADER = re.compile(rf'pub\s+(?:const\s+)?fn\s+({_ID})\s*\(\s*(?:mut\s+)?{_ID}'
                          r'\s*:\s*&\s*str\s*,?\s*\)\s*->\s*Option\s*<\s*String\s*>\s*\{')
_LEAN_STR = r'(?:String|\(\s*String\s*\))'
_LEAN_OPT = rf'Option\s+{_LEAN_STR}'
_LEAN_HEADER = re.compile(rf'(?:public\s+)?def\s+({_LEAN_NAME})\s*\(\s*{_ID}\s*:\s*{_LEAN_STR}\s*\)'
                          rf'\s*:\s*(?:{_LEAN_OPT}|\(\s*{_LEAN_OPT}\s*\))\s*:=')


def _sources(catalog, rust, lean, probes):
    def selected(request, language):
        matches = [e for e in catalog['endpoints'] if e['id'] == request['id']]
        if len(matches) != 1 or matches[0]['language'] != language:
            raise ValueError(f"missing or ambiguous {language} inventory endpoint: {request['id']}")
        item = matches[0]
        if item['inputs'] != ['text'] or item['output'] != 'option<text>':
            raise ValueError(f"unsupported {language} endpoint shape: {item['id']}")
        return item

    rust, lean = selected(rust, 'rust'), selected(lean, 'lean')
    rscope, _, rname = rust['name'].rpartition('::')
    rsig = _RUST_HEADER.match(_mask(rust['source'], 'rust'))
    if (not rsig or rsig[1] != rname or not re.fullmatch(rf'{_ID}(?:::{_ID})*', rust['name'])):
        raise ValueError(f"unsupported Rust signature (expected pub fn(&str) -> Option<String>): {rust['id']}")
    lsig = _LEAN_HEADER.match(_mask(lean['source'], 'lean'))
    if (not lsig or not re.fullmatch(_LEAN_NAME, lean['name']) or
            not ('.' + lean['name']).endswith('.' + lsig[1])):
        raise ValueError(f"unsupported Lean signature (expected def : String → Option String): {lean['id']}")

    calls = rust_local_calls(rust['body']) - {rname}
    helpers = []
    names = set()
    for entry in catalog['endpoints']:
        parent, _, name = entry['name'].rpartition('::')
        if (entry['language'] == 'rust' and entry['path'] == rust['path'] and
                parent == rscope and name in calls):
            if name in names:
                raise ValueError(f"ambiguous Rust dependency {entry['name']} in {entry['path']}")
            names.add(name)
            helpers.append(entry)
    rcode = '\n\n'.join(e['source'] for e in [rust, *helpers])
    if rscope:
        for namespace in reversed(rscope.split('::')):
            rcode = f'pub mod {namespace} {{\n{rcode}\n}}'
    lcode = lean['source']
    lscope = lean['name'][:-len(lsig[1])].rstrip('.')
    if lscope:
        lcode = f'namespace {lscope}\n{lcode}\nend {lscope}'

    def emit(extension, code, name, literals):
        template = Template((TEMPLATES / f'Worker.{extension}.in').read_text(encoding='utf-8'))
        return template.substitute(declarations=code, endpoint=name, probes=',\n'.join(literals))

    # Encode as numeric scalar values. Quotes, backslashes, etc. never become source syntax.
    rprobes = ['"' + ''.join(r'\u{' + f'{ord(c):x}' + '}' for c in s) + '"' for s in probes]
    lprobes = ['String.mk [' + ', '.join(f'Char.ofNat {ord(c)}' for c in s) + ']' for s in probes]
    return (emit('rs', rcode, rust['name'], rprobes), emit('lean', lcode, lean['name'], lprobes),
            [rust, lean, *helpers])


def _rust_root():
    rustc = shutil.which('rustc')
    if not rustc:
        raise ValueError('requires an installed Rust compiler')
    rustup = shutil.which('rustup')
    if rustup and Path(rustc).samefile(rustup):
        # Resolve a rustup proxy without running it in the target checkout or installing anything.
        env = {k: os.environ[k] for k in ('HOME', 'RUSTUP_HOME', 'RUSTUP_TOOLCHAIN') if k in os.environ}
        rustc = subprocess.check_output([rustup, 'which', 'rustc'], cwd='/',
                                        env={**env, 'RUSTUP_AUTO_INSTALL': '0'}, text=True, timeout=10).strip()
    return Path(rustc).resolve().parents[1]


def _compiler_roots():
    rust = _rust_root()
    lean = (Path(os.environ.get('ELAN_HOME', Path.home() / '.elan')) / 'toolchains' /
            LEAN_TOOLCHAIN.replace('/', '--').replace(':', '---')).resolve()
    if not (lean / 'bin/lean').is_file() and (installed := shutil.which('lean')):
        lean = Path(installed).resolve().parents[1]
    if not (lean / 'bin/leanc').is_file() or not (lean / 'bin/lean').is_file():
        raise ValueError(f'requires installed {LEAN_TOOLCHAIN} (lean and leanc); no toolchain is downloaded')
    return rust, lean


def _sandbox():
    bwrap = shutil.which('bwrap')
    if not bwrap:
        raise ValueError('native adapters require bubblewrap; no unsandboxed fallback')
    return [bwrap, '--die-with-parent', '--new-session', '--unshare-all', '--clearenv',
            '--ro-bind', '/usr/lib', '/usr/lib', '--symlink', 'usr/lib', '/lib',
            '--ro-bind-try', '/usr/lib64', '/usr/lib64', '--symlink', 'usr/lib64', '/lib64',
            '--dev', '/dev', '--proc', '/proc']


def _compiler_box(work, root, language):
    dest = '/' + language
    box = _sandbox() + ['--ro-bind', '/usr/bin', '/usr/bin', '--symlink', 'usr/bin', '/bin',
                        '--ro-bind-try', '/usr/libexec/gcc', '/usr/libexec/gcc',
                        '--ro-bind', '/usr/include', '/usr/include']
    for folder in ('bin', 'lib', 'include'):
        src = root / folder
        if src.is_dir():
            box += ['--ro-bind', str(src), f'{dest}/{folder}']
    return box + ['--bind', str(work), '/work', '--symlink', 'work', '/tmp',
                  '--chdir', '/work', '--remount-ro', '/',
                  '--setenv', 'HOME', '/work', '--setenv', 'TMPDIR', '/work',
                  '--setenv', 'PATH', dest + '/bin:/usr/bin', '--setenv', 'LC_ALL', 'C', '--']


def _run(box, argv, description, timeout=60):
    try:
        proc = subprocess.run([*box, *argv], env={}, stdin=subprocess.DEVNULL, capture_output=True, timeout=timeout)
    except subprocess.TimeoutExpired as exc:
        raise ValueError(f'{description} timed out after {timeout}s') from exc
    if proc.returncode:
        diagnostic = (proc.stdout + proc.stderr)[-8192:].decode('utf-8', 'replace').strip()
        raise ValueError(f'{description} failed ({proc.returncode}): {diagnostic}')
    return proc.stdout


def _observations(raw, count):
    values = []
    pos = 0
    length_prefix = re.compile(rb'(0|[1-9][0-9]{0,18}):')
    for _ in range(count):
        if raw[pos:pos + 1] == b'-':
            values.append(None)
            pos += 1
            continue
        length = length_prefix.match(raw, pos)
        if not length:
            raise ValueError('invalid direct observation length')
        pos = length.end() + int(length[1])
        if pos > len(raw):
            raise ValueError('truncated direct observation')
        values.append(raw[length.end():pos].decode('utf-8'))
    if pos != len(raw):
        raise ValueError('extra bytes after direct observations')
    return values


def _sha256(data):
    return hashlib.sha256(data).hexdigest()


def build(target: Path, catalog: dict, rust: dict, lean: dict, probes: list[str]) -> dict:
    """Compile and directly probe both pinned declarations. Publish neither worker on failure."""
    rcode, lcode, selected = _sources(catalog, rust, lean, probes)
    rust_root, lean_root = _compiler_roots()
    target.mkdir(parents=True, exist_ok=True)
    dest = target / 'build'
    if dest.exists():
        raise ValueError(f'refusing to overwrite existing build: {dest}')
    direct, versions, hashes = {}, {}, {}
    with tempfile.TemporaryDirectory(dir=target, prefix='.adapter-') as temp:
        stage = Path(temp).resolve()
        ready = stage / 'ready'
        ready.mkdir()
        for side, root, src, code in [('original', rust_root, 'Worker.rs', rcode),
                                      ('lean', lean_root, 'Worker.lean', lcode)]:
            work = stage / side
            work.mkdir()
            data = code.encode('utf-8')
            (work / src).write_bytes(data)
            binary = side + '-worker'
            if side == 'original':
                box = _compiler_box(work, root, 'rust')
                versions['rustc'] = _run(box, ['/rust/bin/rustc', '-vV'], 'Rust version').decode().strip()
                # On Debian /usr/bin/cc traverses /etc/alternatives, outside the compiler namespace.
                linker = Path('/usr/bin/cc').resolve(strict=True)
                if not linker.is_relative_to('/usr/bin'):
                    raise ValueError(f'system C linker must resolve under /usr/bin: {linker}')
                _run(box, ['/rust/bin/rustc', '--edition=2021', '-O', '-C', f'linker={linker}', src, '-o', binary],
                     'Rust compilation (standalone endpoint and one-hop dependencies)')
            else:
                box = _compiler_box(work, root, 'lean')
                version = _run(box, ['/lean/bin/lean', '--version'], 'Lean version').decode().strip()
                if not re.match(r'Lean \(version 4\.18\.0,', version):
                    raise ValueError(f'expected {LEAN_TOOLCHAIN}, got {version}')
                versions['lean'] = version
                _run(box, ['/lean/bin/lean', '-c', 'Worker.c', src], 'Lean compilation (standalone endpoint)')
                # leanc links the Lean libraries statically unless passed -leanshared/-shared.
                _run(box, ['/lean/bin/leanc', '-O2', '-o', binary, 'Worker.c'], 'Lean native link')
            exe = work / binary
            if not stat.S_ISREG(exe.lstat().st_mode):
                raise ValueError(f'compiler did not produce a regular {binary}')
            runtime = _sandbox() + ['--ro-bind', str(exe), '/worker', '--tmpfs', '/tmp',
                                    '--setenv', 'HOME', '/tmp', '--chdir', '/tmp', '--remount-ro', '/', '--']
            direct[side] = _observations(_run(runtime, ['/worker', '--direct'], side + ' direct probes', 15), len(probes))
            (ready / src).write_bytes(data)
            exe.rename(ready / binary)
            hashes[src] = _sha256(data)
            with (ready / binary).open('rb') as f:
                hashes[binary] = hashlib.file_digest(f, 'sha256').hexdigest()
        ready.rename(dest)
    return {'revision': catalog['revision'], 'lean_toolchain': LEAN_TOOLCHAIN, 'compilers': versions,
            'inputs': [{**{k: e[k] for k in ('id', 'language', 'path', 'line', 'name')},
                        'source_sha256': _sha256(e['source'].encode('utf-8'))} for e in selected],
            'artifacts_sha256': hashes, 'direct': direct}
