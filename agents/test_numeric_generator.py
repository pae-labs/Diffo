import sys

import pytest

from numeric_input.check import BOUNDARIES, SDK_REPLAY, exchange, invalid_inputs, unpack


@pytest.mark.parametrize('abi,strategy', [
    ('i32-f64', 'st.integers(min_value=-2**31, max_value=2**31-1)'),
    ('u64-bezout', 'st.tuples(st.integers(0, 2**64-1), st.integers(0, 2**64-1))'),
    ('f64-digits-out', 'st.integers(min_value=1, max_value=0x7fefffffffffffff)'),
    ('julia-int8-pair', 'st.tuples(st.integers(-128, 127), st.integers(-128, 127))'),
])
def test_sdk_oracle_uses_seed_and_bytes_not_the_protocol_loop(tmp_path, abi, strategy):
    # Export only a strategy: the oracle must not use a model-written handler.
    export = tmp_path/'candidate.py'
    export.write_text(f'from hypothesis import strategies as st\nNUMERIC = {strategy}\n')
    cases = [[91, 16], [92, 16], [91, 0], '', '00'*64, '01'*64, '55'*64]

    def replay(mode):
        return exchange(tmp_path, [sys.executable, '-c', SDK_REPLAY, abi, mode, str(export)], cases)

    reference = replay('reference')
    assert replay('exported') == reference
    first, second, empty, overrun, *fuzz = reference
    assert first != second and len(first['samples']) == 16 and empty == {'samples': []}
    assert overrun == {'protocol_error': 'no sample for apply_numeric in 0 bytes'}
    valid = {unpack(abi, row['sample']) for row in fuzz if 'sample' in row}
    assert None not in valid and len(valid) > 1

    # A generator replaying a narrower exported strategy is still unqualified.
    export.write_text('from hypothesis import strategies as st\nNUMERIC = st.just(0)\n')
    assert replay('exported') != reference


def test_positive_f64_seeds_cover_binary64_transitions():
    assert BOUNDARIES['f64-digits-out'] == {(n,) for n in (
        1, 2, 2**52 - 1, 2**52, 0x3fefffffffffffff, 0x3ff0000000000000,
        0x3ff0000000000001, 0x7fefffffffffffff)}


def test_int8_seeds_cover_minimum_zero_ordinary_and_signed_maxima():
    assert BOUNDARIES['julia-int8-pair'] == {
        (-128, -128), (-128, 0), (0, -128), (0, 0), (127, 127), (-128, 127),
        (127, -128), (-1, 1), (1, -1), (6, -9), (-9, 6)}


def test_int8_rejection_probes_are_invalid_in_either_coordinate():
    abi = 'julia-int8-pair'
    probes = invalid_inputs(abi)
    assert all(unpack(abi, value) is None for value in probes)
    for bad in ('128', '-129', '-0', '01', '١', False):
        for a, b in ((bad, '0'), ('0', bad)):
            assert {'tuple': [{'int': a}, {'int': b}]} in probes
