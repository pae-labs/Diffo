"""Trusted preparation helpers for `diffo prepare`."""
import hashlib
import json
from pathlib import Path
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parents[1]
GENERATED = 'codex-hypothesis'


def run(cmd, *, cwd=None, stdin=None):
    return subprocess.run(cmd, cwd=cwd, input=stdin, text=True, stdout=subprocess.PIPE, check=True).stdout


def build_heapsort(checkout, out, target, cfg):
    lake = target/'.lake'
    lake.mkdir()
    for side, name in [('original','heapSort.hs'), ('lean','HeapSort.lean')]:
        (lake/name).write_bytes(subprocess.check_output(['git','-C',checkout,'show',cfg[side]['commit']+':'+name]))
    ghc = run(['ghc','--numeric-version']).strip()
    if ghc != cfg['original']['ghc'] or run(['ghc','-ignore-dot-ghci','-e','print (maxBound :: Int)']).strip() != str(2**63-1):
        raise ValueError('requires GHC 9.6.7 and a 64-bit Haskell Int')
    lean = ['lean','+'+cfg['lean']['toolchain']]
    (out/'lean-build.log').write_text(run([*lean,'-o','HeapSort.olean','HeapSort.lean'],cwd=lake))
    return ghc, lean


def write_generator(out, target, recipe, *, checker=None):
    """Register fresh model output only in the run's manifest, never in the source target."""
    packet = recipe / 'prompt.txt'
    source = target / 'generator_codex.py'
    with tempfile.TemporaryDirectory() as empty, packet.open('rb') as prompt, (out/'writer.jsonl').open('wb') as events:
        subprocess.run(['codex', '-a', 'never', 'exec', '--ignore-user-config', '--ignore-rules',
                        '--ephemeral', '--skip-git-repo-check', '--sandbox', 'read-only',
                        '-c', 'web_search="disabled"', '-c', 'features.shell_tool=false',
                        '-C', empty, '--json', '-o', source, '-'],
                       stdin=prompt, stdout=events, check=True, timeout=300)
    code = source.read_bytes()
    if not code.strip():
        raise ValueError('Codex returned no Python source; see writer.jsonl')
    compile(code, str(source), 'exec')

    # A fresh worker gets the pinned Python, its libraries and the candidate, not host credentials.
    base, packages = run([ROOT/'.venv/bin/python', '-I', '-c',
                          'import sys, sysconfig; print(sys.base_prefix); print(sysconfig.get_path("purelib"))']).splitlines()
    worker = ['bwrap', '--die-with-parent', '--new-session', '--unshare-all', '--clearenv',
              '--ro-bind', '/usr/lib', '/usr/lib', '--symlink', 'usr/lib', '/lib',
              '--ro-bind-try', '/usr/lib64', '/usr/lib64', '--symlink', 'usr/lib64', '/lib64',
              '--ro-bind', base, '/python', '--ro-bind', packages, '/packages',
              '--ro-bind', str(ROOT/'py/diffo_hypothesis/src'), '/sdk',
              '--ro-bind', source.name, '/worker.py', '--dev', '/dev', '--proc', '/proc',
              '--tmpfs', '/tmp', '--chdir', '/tmp', '--setenv', 'HOME', '/tmp',
              '--setenv', 'PYTHONPATH', '/packages:/sdk', '/python/bin/python3', '-BS', '/worker.py']
    manifest = target/'diffo.toml'
    text = manifest.read_text()
    header = '[generators]\n'
    if text.count(header) != 1:
        raise ValueError('expected one generators table in the target manifest')
    manifest.write_text(text.replace(header, header + f'{GENERATED} = {json.dumps(worker, ensure_ascii=False)}\n'))
    with (out/'generator-check.json').open('w') as result:
        subprocess.run([sys.executable, '-IB', checker or recipe/'check.py', '--target', target, '--generator', GENERATED],
                       stdout=result, check=True)
    return {'writer': 'codex exec', 'prompt_sha256': hashlib.sha256(packet.read_bytes()).hexdigest(),
            'source_sha256': hashlib.sha256(code).hexdigest()}


