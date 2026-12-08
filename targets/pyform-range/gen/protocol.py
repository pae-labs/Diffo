"""JSONL transport and CPython-derived restrictions for both pilot generators.

`check` describes success conditions, not a filter: violating a checked condition
is useful input. Only budget violations are excluded. Run `python protocol.py
--check-restrictions` to exercise each checked label in the pinned interpreter.

The transport, the `Restriction` table's class, row encoding, the `violate`
search, and the fuzzer's bytes-to-value seam are the workspace library
`diffo_hypothesis`; this module keeps the pilot's units, restrictions, draw
seams and the pinned-interpreter self-check (`a3`).
"""

import argparse
import json
import os
import subprocess
import sys
from pathlib import Path

import diffo_hypothesis
from diffo_hypothesis import ProtocolError, Restriction

Row = dict[str, int | None]
FIELDS = {
    "new": "abs", "len": "abs", "bool": "abs", "get": "absi",
    "search": "absx", "slice": "absuvt", "errors": "absuvtn",
}
UNITS = tuple(FIELDS)
OPTIONAL = "suvt"
MAX_BITS = 256
MAX_SCAN = 32
MAX_LIST = 32
PINNED = Path(__file__).resolve().parents[1] / "vendor" / "cpython" / "python"
DOMAIN = (
    "Exact integer fields; s=None omits the range step (it is not passed as None). "
    "u,v,t accept None as slice defaults. An inherited int subclass for the second "
    "search is constructed by the driver. This is not all Python: bool, arbitrary "
    "__index__/equality objects, malformed arities and other types are not sampled."
)


def _wire_row(unit: str, row: Row) -> dict:
    return diffo_hypothesis.encode_row(unit, FIELDS[unit], row, OPTIONAL)


def _read_row(unit: str, value: object) -> Row:
    return diffo_hypothesis.decode_row(unit, FIELDS[unit], value, OPTIONAL)


def _range(row):
    args = row["a"], row["b"]
    return range(*args) if row["s"] is None else range(*args, row["s"])


def _length(row):
    """Cardinality without a Py_ssize_t conversion. Caller excludes step zero."""
    d = 1 if row["s"] is None else row["s"]
    return max(0, -((row["a"] - row["b"]) // d))


def _member(row):
    d = 1 if row["s"] is None else row["s"]
    i, rem = divmod(row["x"] - row["a"], d)
    return rem == 0 and 0 <= i < _length(row)


# Later checks are conditional on earlier setup checks. This keeps an invalid
# constructor (or negative slice length) from spuriously violating later labels.
RESTRICTIONS = (
    Restriction("integer_bits", "budget", "pilot sampling policy",
                "Each integer field has at most 256 significant bits.", UNITS,
                lambda r: all(v is None or v.bit_length() <= MAX_BITS for v in r.values())),
    Restriction("search_length", "budget", "pilot sampling policy",
                "The generic int-subclass search visits at most 32 items.", ("search",),
                lambda r: r["s"] == 0 or _length(r) <= MAX_SCAN),
    Restriction("list_length", "budget", "pilot sampling policy",
                "n <= 32; negative lengths do not allocate a list.", ("errors",),
                lambda r: r["n"] <= MAX_LIST),
    Restriction("range_step_nonzero", "checked", "Objects/rangeobject.c:validate_step",
                "range() arg 3 must not be zero", UNITS, lambda r: r["s"] != 0),
    Restriction("len_fits", "checked", "Objects/rangeobject.c:range_length",
                "return PyLong_AsSsize_t(r->length);", ("len",),
                lambda r: r["s"] == 0 or _length(r) <= sys.maxsize),
    Restriction("index_in_range", "checked", "Objects/rangeobject.c:compute_range_item",
                "range object index out of range", ("get",),
                lambda r: r["s"] == 0 or -_length(r) <= r["i"] < _length(r)),
    Restriction("index_member", "checked", "Objects/rangeobject.c:range_index",
                "range.index(x): x not in range", ("search",),
                lambda r: r["s"] == 0 or _member(r)),
    Restriction("slice_step_nonzero", "checked", "Objects/sliceobject.c:_PySlice_GetLongIndices",
                "slice step cannot be zero", ("slice", "errors"),
                lambda r: r["s"] == 0 or r.get("n", 0) < 0 or r["t"] != 0),
    Restriction("indices_length_nonnegative", "checked", "Objects/sliceobject.c:slice_indices",
                "length should not be negative", ("errors",),
                lambda r: r["s"] == 0 or r["n"] >= 0),
)


def applicable(unit):
    return diffo_hypothesis.applicable(RESTRICTIONS, unit)


class _InheritedInt(int):
    pass


def _a3_observe(unit, row, label):
    """Probe the public suboperation to which a checked label belongs."""
    if label == "range_step_nonzero":
        probes = [("range", lambda: _range(row), ValueError)]
    else:
        r = _range(row)
        if label == "len_fits":
            probes = [("len", lambda: len(r), OverflowError)]
        elif label == "index_in_range":
            probes = [("getitem", lambda: r[row["i"]], IndexError)]
        elif label == "index_member":
            probes = [("index(int)", lambda: r.index(row["x"]), ValueError),
                      ("index(inherited int)", lambda: r.index(_InheritedInt(row["x"])), ValueError)]
        else:
            s = slice(row["u"], row["v"], row["t"])
            n = row["n"] if unit == "errors" else _length(row)
            probes = [("slice.indices", lambda: s.indices(n), ValueError)]
            if label == "slice_step_nonzero":
                probes.append(("range slice", lambda: r[s], ValueError))
                if unit == "errors":
                    probes.append(("list slice", lambda: list(range(n))[s], ValueError))
    result = []
    for name, call, expected in probes:
        try:
            call()
        except (ValueError, IndexError, OverflowError) as exc:
            result.append({"operation": name, "error": f"{type(exc).__name__}: {exc}",
                           "confirmed": type(exc) is expected})
        else:
            result.append({"operation": name, "accepted": True, "confirmed": False})
    return result


def a3(unit, value):
    if not PINNED.samefile(sys.executable):
        # Hypothesis normally runs in the workspace interpreter. Never record
        # observations about it as evidence for the pinned CPython checkout.
        # The pinned interpreter imports this module too; PYTHONPATH lets it
        # reach diffo_hypothesis's stdlib-only half (Restriction, row encoding).
        result = subprocess.run([str(PINNED), __file__, "--a3-value", unit],
                                input=json.dumps(value), text=True, stdout=subprocess.PIPE,
                                check=True, env=_pinned_env())
        return json.loads(result.stdout)
    row = _read_row(unit, value)
    broken = [r for r in applicable(unit) if not r.holds(row)]
    if len(broken) != 1 or broken[0].kind != "checked":
        raise ProtocolError("A3 witness must break exactly one checked restriction and no budget")
    label = broken[0].id
    observations = _a3_observe(unit, row, label)
    return {"unit": unit, "restriction": label, "value": value, "observations": observations,
            "confirmed": all(item["confirmed"] for item in observations)}


def _a3_suite():
    base = {"a": 0, "b": 3, "s": 1}
    sliced = dict(base, u=None, v=None, t=0)
    witnesses = [("new", dict(base, s=0)), ("len", dict(base, b=sys.maxsize + 1)),
                 ("get", dict(base, i=3)), ("get", dict(base, i=-4)),
                 ("search", dict(base, x=3)), ("slice", sliced),
                 ("errors", dict(sliced, n=3)), ("errors", dict(sliced, n=-1, t=1))]
    checks = [a3(unit, _wire_row(unit, row)) for unit, row in witnesses]
    covered = {check["restriction"] for check in checks}
    return {"checks": checks, "confirmed": covered == {r.id for r in RESTRICTIONS if r.kind == "checked"}
            and all(check["confirmed"] for check in checks)}


# Benign extra fields per unit, so one witness table can serve every unit a
# checked restriction applies to (`range_step_nonzero` applies to all of them).
_BENIGN = {
    "new": {}, "len": {}, "bool": {},
    "get": {"i": 0}, "search": {"x": 1},
    "slice": {"u": None, "v": None, "t": 1},
    "errors": {"u": None, "v": None, "t": 1, "n": 1},
}

# The `violate` witness per checked restriction: base and benign extras, then
# the field that breaks exactly this label (`_handle` verifies exactly-one).
_VIOLATIONS = {
    "range_step_nonzero": lambda: {"a": 0, "b": 3, "s": 0},
    "len_fits": lambda: {"a": 0, "b": 2 ** 63, "s": 1},
    "index_in_range": lambda: {"a": 0, "b": 3, "s": 1, "i": 3},
    "index_member": lambda: {"a": 0, "b": 3, "s": 1, "x": 3},
    "slice_step_nonzero": lambda: {"a": 0, "b": 3, "s": 1, "u": None, "v": None, "t": 0},
    "indices_length_nonnegative": lambda: {"a": 0, "b": 3, "s": 1, "u": None, "v": None,
                                           "t": 1, "n": -1},
}


def _violation(unit, label):
    """A plain input row for `unit` that breaks exactly `label`, no budget.

    The candidate stays the pilot's hand-pinned witness, so
    `diffo check-restrictions` evidence stays byte-stable; the library's
    `violating` searches and checks it against the restriction set, and the
    exactly-one check below remains this generator's own guarantee.
    """
    build = _VIOLATIONS.get(label)
    if build is None:
        raise ProtocolError(f"no witness for restriction {label}")
    candidate = {"a": 0, "b": 3, "s": 1}
    candidate.update(_BENIGN[unit])
    candidate.update(build())
    candidate = {key: value for key, value in candidate.items() if key in set(FIELDS[unit])}
    restrictions = tuple(applicable(unit))
    if any(r.id == label for r in restrictions):
        from diffo_hypothesis import violating
        from hypothesis import strategies as st
        candidate = violating(restrictions,
                              next(r for r in restrictions if r.id == label),
                              st.just(candidate))
    broken = [r.id for r in applicable(unit) if not r.holds(candidate)]
    if broken != [label]:
        raise ProtocolError(f"witness for {unit}/{label} breaks {broken}, expected [{label}]")
    return candidate


# The fuzz op's per-unit strategies: the plain input type, nothing more. The
# fuzzer's bytes choose the values; only the budget
# restrictions filter, because breaking a checked one is useful input.
def _fuzz_strategy(unit):
    from hypothesis import strategies as st
    atom = st.one_of(st.integers(-32, 32), st.integers(-(1 << MAX_BITS) + 1, (1 << MAX_BITS) - 1))
    optional = st.none() | atom
    return st.fixed_dictionaries(
        {name: optional if name in OPTIONAL else atom for name in FIELDS[unit]})


_GENERATORS = None


def _generators():
    """Per-unit `diffo_hypothesis.Generator`s, built on first fuzz request."""
    global _GENERATORS
    if _GENERATORS is None:
        from diffo_hypothesis import Generator
        _GENERATORS = {
            unit: Generator(_fuzz_strategy(unit),
                            [r for r in applicable(unit) if r.kind == "budget"])
            for unit in UNITS
        }
    return _GENERATORS


def _fuzz(unit, buffer):
    """The fuzzer's bytes to one plain input row, or None when they yield none."""
    return _generators()[unit].fuzz_one_input(buffer)


def _a3_request(request, unit):
    return a3(unit, request.get("value"))


def _handle(request, draw, seeds):
    return diffo_hypothesis.handle_request(
        request, units=diffo_hypothesis.Units(FIELDS, OPTIONAL),
        restrictions=RESTRICTIONS, draw=draw, seeds=seeds,
        distribution=draw.__doc__, domain=DOMAIN,
        violations=_violation, fuzz=_fuzz, ops={"a3": _a3_request})


def serve(draw, seeds):
    """Serve draw(unit, seed, count) and seeds(unit); both yield plain input dicts."""
    diffo_hypothesis.serve(lambda request: _handle(request, draw, seeds))


def _pinned_env():
    """Environment for a pinned-interpreter run of this module.

    The pinned checkout has no Hypothesis and no diffo-hypothesis install;
    PYTHONPATH exposes the library's source so the pinned run can import its
    stdlib-only half (the `Restriction` table, row encoding).
    """
    path = str(Path(diffo_hypothesis.__file__).resolve().parents[1])
    env = dict(os.environ)
    existing = env.get("PYTHONPATH")
    env["PYTHONPATH"] = f"{path}{os.pathsep}{existing}" if existing else path
    return env


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    group = parser.add_mutually_exclusive_group(required=True)
    group.add_argument("--check-restrictions", action="store_true")
    group.add_argument("--a3-value", choices=UNITS, metavar="UNIT")
    args = parser.parse_args()
    if args.a3_value:
        print(json.dumps(a3(args.a3_value, json.load(sys.stdin))))
    else:
        if not PINNED.samefile(sys.executable):
            sys.exit(subprocess.call([str(PINNED), __file__, "--check-restrictions"],
                                     env=_pinned_env()))
        report = _a3_suite()
        print(json.dumps(report, indent=2))
        sys.exit(0 if report["confirmed"] else 1)
