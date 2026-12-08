import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
from types import SimpleNamespace

from cycle_input.check import SDK_REPLAY
from interval_input.check import exchange

import pytest

import cycle_accept
import cycle_worker
from cycle_input.check import invalid_inputs, unpack


TT = [0, 0, 2, 0, 2, 1, 2]
TC = [1, 0, 2, 0, 2, 0, 3, 1, 2, 1, 3]


def frame(rows):
    return json.dumps(rows).encode('ascii') + b'\n'


def test_whole_observation_preserves_multiplicity_and_oriented_terms():
    oriented = [0, 2, 0, 2, 0, 2, 0]
    rows = [TT, TT, oriented, TC]
    expected = {'ok': {'list': [{'list': [{'int': str(i)} for i in r]} for r in rows]}}
    assert cycle_worker.native_result(frame(rows), 4) == expected
    assert cycle_accept.answer(json.dumps(rows)) == expected
    assert cycle_accept.answer(json.dumps(rows[1:])) != expected


@pytest.mark.parametrize('rows', [[TC, TT], [[0, 0, 2, 1, 2, 0, 2]], [TT[:-1]],
                                  [[False, *TT[1:]]], [TC + [2]], [2], [True], {}])
def test_invalid_or_noncanonical_rows_fail_without_being_repaired(rows):
    with pytest.raises(ValueError):
        cycle_worker.native_result(frame(rows), 4)
    with pytest.raises(ValueError):
        cycle_accept.answer(json.dumps(rows))


@pytest.mark.parametrize('f', [b'[]', b'', b' ' * (128 * 1024) + b'[]\n'])
def test_native_frame_requires_bounded_complete_reply(f):
    with pytest.raises(ValueError):
        cycle_worker.native_result(f, 2)


def test_grade_preserves_plain_probe_order_and_repeated_coordinates():
    assert {len(p) for p in cycle_accept.PROBES} == {2, 4, 6, 8}
    for seq in cycle_accept.PROBES:
        tagged = cycle_accept.value(seq)
        assert unpack(tagged) == tuple(seq)
        assert cycle_worker.sequence(tagged) == seq
    for seq in ([True, 0], [1, 0.0], [0, 0], [9, -8], [1, 1], [1, -9], [1], [1, 0] * 5):
        with pytest.raises(ValueError):
            cycle_accept.value(seq)


@pytest.mark.parametrize('side,budget,kind', [('original', 'budget', 'setup'), ('lean', 'precondition', 'type')])
def test_invalid_wire_input_never_reaches_native_process(side, budget, kind):
    outside, malformed = invalid_inputs()
    for values, label in ((outside, budget), (malformed, kind)):
        for value in values:
            assert unpack(value) is None
            assert cycle_worker.handle(side, None, {'op': 'run', 'theorem': 'observation', 'value': value}) == {'rejected': label}


def test_native_request_forwards_positions_verbatim():
    worker = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(frame([TT, TT])))
    seq = [8, -8, 1, 0]
    req = {'op': 'run', 'theorem': 'observation', 'value': cycle_accept.value(seq)}
    assert cycle_worker.handle('original', worker, req) == cycle_accept.answer(json.dumps([TT, TT]))
    assert json.loads(worker.stdin.getvalue()) == seq


def test_grade_records_native_disagreement_but_rejects_worker_disagreement(tmp_path):
    build = tmp_path / 'build'
    build.mkdir()
    for name in ('interval_worker.py', 'cycle_worker.py'):
        shutil.copyfile(Path(__file__).with_name(name), tmp_path / name)
    # Native fixture: the two implementations intentionally differ only in
    # multiplicity, not the set of rows. Both adapters must faithfully report it.
    (build / 'worker.py').write_text(
        f'import json,sys\nfor line in sys.stdin:\n print(json.dumps([{TT!r}]*2 if len(json.loads(line))==4 else []), flush=True)\n')
    src = tmp_path / 'lean.c'
    src.write_text('#include <stdio.h>\n#include <string.h>\nint main(void){char line[64];'
                   'while(fgets(line,sizeof(line),stdin)){puts(!strncmp(line,"[1,0]",5) ? "[]" : '
                   + json.dumps(json.dumps([TT])) + ');fflush(stdout);}return 0;}')
    subprocess.run(['cc', '-o', build / 'lean-worker', src], check=True)
    direct = {'original': ['[]', json.dumps([TT, TT])], 'lean': ['[]', json.dumps([TT])]}
    (tmp_path / 'diffo.toml').write_text(''.join(
        f'[{s}]\nrun = {json.dumps([sys.executable, "-IB", "cycle_worker.py", s])}\n' for s in direct))
    probes = [[1, 0], [2, -1, 5, -4]]
    grade = cycle_accept.accept(tmp_path, probes, direct)
    assert grade['accepted'] and grade['mismatch_count'] == 1
    for side, rows in direct.items():
        assert grade['sides'][side]['observed'] == list(map(cycle_accept.answer, rows))
        assert grade['sides'][side]['fresh_processes'] == 2
    with pytest.raises(ValueError, match='original run'):
        cycle_accept.accept(tmp_path, probes, {**direct, 'original': direct['lean']})


def test_grade_rejects_a_strategy_restricted_to_minimal_cycles(tmp_path):
    narrowed = tmp_path / 'candidate.py'
    narrowed.write_text('from hypothesis import strategies as st\nCYCLES = st.just([1,0])\n')
    cases = [[472, 64], [473, 64], [472, 0], '', '00'*64]
    def replay(mode):
        return exchange(tmp_path, [sys.executable, '-c', SDK_REPLAY, mode, str(narrowed)], cases)
    ref = replay('reference')
    assert ref != replay('exported')
    assert ref[0] != ref[1] and ref[2] == {'samples': []}
    assert ref[3] == {'protocol_error': 'no sample for apply_cycle in 0 bytes'}
    assert all(unpack(v) is not None for v in ref[0]['samples'])
