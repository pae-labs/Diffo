import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
from types import SimpleNamespace

import pytest

from word_accept import accept, answer, value
from word_worker import handle, native_result


@pytest.mark.parametrize(('frame', 'kind'), [
    (b'4294967295\n', 'i32'), (b'-1\n', 'u32'), (b'2147483648\n', 'i32'),
    (b'-2147483649\n', 'i32'), (b'4294967296\n', 'u32'), (b'01\n', 'u32'),
    (b'+1\n', 'i32'), (b'-0\n', 'i32'), (b'1 \n', 'u32'), (b'1', 'i32'),
])
def test_native_result_checks_raw_before_canonicalization(frame, kind):
    with pytest.raises(ValueError):
        native_result(frame, kind)


def test_signed_boundary_keeps_word_bits():
    assert answer(native_result(b'-2147483648\n', 'i32')) == {'ok': {'int': '2147483648'}}


def test_echo_preserves_order_duplicates_and_high_word():
    v = value([7, 0, 7], 2**32 - 1)
    io_pair = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(b'4294967295 7 0 7\n'))
    assert handle('original', 'i32', io_pair, {'op': 'echo', 'value': v}) == {'ok': v}
    assert io_pair.stdin.getvalue() == b'e 4294967295 7 0 7\n'


def test_native_echo_cannot_silently_sort():
    io_pair = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(b'0 1 2\n'))
    with pytest.raises(ValueError, match='echo'):
        handle('lean', 'u32', io_pair, {'op': 'echo', 'value': value([2, 1], 0)})


@pytest.mark.parametrize(('bad', 'reason'), [
    ({'tuple': [{'list': []}, {'int': '01'}]}, 'type'),
    ({'tuple': [{'list': [{'int': True}]}, {'int': '0'}]}, 'type'),
    ({'tuple': [{'list': []}, {'int': '0', 'str': '0'}]}, 'type'),
    (value([0] * 17, 0), 'precondition'), (value([2**32], 0), 'precondition'),
    (value([], -1), 'precondition'),
])
def test_rejected_values_never_reach_native(bad, reason):
    assert handle('lean', 'u32', None, {'op': 'run', 'theorem': 'observation', 'value': bad}) == {'rejected': reason}


@pytest.fixture
def workers(tmp_path):
    build = tmp_path / 'build'
    build.mkdir()
    source = tmp_path / 'endpoint.c'
    source.write_text('''#include <stdio.h>
int main(void) {
    char buf[200];
    while (fgets(buf, sizeof(buf), stdin)) {
        if (buf[0] == 'e') fputs(buf + 2, stdout);
        else if (buf[0] == 'r') puts(buf[2] == '0' ? ZERO_RESULT : "12");
        else return 3;
        fflush(stdout);
    }
    return 0;
}
''')
    for side, raw in [('original', '-1'), ('lean', '4294967295')]:
        subprocess.run(['cc', '-o', build / f'{side}-worker', f'-DZERO_RESULT="{raw}"', source], check=True)
    shutil.copyfile(Path(__file__).with_name('word_worker.py'), tmp_path / 'word_worker.py')
    (tmp_path / 'word-abi.json').write_text(json.dumps({'original_result': 'i32', 'lean_result': 'u32'}))
    (tmp_path / 'diffo.toml').write_text(''.join(
        f'[{side}]\nrun = {json.dumps([sys.executable, "-IB", "word_worker.py", side])}\n'
        for side in ('original', 'lean')))
    return tmp_path


def test_accept_keeps_raw_evidence_and_compares_bits(workers):
    probes = [([], 0), ([3, 1, 3], 9)]
    direct = {'original': [-1, 12], 'lean': [4294967295, 12]}
    receipt = accept(workers, probes, direct)
    assert receipt['mismatch_count'] == 0
    assert receipt['theorem'] == 'unchecked'
    for side in direct:
        assert receipt['sides'][side]['raw_direct'] == direct[side]
        assert receipt['sides'][side]['fresh_processes'] == 2
    with pytest.raises(ValueError, match='original.*run'):
        accept(workers, probes, {**direct, 'original': [-1, 7]})
    with pytest.raises(ValueError, match='i32'):
        accept(workers, probes, {**direct, 'original': [4294967295, 12]})


def test_mismatch_is_not_an_adapter_failure(workers):
    source = workers / 'endpoint.c'
    subprocess.run(['cc', '-o', workers / 'build/lean-worker', '-DZERO_RESULT="0"', source], check=True)
    receipt = accept(workers, [([], 0)], {'original': [-1], 'lean': [0]})
    assert receipt['accepted']
    assert receipt['mismatches'] == [{'input': value([], 0), 'original': 4294967295, 'lean': 0,
                                      'original_raw': -1, 'lean_raw': 0}]
