import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
from types import SimpleNamespace

import pytest

from interval_accept import PROBES, accept, answer, value
from interval_input.check import SDK_REPLAY, exchange, invalid_inputs, unpack
from interval_worker import handle


def pair(a, b):
    return {'tuple': [{'int': str(a)}, {'int': str(b)}]}


def step(flag, *pairs):
    return {'tuple': [{'bool': flag}, {'list': [pair(a, b) for a, b in pairs]}]}


def test_native_wire_keeps_step_order_all_ranges_and_actual_change_flag():
    seq = [(-127, 127), (5, -6), (0, 0)]
    # Deliberately noncanonical set states. This is transport, not a set oracle.
    trace = '[[true,[[4,1],[-1,0],[4,1]]],[false,[]],[false,[[0,0]]]]'
    expected = {'ok': {'list': [step(True, (4, 1), (-1, 0), (4, 1)), step(False), step(False, (0, 0))]}}
    worker = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(trace.encode() + b'\n'))
    v = {'list': [pair(*p) for p in seq]}
    assert value(seq) == v
    assert unpack(v) == tuple(seq)
    assert handle('original', None, {'op': 'echo', 'value': v}) == {'ok': v}
    assert handle('original', worker, {'op': 'run', 'theorem': 'observation', 'value': v}) == expected
    assert json.loads(worker.stdin.getvalue()) == [list(p) for p in seq]
    assert worker.stdin.getvalue().endswith(b'\n')
    assert answer(trace) == expected


@pytest.mark.parametrize('seq', [[(True, 0)], [(0, False)], [(-128, 0)], [(0, 128)], [(0, 0)] * 9,
                                 [(0,)], [(0, 0, 1)], (0, 1), None])
def test_invalid_independent_probe(seq):
    with pytest.raises(ValueError):
        value(seq)


@pytest.mark.parametrize('raw', ['{}', '[null]', '[[0,[]]]', '[[1,[]]]', '[[false,[[true,1]]]]',
                                 '[[false,[[1,false]]]]', '[[true,[[1,1.0]]]]', '[[false,[[1]]]]',
                                 '[[false,[[1,"0"]]]]', '[[false,{}]]', '[[false,[],null]]'])
def test_malformed_native_results_do_not_become_observations(raw):
    with pytest.raises(ValueError):
        answer(raw)
    worker = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(raw.encode() + b'\n'))
    with pytest.raises(ValueError):
        handle('lean', worker, {'op': 'run', 'theorem': 'observation', 'value': value([(1, 1)])})


@pytest.mark.parametrize('frame', [b'[]', b'[]\n', b'[[true,[]],[false,[]]]\n'])
def test_run_requires_one_complete_step_per_insertion(frame):
    worker = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(frame))
    with pytest.raises(ValueError):
        handle('lean', worker, {'op': 'run', 'theorem': 'observation', 'value': value([(1, 1)])})


def test_invalid_tagged_inputs_rejected_before_either_native_runs():
    outside, malformed = invalid_inputs()
    for v in [*outside, *malformed]:
        assert unpack(v) is None
        for side, reason in [('lean', 'precondition' if v in outside else 'type'),
                             ('original', 'budget' if v in outside else 'setup')]:
            assert handle(side, None, {'op': 'run', 'theorem': 'observation', 'value': v}) == {'rejected': reason}


def test_gate_separates_source_disagreement_from_adapter_mismatch(tmp_path):
    build = tmp_path / 'build'
    build.mkdir()
    src = tmp_path / 'fixture.c'
    src.write_text('''#include <stdio.h>
#include <string.h>
int main(void) {
    char line[256];
    while (fgets(line, sizeof(line), stdin)) {
        if (!strcmp(line, "[]\\n")) puts("[]");
        else puts(TRACE);
        fflush(stdout);
    }
    return 0;
}
''')
    probes = [[], [(1, 2)]]
    direct = {'original': ['[]', '[[true,[[1,2]]]]'], 'lean': ['[]', '[[false,[[1,2]]]]']}
    for side, rows in direct.items():
        subprocess.run(['cc', '-DTRACE=' + json.dumps(rows[1]), '-o', build / f'{side}-worker', src], check=True)
    shutil.copyfile(Path(__file__).with_name('interval_worker.py'), tmp_path / 'interval_worker.py')
    (tmp_path / 'diffo.toml').write_text(''.join(
        f'[{side}]\nrun = {json.dumps([sys.executable, "-IB", "interval_worker.py", side])}\n' for side in direct))
    gate = accept(tmp_path, probes, direct)
    assert gate['abi'] == 'interval-set-trace' and gate['theorem'] == 'unchecked'
    assert gate['mismatches'] == [{'input': value(probes[1]), 'original': answer(direct['original'][1]),
                                   'lean': answer(direct['lean'][1]), 'original_raw': direct['original'][1],
                                   'lean_raw': direct['lean'][1]}]
    for side in direct:
        assert gate['sides'][side]['observed'] == [answer(s) for s in direct[side]]
        assert gate['sides'][side]['fresh_processes'] == 2
    with pytest.raises(ValueError, match='original.*run'):
        accept(tmp_path, probes, {**direct, 'original': direct['lean']})
    with pytest.raises(ValueError, match='step'):
        accept(tmp_path, probes, {**direct, 'original': ['[]', '[]']})


def test_sdk_oracle_rejects_narrowed_or_reordered_export(tmp_path):
    candidate = tmp_path / 'export.py'
    candidate.write_text('from hypothesis import strategies as st\nn=st.integers(-127,127)\n'
                         'INTERVALS=st.lists(st.tuples(n,n),max_size=8)\n')
    cases = [[623, 24], [624, 24], [624, 0], '', 'ff'*128, '00'*128]

    def replay(mode):
        return exchange(tmp_path, [sys.executable, '-c', SDK_REPLAY, mode, str(candidate)], cases)

    expected = replay('reference')
    assert replay('exported') == expected
    assert expected[0] != expected[1] and expected[2] == {'samples': []}
    assert expected[3] == {'protocol_error': 'no sample for apply_intervals in 0 bytes'}
    candidate.write_text('from hypothesis import strategies as st\nINTERVALS=st.just([])\n')
    assert replay('exported') != expected
    assert all(unpack(value(s)) == tuple(s) for s in PROBES)


def test_gate_rejects_tagged_number_in_place_of_false(tmp_path):
    adapter = tmp_path / 'adapter.py'
    adapter.write_text('''import json, sys
for line in sys.stdin:
    request = json.loads(line)
    result = (request['value'] if request['op'] == 'echo'
              else {'list': [{'tuple': [{'bool': 0}, {'list': []}]}]})
    print(json.dumps({'ok': result}), flush=True)
''')
    command = json.dumps([sys.executable, '-IB', str(adapter)])
    (tmp_path / 'diffo.toml').write_text(f'[original]\nrun = {command}\n[lean]\nrun = {command}\n')
    direct = {side: ['[[false,[]]]'] for side in ('original', 'lean')}
    with pytest.raises(ValueError, match=r"original run .*'bool': False.*'bool': 0"):
        accept(tmp_path, [[(0, 0)]], direct)


def test_unexpected_numeric_endpoints_remain_visible_in_observations():
    raw = '[[false,[[128,-128]]]]'
    observed = {'ok': {'list': [step(False, (128, -128))]}}
    worker = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(raw.encode() + b'\n'))
    assert answer(raw) == observed
    assert handle('lean', worker, {'op': 'run', 'theorem': 'observation', 'value': value([(0, 0)])}) == observed
