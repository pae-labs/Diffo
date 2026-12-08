"""The request dispatch and the serve loop, plus byte compatibility with the
pilot loop the library was promoted from (tests/data/serve_replies.json)."""

import io
import json
from pathlib import Path

import pytest

from diffo_hypothesis import ProtocolError, Restriction, Units, handle_request, samples, serve

FIXTURE = json.loads((Path(__file__).parent / "data" / "serve_replies.json").read_text())

UNITS = Units({
    "new": "abs", "len": "abs", "bool": "abs", "get": "absi",
    "search": "absx", "slice": "absuvt", "errors": "absuvtn",
}, "suvt")

BITS = Restriction("integer_bits", "budget", "policy",
                   "at most 256 significant bits", tuple(UNITS.fields),
                   lambda r: all(v is None or v.bit_length() <= 256 for v in r.values()))
STEP = Restriction("range_step_nonzero", "checked", "rangeobject.c",
                   "range() arg 3 must not be zero", ("new",),
                   lambda r: r["s"] != 0)
RESTRICTIONS = (BITS, STEP)


def make_draw():
    base = {"a": -2, "b": 6, "s": None}
    rows = {
        "new": dict(base), "len": dict(base, s=1), "bool": dict(base, s=0),
        "get": dict(base, s=1, i=2),
        "search": dict(base, s=2, x=4),
        "slice": dict(base, u=-1, v=3, t=None),
        "errors": dict(base, u=0, v=-2, t=1, n=-1),
    }
    def draw(unit, seed, count):
        for _ in range(count):
            yield dict(rows[unit])
    return draw


def make_seeds():
    def seeds(unit):
        yield {"a": 0, "b": 0, "s": None}
        yield {"a": 0, "b": 3, "s": 1}
    return seeds


# The pilot's own witness rows, as pinned in the target's witness table.
def violation(unit, label):
    rows = {
        "range_step_nonzero": {"s": 0},
        "slice_step_nonzero": {"s": 1, "u": None, "v": None, "t": 0},
    }
    row = {"a": 0, "b": 3, "s": 1}
    row.update(rows.get(label, {}))
    return {key: value for key, value in row.items() if key in UNITS.fields[unit]}


def a3(request, unit):
    return {"unit": unit, "fake": True, "value": request.get("value")}


def make_handle(**overrides):
    kwargs = dict(units=UNITS, restrictions=RESTRICTIONS, draw=make_draw(),
                  seeds=make_seeds(), distribution=None,
                  domain="test domain", violations=violation, fuzz=lambda unit, buffer: None,
                  ops={"a3": a3})
    kwargs.update(overrides)
    return lambda request: handle_request(request, **kwargs)


def serve_lines(requests, handle):
    stdin = io.StringIO("\n".join(requests) + "\n")
    stdout = io.StringIO()
    serve(handle, stdin=stdin, stdout=stdout)
    return stdout.getvalue().splitlines()


# --- dispatch ----------------------------------------------------------------

def test_describe_global_and_per_unit():
    handle = make_handle()
    assert handle({"op": "describe"}) == {
        "domain": "test domain", "fields": UNITS.fields, "distribution": None,
        "restrictions": [r.describe() for r in RESTRICTIONS],
    }
    assert handle({"op": "describe", "unit": "new"}) == {
        "domain": "test domain", "fields": "abs", "distribution": None,
        "restrictions": [r.describe() for r in RESTRICTIONS],
    }


def test_seeds_and_generate():
    handle = make_handle()
    first = {"record": {"a": {"int": "0"}, "b": {"int": "0"}, "s": {"none": None}}}
    second = {"record": {"a": {"int": "0"}, "b": {"int": "3"}, "s": {"int": "1"}}}
    assert handle({"op": "seeds", "unit": "new"}) == {"samples": [first, second]}
    drawn = {"record": {"a": {"int": "-2"}, "b": {"int": "6"}, "s": {"none": None}}}
    assert handle({"op": "generate", "unit": "new", "seed": 17, "count": 3}) == {
        "samples": [drawn, drawn, drawn]}
    assert handle({"op": "generate", "unit": "new", "seed": 4, "count": 0}) == {"samples": []}


def test_generate_validates_seed_and_count():
    handle = make_handle()
    for request in ({"op": "generate", "unit": "new", "seed": 1},
                    {"op": "generate", "unit": "new", "count": 1},
                    {"op": "generate", "unit": "new", "seed": True, "count": 1},
                    {"op": "generate", "unit": "new", "seed": 1, "count": -1},
                    {"op": "generate", "unit": "new", "seed": "1", "count": 1}):
        with pytest.raises(ProtocolError, match="generate requires"):
            handle(request)


def test_generate_counts_are_enforced():
    def draw(unit, seed, count):
        yield {"a": 0, "b": 3, "s": 1}  # one row fewer than asked for
    with pytest.raises(ProtocolError, match="generator returned 1 samples, expected 2"):
        make_handle(draw=draw)({"op": "generate", "unit": "new", "seed": 1, "count": 2})


def test_budget_violations_never_reach_the_wire():
    def draw(unit, seed, count):
        yield {"a": 0, "b": 2**257, "s": 1}
    with pytest.raises(ProtocolError, match="generator violated integer_bits"):
        make_handle(draw=draw)({"op": "generate", "unit": "new", "seed": 1, "count": 1})


def test_check_reports_every_applicable_restriction():
    handle = make_handle()
    zero = {"record": {"a": {"int": "0"}, "b": {"int": "3"}, "s": {"int": "0"}}}
    assert handle({"op": "check", "unit": "new", "value": zero}) == {
        "holds": {"integer_bits": True, "range_step_nonzero": False}}
    with pytest.raises(ProtocolError):
        handle({"op": "check", "unit": "new", "value": {"nope": 1}})


def test_violate_witness_is_wire_sampled():
    handle = make_handle()
    reply = handle({"op": "violate", "unit": "new", "restriction": "range_step_nonzero"})
    assert reply == {"samples": [{"record": {"a": {"int": "0"}, "b": {"int": "3"},
                                             "s": {"int": "0"}}}]}
    with pytest.raises(ProtocolError, match="violate requires a restriction id"):
        handle({"op": "violate", "unit": "new"})


def test_fuzz_op_wires_bytes_to_a_wire_sample():
    rows = iter([{"a": 1, "b": 2, "s": 0}, None])
    handle = make_handle(fuzz=lambda unit, buffer: next(rows))
    assert handle({"op": "fuzz", "unit": "new", "data": "000102"}) == {
        "sample": {"record": {"a": {"int": "1"}, "b": {"int": "2"}, "s": {"int": "0"}}}}
    with pytest.raises(ProtocolError, match="no sample for new in 0 bytes"):
        handle({"op": "fuzz", "unit": "new", "data": ""})
    for bad in ("ABCDEF", "xyz", "0 1", None, 17):
        with pytest.raises(ProtocolError, match="fuzz requires lowercase hexadecimal data"):
            handle({"op": "fuzz", "unit": "new", "data": bad})
    with pytest.raises(ProtocolError, match="two hexadecimal digits per byte"):
        handle({"op": "fuzz", "unit": "new", "data": "012"})


def test_target_ops_and_opt_out_builtins():
    handle = make_handle()
    value = {"record": {"a": {"int": "0"}, "b": {"int": "3"}, "s": {"int": "0"}}}
    assert handle({"op": "a3", "unit": "new", "value": value}) == {
        "unit": "new", "fake": True, "value": value}
    with pytest.raises(ProtocolError, match="unknown op"):
        make_handle(ops=None)({"op": "a3", "unit": "new"})
    with pytest.raises(ProtocolError, match="unknown op"):
        make_handle(fuzz=None)({"op": "fuzz", "unit": "new", "data": "00"})


def test_request_validation():
    handle = make_handle()
    with pytest.raises(ProtocolError, match="expected request object"):
        handle([])
    with pytest.raises(ProtocolError, match="unknown or missing unit"):
        handle({})
    with pytest.raises(ProtocolError, match="unknown or missing unit"):
        handle({"op": "describe", "unit": "nope"})
    with pytest.raises(ProtocolError, match="unknown or missing unit"):
        handle({"op": "bogus"})
    with pytest.raises(ProtocolError, match="unknown op"):
        handle({"op": "bogus", "unit": "new"})
    with pytest.raises(ProtocolError, match="unknown op"):
        handle({"op": [], "unit": "new"})


def test_samples_helper_checks_budgets_before_encoding():
    with pytest.raises(ProtocolError, match="generator violated integer_bits"):
        samples(UNITS, RESTRICTIONS, "new", [{"a": 0, "b": 2**257, "s": 1}])


# --- the serve loop ----------------------------------------------------------

def test_serve_answers_one_line_per_request():
    handle = make_handle()
    zero = {"record": {"a": {"int": "0"}, "b": {"int": "3"}, "s": {"int": "0"}}}
    lines = serve_lines([
        json.dumps({"op": "check", "unit": "new", "value": zero}),
        "garbage",
        json.dumps({"op": "bogus", "unit": "new"}),
    ], handle)
    assert lines == [
        '{"holds":{"integer_bits":true,"range_step_nonzero":false}}',
        '{"protocol_error":"Expecting value: line 1 column 1 (char 0)"}',
        '{"protocol_error":"unknown op"}',
    ]


def test_serve_keeps_running_after_protocol_errors():
    handle = make_handle()
    lines = serve_lines([json.dumps({"op": "describe", "unit": "new"})] * 2, handle)
    assert len(lines) == 2
    assert lines[0] == lines[1]


def test_serve_defaults_to_stdin_and_stdout(monkeypatch):
    zero = '{"record": {"a": {"int": "0"}, "b": {"int": "3"}, "s": {"int": "0"}}}'
    monkeypatch.setattr("sys.stdin", io.StringIO(
        json.dumps({"op": "check", "unit": "new", "value": json.loads(zero)}) + "\n"))
    buffer = io.StringIO()
    monkeypatch.setattr("sys.stdout", buffer)
    serve(make_handle())
    assert buffer.getvalue() == '{"holds":{"integer_bits":true,"range_step_nonzero":false}}\n'


# --- byte compatibility with the pilot loop ----------------------------------

def pilot_protocol():
    """The rewired target loop, imported from the checked-out pilot target."""
    path = Path(__file__).parents[3] / "targets" / "pyform-range" / "gen" / "protocol.py"
    if not path.exists():  # pragma: no cover - target layout changed
        pytest.skip("targets/pyform-range is not checked out here")
    import importlib.util
    spec = importlib.util.spec_from_file_location("diffo_pilot_protocol", path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_replies_match_the_pilot_loop_byte_for_byte():
    """The same requests the old loop answered (recorded before the
    rewiring) must get the same reply lines back, through the real
    target's serve loop over the library."""
    module = pilot_protocol()
    module.a3 = lambda unit, value: {"unit": unit, "fake": True, "value": value}
    def handle(request):
        return module._handle(request, make_draw(), make_seeds())
    lines = serve_lines(FIXTURE["requests"], handle)
    assert lines == FIXTURE["replies"]


def test_fuzz_witnesses_survive_the_library_search():
    """The pilot's witness table, searched through the library, still breaks
    exactly one checked restriction per label and no budget."""
    module = pilot_protocol()
    for unit in module.UNITS:
        for restriction in module.applicable(unit):
            if restriction.kind != "checked":
                continue
            row = module._violation(unit, restriction.id)
            broken = [r.id for r in module.applicable(unit) if not r.holds(row)]
            assert broken == [restriction.id]
            assert all(r.holds(row) for r in module.applicable(unit) if r.kind == "budget")
            module._wire_row(unit, row)  # and it travels
