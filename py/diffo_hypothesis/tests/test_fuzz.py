"""Bytes to values: the fuzzer's seam into Hypothesis."""

from hypothesis import strategies as st

from diffo_hypothesis import Generator, Restriction, fuzz_one_input

PAIRS = st.tuples(st.integers(-10, 10), st.integers(-10, 10) | st.none())


def test_same_buffer_same_value():
    buffer = bytes(range(32))
    assert fuzz_one_input(PAIRS, buffer) == fuzz_one_input(PAIRS, buffer)


def test_fixed_buffers_give_values_in_range():
    value = fuzz_one_input(PAIRS, bytes(range(32)))
    assert isinstance(value, tuple)
    (x, y) = value
    assert -10 <= x <= 10
    assert y is None or -10 <= y <= 10


def test_short_buffers_are_overruns():
    # Too few bytes for the strategy's draws: no value, not a crash.
    assert fuzz_one_input(PAIRS, b"") is None
    assert fuzz_one_input(PAIRS, b"\x00") is None


def test_restrictions_filter_the_drawn_value():
    at_least_five = Restriction("min", "budget", "policy", "at least five", ("u",),
                                lambda r: r >= 5)
    # One byte decides st.integers(0, 10) here: 0 fails the filter, 5 passes.
    assert fuzz_one_input(st.integers(0, 10), b"\x00", (at_least_five,)) is None
    assert fuzz_one_input(st.integers(0, 10), b"\x05", (at_least_five,)) == 5


def test_no_restrictions_means_no_filtering():
    assert fuzz_one_input(st.integers(0, 10), b"\x00") == 0


def test_generator_wraps_strategy_and_restrictions():
    at_least_five = Restriction("min", "budget", "policy", "at least five", ("u",),
                                lambda r: r >= 5)
    generator = Generator(st.integers(0, 10), (at_least_five,))
    assert generator.restrictions == (at_least_five,)
    assert generator.fuzz_one_input(b"\x00") is None
    assert generator.fuzz_one_input(b"\x05") == 5
    assert Generator(st.integers(0, 10)).fuzz_one_input(b"\x05") == 5


def test_records_and_tuples_travel_through_one_buffer():
    strategy = st.fixed_dictionaries({"a": st.integers(0, 100), "b": st.integers(0, 100)})
    buffer = bytes(range(64))
    first = fuzz_one_input(strategy, buffer)
    assert first == fuzz_one_input(strategy, buffer)
    assert set(first) == {"a", "b"}
