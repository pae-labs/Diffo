import json
from pathlib import Path
import shutil
import subprocess
import sys

import pytest

from text_adapter_accept import accept
from text_worker import decode_frame


@pytest.mark.parametrize(('wire', 'expected'), [
    (b'-\n', None), (b'+\n', ''),
    (b'+' + ' é\n\x00界🙂 '.encode().hex().encode() + b'\n', ' é\n\x00界🙂 '),
])
def test_native_frame_preserves_optional_text(wire, expected):
    assert decode_frame(wire) == expected


@pytest.mark.parametrize('wire', [b'', b'-', b'+00', b'--\n', b'\n', b'+0\n',
                                  b'+AA\n', b'+ 61\n', b'+61\r\n', b'+ff\n', b'+\xff\n'])
def test_malformed_native_frame_fails(wire):
    with pytest.raises(ValueError):
        decode_frame(wire)


def manifest(path, original, lean):
    (path / 'diffo.toml').write_text(
        f'[original]\nrun={json.dumps(original)}\n[lean]\nrun={json.dumps(lean)}\n'
        '[[unit]]\nname="apply_text"\ntheorem="observation"\n')


@pytest.fixture
def workers(tmp_path):
    # Two independent fixture executables; the manifest alone selects their roles.
    # Neither should see the build directory or the host environment through bwrap.
    source = tmp_path / 'fixture.c'
    source.write_text(r'''#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>
int main(void) {
    if (getenv("ADAPTER_TEST_SECRET") || access(HOST_FILE, F_OK) == 0) return 2;
    char buf[128];
    while (fgets(buf, sizeof(buf), stdin)) {
        size_t n = strlen(buf);
        if (n < 2 || buf[n-1] != '\n') return 3;
        if (buf[0] == 'e') {
            putchar('+');
            for (size_t i = 1; i < n-1; ++i) printf("%02x", (unsigned char) buf[i]);
            putchar('\n');
        } else if (buf[0] == 'r') {
            puts(RESULT);
        } else return 4;
        fflush(stdout);
    }
    return ferror(stdin) != 0;
}''')
    build = tmp_path / 'build'
    build.mkdir()
    for side, result in [('original', '+'), ('lean', '-')]:
        subprocess.run(['cc', '-o', build / f'{side}-worker',
                        f'-DHOST_FILE={json.dumps(str(source))}', f'-DRESULT="{result}"', source],
                       check=True)
    shutil.copyfile(Path(__file__).with_name('text_worker.py'), tmp_path / 'text_worker.py')
    prefix = [sys.executable, '-IB', 'text_worker.py']
    manifest(tmp_path, [*prefix, 'original'], [*prefix, 'lean'])
    return tmp_path, prefix


def test_accept_does_not_confuse_different_endpoints_with_bad_adapters(workers, monkeypatch):
    target, _ = workers
    monkeypatch.setenv('ADAPTER_TEST_SECRET', 'must not leak')
    probes = ['', '  é界🙂 ', '~' * 16]
    receipt = accept(target, probes, {'original': [''] * 3, 'lean': [None] * 3})
    assert receipt['accepted'] is True
    assert receipt['mismatches'] == [{'input': s, 'original': '', 'lean': None} for s in probes]
    assert receipt['theorem'] == 'unchecked'


def test_manifest_sending_original_requests_to_lean_fails_own_oracle(workers):
    target, prefix = workers
    manifest(target, [*prefix, 'lean'], [*prefix, 'lean'])
    with pytest.raises(ValueError, match='original.*run'):
        accept(target, [''], {'original': [''], 'lean': [None]})


def test_invalid_expected_list_cannot_vacuously_accept(tmp_path):
    with pytest.raises(ValueError, match='probe'):
        accept(tmp_path, [], {'original': [], 'lean': []})


@pytest.mark.parametrize(('defect', 'expected_diagnostic'), [
    ('asserts_theorem', 'lean check_q'), ('skips_budget', 'lean run'),
    ('coerces_integer', 'lean run'), ('changes_across_processes', 'lean run'),
])
def test_accept_detects_bad_manifest_worker(tmp_path, defect, expected_diagnostic):
    # A worker that agrees with the direct function on valid runs can still
    # manufacture a theorem, accept invalid inputs, or change on a fresh launch.
    script = tmp_path / 'faulty.py'
    script.write_text('''import json, sys
from pathlib import Path
side, defect = sys.argv[1:]
marker = Path("already-ran-" + side)
second = marker.exists()
marker.touch()
for line in sys.stdin:
    msg = json.loads(line)
    value = msg["value"]
    if msg["op"] == "echo":
        reply = {"ok": value}
    elif msg["op"] == "check_q":
        reply = {"q": "holds" if defect == "asserts_theorem" else "unchecked"}
    elif "str" not in value and defect != "coerces_integer":
        reply = {"rejected": "type" if side == "lean" else "setup"}
    elif value.get("str", "") != "" and defect != "skips_budget":
        reply = {"rejected": "precondition" if side == "lean" else "budget"}
    elif second and defect == "changes_across_processes":
        reply = {"ok": {"str": ""}}
    else:
        reply = {"ok": {"none": None}}
    print(json.dumps(reply), flush=True)
''')
    command = [sys.executable, '-IB', str(script)]
    manifest(tmp_path, [*command, 'original', 'none'], [*command, 'lean', defect])
    with pytest.raises(ValueError, match=expected_diagnostic):
        accept(tmp_path, [''], {'original': [None], 'lean': [None]})
