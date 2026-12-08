"""Restriction validation, applicability, and the witness search."""

import pytest
from hypothesis import strategies as st

from diffo_hypothesis import KINDS, Restriction, applicable, violating


def holds_row(**row):
    return lambda r: all(r[key] == value for key, value in row.items())


def test_kinds_are_the_declared_three():
    assert KINDS == ("budget", "checked", "documented")


def test_describe_omits_holds():
    r = Restriction("id1", "checked", "src.c:1", "quote", ("u",), holds_row())
    assert r.describe() == {"id": "id1", "kind": "checked", "source": "src.c:1",
                            "quote": "quote", "units": ("u",)}


def test_units_filter_applicability():
    r = Restriction("id1", "checked", "s", "q", ("a", "b"), holds_row())
    assert [x.id for x in applicable((r,), "a")] == ["id1"]
    assert [x.id for x in applicable((r,), "c")] == []
    assert [x.id for x in applicable((r,), None)] == ["id1"]


@pytest.mark.parametrize("kwargs, why", [
    ({"id": "", "kind": "checked", "source": "s", "quote": "q", "units": ("u",), "holds": holds_row()},
     "empty id"),
    ({"id": 3, "kind": "checked", "source": "s", "quote": "q", "units": ("u",), "holds": holds_row()},
     "non-string id"),
    ({"id": "i", "kind": "optional", "source": "s", "quote": "q", "units": ("u",), "holds": holds_row()},
     "unknown kind"),
    ({"id": "i", "kind": "checked", "source": None, "quote": "q", "units": ("u",), "holds": holds_row()},
     "non-string source"),
    ({"id": "i", "kind": "checked", "source": "s", "quote": "q", "units": ["u"], "holds": holds_row()},
     "list units"),
    ({"id": "i", "kind": "checked", "source": "s", "quote": "q", "units": (), "holds": holds_row()},
     "empty units"),
    ({"id": "i", "kind": "checked", "source": "s", "quote": "q", "units": (1,), "holds": holds_row()},
     "non-string unit"),
    ({"id": "i", "kind": "checked", "source": "s", "quote": "q", "units": ("u",), "holds": "x"},
     "non-callable holds"),
])
def test_validation(kwargs, why):
    with pytest.raises(ValueError):
        Restriction(**kwargs)


def test_in_budget_bit_cap():
    cap = Restriction("cap", "budget", "s", "q", ("u",),
                      lambda r: r["x"].bit_length() <= 8)
    even = Restriction("even", "checked", "s", "q", ("u",), lambda r: r["x"] % 2 == 0)
    rows = st.builds(lambda x: {"x": x}, st.integers(0, 128))
    witness = violating((cap, even), even, strategy=rows)
    assert witness["x"] % 2 == 1  # breaks exactly the checked label...
    assert cap.holds(witness)     # ...and meets every other restriction


def test_witness_breaks_only_the_target():
    small = Restriction("small", "budget", "s", "q", ("u",), lambda r: r["x"] <= 100)
    odd = Restriction("odd", "checked", "s", "q", ("u",), lambda r: r["x"] % 2 == 1)
    other = Restriction("even", "checked", "s", "q", ("u",), lambda r: r["x"] % 2 == 0)
    witness = violating((small, odd), odd, strategy=st.integers(-1000, 1000).map(lambda x: {"x": x}))
    assert odd.holds(witness) is False
    assert [r.id for r in (small, odd, other) if not r.holds(witness)] == ["odd"]


def test_no_witness_within_the_bound_raises():
    zero = Restriction("zero", "checked", "s", "q", ("u",), lambda r: r["x"] == 0)
    nonzero = Restriction("nonzero", "budget", "s", "q", ("u",), lambda r: r["x"] == 0)
    rows = st.integers(-5, 5).map(lambda x: {"x": x})
    with pytest.raises(ValueError, match="no value breaks exactly zero"):
        violating((zero, nonzero), zero, strategy=rows, max_examples=20)


def test_broken_must_be_among_the_restrictions():
    there = Restriction("there", "checked", "s", "q", ("u",), lambda r: r["x"] < 0)
    elsewhere = Restriction("elsewhere", "checked", "s", "q", ("u",), lambda r: r["x"] > 100)
    with pytest.raises(ValueError, match="not among the given restrictions"):
        violating((there,), elsewhere, strategy=st.integers(0, 10).map(lambda x: {"x": x}))


def test_witness_is_deterministic():
    cap = Restriction("cap", "budget", "s", "q", ("u",), lambda r: r["x"].bit_length() <= 16)
    five = Restriction("five", "checked", "s", "q", ("u",), lambda r: r["x"] != 5)
    rows = st.builds(lambda x: {"x": x}, st.integers(0, 10))
    assert violating((cap, five), five, strategy=rows) == {"x": 5}
    assert violating((cap, five), five, strategy=rows) == {"x": 5}


def test_single_restriction_set_is_searchable():
    negative = Restriction("negative", "checked", "s", "q", ("u",), lambda r: r["x"] >= 0)
    witness = violating((negative,), negative, strategy=st.integers(-100, 100).map(lambda x: {"x": x}))
    assert witness["x"] < 0
