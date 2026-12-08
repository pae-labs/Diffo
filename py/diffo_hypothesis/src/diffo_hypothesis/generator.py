"""Hypothesis-backed search and byte-driven drawing.

Two seams into the installed Hypothesis, both verified against 6.170.17:

- `violating` searches a target-supplied strategy with `hypothesis.find` for
  a value that breaks exactly one restriction, then re-checks exactly-one
  itself before returning it.
- `fuzz_one_input` and `Generator` map the fuzzer's bytes to one value
  through `ConjectureData` with the byte-driven `BytestringProvider`
  (`provider=`/`provider_kw=`), the seam this Hypothesis version offers; the
  older `ConjectureData.for_buffer`/`strategy.fuzz_one_input` seam is gone in
  6.170.x. A buffer too short for the strategy's draws marks an overrun,
  which surfaces as `StopTest` and means no value.

Restrictions passed to the fuzzing side are filters, so pass the budget kind
only: `check` restrictions describe success conditions, and violating one is
useful input, not a sample to drop.
"""

from hypothesis import HealthCheck, find, settings as hypothesis_settings
from hypothesis.control import BuildContext
from hypothesis.errors import NoSuchExample, StopTest
from hypothesis.internal.conjecture.data import ConjectureData
from hypothesis.internal.conjecture.providers import BytestringProvider

#: The witness search's example bound, when the caller does not set one.
BOUND = 200


def violating(restrictions, broken, strategy, *, max_examples: int = BOUND):
    """A value that breaks exactly `broken` and meets every other restriction.

    `restrictions` is the set under consideration (for a generator: the
    restrictions applicable to one unit) and must contain `broken`;
    `strategy` produces candidate values that `holds` understands, and should
    cover the region where `broken` can fail — a wide uniform strategy can
    miss a point witness within the bound. Returns the witness; `ValueError`
    when none exists within `max_examples` examples, or when the search's
    answer does not break exactly one — the library's own guarantee, kept
    even though `hypothesis.find` already filtered for it.
    """
    if broken not in restrictions:
        raise ValueError(f"{broken.id} is not among the given restrictions")

    def exactly_one_broken(value):
        violations = [r for r in restrictions if not r.holds(value)]
        return len(violations) == 1 and violations[0] is broken

    settings = hypothesis_settings(max_examples=max_examples, database=None,
                                   derandomize=True, deadline=None,
                                   suppress_health_check=list(HealthCheck))
    try:
        witness = find(strategy, exactly_one_broken, settings=settings)
    except NoSuchExample:
        raise ValueError(
            f"no value breaks exactly {broken.id} within {max_examples} examples"
        ) from None
    still = [r for r in restrictions if not r.holds(witness)]
    if still != [broken]:
        raise ValueError(f"search returned a value breaking {[r.id for r in still]}, "
                         f"expected [{broken.id}]")
    return witness


def fuzz_one_input(strategy, buffer, restrictions=()):
    """Draw one value from `strategy`, steered by the fuzzer's `buffer`.

    Same buffer, same value: nothing here seeds a random source. Returns
    None when the buffer does not yield a value (an overrun, which the
    fuzzer treats as a no-coverage input) or when any of `restrictions`
    fails on the drawn value.
    """
    data = ConjectureData(random=None, provider=BytestringProvider,
                          provider_kw={"bytestring": bytes(buffer)})
    try:
        with BuildContext(data, wrapped_test=fuzz_one_input):
            value = data.draw(strategy)
        data.freeze()
    except StopTest:
        return None
    for r in restrictions:
        if not r.holds(value):
            return None
    return value


class Generator:
    """A strategy over one unit's input type, with restrictions as filters.

    The strategy builds values from the input type alone; the library
    applies the restrictions as filters (docs/system-design.md,
    "Generators"). Pass the budget kind only.
    """

    def __init__(self, strategy, restrictions=()):
        self.strategy = strategy
        self.restrictions = tuple(restrictions)

    def fuzz_one_input(self, buffer):
        """One fuzzer-driven value, or None (see `fuzz_one_input`)."""
        return fuzz_one_input(self.strategy, buffer, self.restrictions)
