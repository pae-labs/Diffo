import io
import json
from pathlib import Path
import shutil
import subprocess
import sys
from types import SimpleNamespace

import pytest

from numeric_accept import accept, answer, value
from numeric_input.check import unpack
from numeric_worker import handle, julia_runtime_mounts, lean_runtime_mounts, native_result


BITS = 'i32-f64'
TRIPLE = 'u64-bezout'
DIGITS = 'f64-digits-out'
INT8 = 'julia-int8-pair'
U = 2**64 - 1
I = 2**127


@pytest.mark.parametrize('abi,args,frame', [
    (BITS, (-2**31,), b'-2147483648\n'), (BITS, (2**31-1,), b'2147483647\n'),
    (TRIPLE, (U, 0), b'18446744073709551615 0\n'),
    (INT8, (-128, 127), b'-128 127\n'), (INT8, (0, -1), b'0 -1\n'),
    (DIGITS, (1,), b'1\n'), (DIGITS, (0x7fefffffffffffff,), b'9218868437227405311\n'),
])
def test_native_echo_and_independent_input_checker(abi, args, frame):
    pipes = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(frame))
    v = value(args, abi)
    assert unpack(abi, v) == args
    assert handle('lean', abi, pipes, {'op': 'echo', 'value': v}) == {'ok': v}
    assert pipes.stdin.getvalue() == b'e ' + frame


def test_native_echo_must_keep_argument_order():
    pipes = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO(b'2 1\n'))
    with pytest.raises(ValueError, match='echo'):
        handle('lean', TRIPLE, pipes, {'op': 'echo', 'value': value((1, 2))})


@pytest.mark.parametrize('abi,bad,domain_error', [
    (BITS, {'int': str(-2**31-1)}, True), (BITS, {'int': str(2**31)}, True),
    (BITS, {'int': True}, False), (BITS, {'int': '-0'}, False), (BITS, {'int': '١'}, False),
    (TRIPLE, {'tuple': [{'int': '0'}, {'int': str(U + 1)}]}, True),
    (TRIPLE, {'tuple': [{'int': '-1'}, {'int': '1'}]}, True),
    (TRIPLE, {'tuple': [{'int': '00'}, {'int': '0'}]}, False),
    (TRIPLE, {'tuple': [{'int': '1', 'x': 1}, {'int': '0'}]}, False),
    (TRIPLE, {'int': '0'}, False), (BITS, {'tuple': [{'int': '0'}]}, False),
    (INT8, {'tuple': [{'int': '-129'}, {'int': '127'}]}, True),
    (INT8, {'tuple': [{'int': '-128'}, {'int': '128'}]}, True),
    (INT8, {'tuple': [{'int': '-01'}, {'int': '0'}]}, False),
    (INT8, {'tuple': [{'int': '0'}, {'int': False}]}, False),
    (INT8, {'tuple': [{'int': '0'}]}, False),
    (DIGITS, {'int': '0'}, True), (DIGITS, {'int': '-1'}, True),
    (DIGITS, {'int': str(0x7ff0000000000000)}, True), (DIGITS, {'int': str(1 << 63)}, True),
    (DIGITS, {'int': str(0x7ff8000000000000)}, True), (DIGITS, {'int': '01'}, False),
])
def test_impossible_inputs_rejected_by_both_workers_and_generator_gate(abi, bad, domain_error):
    assert unpack(abi, bad) is None
    for side, reason in [('original', 'budget' if domain_error else 'setup'),
                         ('lean', 'precondition' if domain_error else 'type')]:
        assert handle(side, abi, None, {'op': 'run', 'theorem': 'observation', 'value': bad}) == {'rejected': reason}


@pytest.mark.parametrize('bits', [0, 1, 1 << 63, 0x7ff8000000000001, 0xfff8000000000001, U])
def test_f64_answers_preserve_all_bits(bits):
    assert native_result(f'{bits}\n'.encode(), BITS) == answer(str(bits)) == {'ok': {'int': str(bits)}}


def test_triple_answer_preserves_128_bit_signed_limits():
    raw = f'{U} {-I} {I - 1}'
    assert native_result((raw + '\n').encode(), TRIPLE) == answer(raw) == {
        'ok': {'tuple': [{'int': str(U)}, {'int': str(-I)}, {'int': str(I - 1)}]}}


@pytest.mark.parametrize('abi,raw', [(TRIPLE, f'{U + 1} {I} {-I - 1}'), (TRIPLE, f'-1 0 {10**900}'),
                                     (DIGITS, '1 1 2147483648')])
def test_lean_result_outside_the_original_type_is_an_observation(abi, raw):
    v = value((1,) if abi == DIGITS else (1, 2), abi)
    request = {'op': 'run', 'theorem': 'observation', 'value': v}
    def pipes():
        return SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO((raw + '\n').encode()))
    got = handle('lean', abi, pipes(), request)
    assert got == answer(raw, abi, 'lean')
    assert [next(iter(n.values())) for n in got['ok']['tuple']] == raw.split(' ')
    with pytest.raises(ValueError):
        handle('original', abi, pipes(), request)


def test_lean_integer_has_a_transport_limit():
    raw = f'1 0 {10**1000}'
    with pytest.raises(ValueError):
        native_result((raw + '\n').encode(), TRIPLE, 'lean')
    with pytest.raises(ValueError):
        answer(raw, TRIPLE, 'lean')


@pytest.mark.parametrize('raw,expected', [
    ('-128', {'ok': {'int': '-128'}}), ('127', {'ok': {'int': '127'}}), ('0', {'ok': {'int': '0'}}),
    *[('!' + error, {'error': error + ': '}) for error in ('OverflowError', 'DivideError', 'DomainError', 'InexactError')],
])
def test_julia_integer_or_declared_exception_is_an_observation(raw, expected):
    assert native_result((raw + '\n').encode(), INT8) == answer(raw, abi=INT8) == expected


@pytest.mark.parametrize('raw', ['-129', '128', '+1', '-0', '00', '١', '1 2', '', '!MethodError',
                                 'OverflowError', '!OverflowError ', '!OverflowError: message', '!DivideError\r'])
def test_bad_julia_results_are_not_domain_observations(raw):
    with pytest.raises(ValueError):
        native_result((raw + '\n').encode(), INT8)
    with pytest.raises(ValueError):
        answer(raw, abi=INT8)


@pytest.mark.parametrize('n,digits,decpt', [(0, '', 0), (9, '000120', -323), (0, '9' * 256, -2**31),
                                           (2**31 - 1, '0', 2**31 - 1)])
def test_digit_results_preserve_all_three_independent_outputs(n, digits, decpt):
    raw = f'{n} {digits} {decpt}'
    pipes = SimpleNamespace(stdin=io.BytesIO(), stdout=io.BytesIO((raw + '\n').encode()))
    result = handle('original', DIGITS, pipes, {'op': 'run', 'theorem': 'observation', 'value': {'int': '1'}})
    assert pipes.stdin.getvalue() == b'r 1\n'
    assert result == answer(raw, abi=DIGITS) == {'ok': {'tuple': [
        {'int': str(n)}, {'str': digits}, {'int': str(decpt)}]}}


@pytest.mark.parametrize('raw', ['-1 0 0', '2147483648 0 0', '01 0 0', '1 x 0', '1 ١ 0', '1 1a 1',
                                 '1 1 +1', '1 0 -2147483649', '1 0 2147483648', '1 ' + '0'*257 + ' 1'])
def test_malformed_digit_observations_are_not_comparable(raw):
    with pytest.raises(ValueError):
        answer(raw, abi=DIGITS)
    with pytest.raises(ValueError):
        native_result((raw + '\n').encode(), DIGITS)


@pytest.mark.parametrize('args', [(0,), (-1,), (0x7ff0000000000000,), (1 << 63,), (True,), (1, 2)])
def test_digit_acceptance_rejects_invalid_probe_tuple(args):
    with pytest.raises(ValueError):
        value(args, abi=DIGITS)


@pytest.mark.parametrize('abi,frame', [
    (BITS, b'0'), (BITS, b'0\r\n'), (BITS, b'-1\n'), (BITS, b'00\n'), (BITS, b'+1\n'),
    (BITS, f'{U + 1}\n'.encode()), (BITS, b'0 1 2\n'), (TRIPLE, b'1\n'),
    (TRIPLE, b'-1 0 0\n'), (TRIPLE, b'1 -0 0\n'), (TRIPLE, b'1  0 0\n'),
    (TRIPLE, f'0 {I} 0\n'.encode()), (TRIPLE, f'1 0 {-I - 1}\n'.encode()),
    (TRIPLE, f'{U + 1} 0 0\n'.encode()),
])
def test_native_result_rejects_wrong_shape_spelling_or_range(abi, frame):
    with pytest.raises(ValueError):
        native_result(frame, abi)


@pytest.mark.parametrize('abi,probes,a,b', [
    (BITS, [(-1,), (2,)], '0', '9223372036854775808'),
    (TRIPLE, [(U, 0), (0, U)], f'{U} {-I} 1', f'{U} 1 {-I}'),
    (DIGITS, [(1,), (0x7fefffffffffffff,)], '4 001 2', '3 001 2'),
    (INT8, [(-128, 0), (-128, -128)], '!OverflowError', '-128'),
    (INT8, [(0, 0), (0, -128)], '!DivideError', '!DomainError'),
    (INT8, [(0, 0), (-128, -128)], '!OverflowError', '!OverflowError'),
])
def test_qualification_separates_observation_mismatch_from_wrong_worker(tmp_path, abi, probes, a, b):
    build = tmp_path / 'build'
    build.mkdir()
    if abi == INT8:
        make_julia_receipt(build, tmp_path/'runtime')
    endpoint = tmp_path / 'endpoint.c'
    endpoint.write_text('''#include <stdio.h>
int main(void) {
    char line[128];
    while (fgets(line, sizeof(line), stdin)) {
        if (line[0] == 'e') fputs(line + 2, stdout);
        else if (line[0] == 'r') puts(RESULT);
        else return 1;
        fflush(stdout);
    }
    return 0;
}
''')
    for side, result in [('original', a), ('lean', b)]:
        subprocess.run(['cc', f'-DRESULT="{result}"', '-o', build/f'{side}-worker', endpoint], check=True)
    shutil.copyfile(Path(__file__).with_name('numeric_worker.py'), tmp_path/'numeric_worker.py')
    (tmp_path/'numeric-abi.json').write_text(json.dumps({'abi': abi}))
    (tmp_path/'diffo.toml').write_text(''.join(
        f'[{side}]\nrun = {json.dumps([sys.executable, "-IB", "numeric_worker.py", side])}\n'
        for side in ('original', 'lean')))
    direct = {'original': [a, a], 'lean': [b, b]}
    receipt = accept(tmp_path, probes, direct)
    assert receipt['accepted'] and receipt['theorem'] == 'unchecked'
    assert receipt['mismatch_count'] == (len(probes) if a != b else 0)
    assert [q['q'] for q in receipt['sides']['lean']['check_q']] == ['unchecked'] * len(probes)
    assert receipt['inputs'] == [value(args, abi=abi) for args in probes]
    for side in direct:
        assert receipt['sides'][side]['raw_direct'] == direct[side]
        assert receipt['sides'][side]['observed'] == [answer(raw, abi) for raw in direct[side]]
        assert receipt['sides'][side]['fresh_processes'] == 2
    with pytest.raises(ValueError, match='original.*run'):
        accept(tmp_path, probes, {**direct, 'original': ['0' if a == b else b, a]})
    with pytest.raises(ValueError):
        accept(tmp_path, probes, {**direct, 'original': ['0 1 2' if abi == BITS else '0', a]})


def test_interpreted_worker_mounts_only_declared_toolchain_and_package_libraries(tmp_path):
    assert lean_runtime_mounts(tmp_path) == []  # Standalone worker.
    root = tmp_path/'toolchain'
    for relative in ['bin/lean', 'lib/lean/Init.olean']:
        path = root/relative
        path.parent.mkdir(parents=True)
        path.touch()
    lib = tmp_path/'my-package/.lake/build/lib/lean'
    lib.mkdir(parents=True)
    receipt = tmp_path/'lean-runtime.json'
    receipt.write_text(json.dumps({'toolchain': str(root), 'packages': {'my-package': str(lib)}}))
    assert lean_runtime_mounts(tmp_path) == [
        '--ro-bind', str(root), '/lean', '--ro-bind', str(tmp_path), '/build',
        '--ro-bind', str(Path('/bin/sh').resolve()), '/bin/sh', '--ro-bind', str(lib), '/packages/my-package']
    receipt.write_text(json.dumps({'toolchain': str(root), 'packages': {'my-package': str(tmp_path)}}))
    with pytest.raises(ValueError, match='package build library'):
        lean_runtime_mounts(tmp_path)


def make_julia_receipt(build, root):
    for relative in ('bin/julia', 'lib/libjulia.so', 'lib/julia/sys.so'):
        path = root/relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.touch()
    (build/'julia-runtime.json').write_text(json.dumps({'root': str(root)}))


def test_julia_worker_mounts_only_installed_runtime_and_generated_build(tmp_path):
    build = tmp_path/'build'
    build.mkdir()
    root = tmp_path/'runtime'
    make_julia_receipt(build, root)
    assert julia_runtime_mounts(build) == [
        '--ro-bind', str(root), '/julia', '--ro-bind', str(build), '/build',
        '--ro-bind', str(Path('/bin/sh').resolve()), '/bin/sh']


@pytest.mark.parametrize('receipt', ['{}', '{"root":"relative"}', '{"root":"/"}', '{"root":false}',
                                    '{"root":"/","other":"mount"}', '{"root":"/","root":"/"}'])
def test_julia_worker_rejects_invalid_mount_receipt(tmp_path, receipt):
    (tmp_path/'julia-runtime.json').write_text(receipt)
    with pytest.raises(ValueError):
        julia_runtime_mounts(tmp_path)
