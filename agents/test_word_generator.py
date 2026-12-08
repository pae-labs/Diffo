import pytest

from word_input.check import check_fuzz, unpack
from word_worker import value


@pytest.mark.parametrize('v', [None, {'list': []}, {'tuple': []}, {'tuple': [{}, {}]},
                               {'tuple': [{'list': [{'int': '١'}]}, {'int': '0'}]},
                               {'tuple': [{'list': []}, {'int': 0}]},
                               {'tuple': [{'list': []}, {'int': '1', 'other': '1'}]},
                               value([2**32], 0), value([], -1), value([0] * 17, 0)])
def test_generator_gate_does_not_coerce(v):
    assert unpack(v) is None


def test_generator_gate_preserves_unsorted_and_repeated_values():
    assert unpack(value([2**32 - 1, 0, 0], 8)) == ((2**32 - 1, 0, 0), 8)


def test_fuzz_gate_rejects_valid_but_non_sdk_samples():
    expected = [{'protocol_error': 'no sample for apply_words in 0 bytes'},
                {'sample': value([], 0)}, {'sample': value([2], 2)}]
    assert check_fuzz(expected, expected) == 2
    with pytest.raises(ValueError, match='SDK'):
        check_fuzz([expected[0], expected[2], expected[1]], expected)
