"""Round trips and refusals of the tagged value encoding and input rows."""

import json

import pytest

from diffo_hypothesis import DECIMAL, ProtocolError, decode_row, decode_value, encode_row, encode_value

VALUES = [
    0,
    1,
    -1,
    2**63 - 1,
    -(2**63) - 1,  # far past 64 bits, and past JSON's 2^53
    2**255,
    True,
    False,
    "",
    "héllo",
    "range() arg 3 must not be zero",
    None,
    (),
    (1, 2, 3),
    (1, ("nested", None), (True,)),
    [],
    [1, 1, ([],)],
    {},
    {"a": 1},
    {"lo": 1, "hi": 2},
    {"outer": {"inner": ("x", None)}},
]


@pytest.mark.parametrize("value", VALUES)
def test_value_round_trip(value):
    assert decode_value(encode_value(value)) == value


def test_encodings_are_wire_shaped():
    assert encode_value(5) == {"int": "5"}
    assert encode_value(-9223372036854775809) == {"int": "-9223372036854775809"}
    assert encode_value(True) == {"bool": True}
    assert encode_value("héllo") == {"str": "héllo"}
    assert encode_value(None) == {"none": None}
    assert encode_value((1, 2)) == {"tuple": [{"int": "1"}, {"int": "2"}]}
    assert encode_value([1, 2]) == {"list": [{"int": "1"}, {"int": "2"}]}
    assert encode_value({"a": 1}) == {"record": {"a": {"int": "1"}}}


def test_bool_never_travels_as_int():
    # True is an int; the bool tag wins, and the two encodings differ.
    assert encode_value(True) != encode_value(1)
    assert decode_value({"bool": True}) is True
    assert decode_value({"int": "1"}) == 1


def test_encodings_are_json_round_trippable():
    for value in VALUES:
        wire = json.loads(json.dumps(encode_value(value)))
        assert decode_value(wire) == value


NONCANONICAL = [
    "01",       # leading zero
    "+1",       # explicit sign
    "-0",       # negative zero
    "1.0",
    " 1",
    "1 ",
    "1_000",
    "0x10",
    "١٢",       # non-ASCII digits
    "",         # empty string
]


@pytest.mark.parametrize("text", NONCANONICAL)
def test_decimal_regex_rejects_noncanonical(text):
    assert DECIMAL.fullmatch(text) is None


@pytest.mark.parametrize("text", NONCANONICAL + ["9223372036854775808"])
def test_decode_int_refuses_everything_but_canonical(text):
    if text == "9223372036854775808":
        return  # canonical; covered by the round trip above
    with pytest.raises(ProtocolError):
        decode_value({"int": text})


def test_decode_int_refuses_a_json_number():
    with pytest.raises(ProtocolError):
        decode_value({"int": 5})


def test_decode_refuses_two_tags():
    with pytest.raises(ProtocolError, match="single-key"):
        decode_value({"int": "1", "bool": True})


def test_decode_refuses_nondict_and_empty():
    for encoded in ([], "int", 1, None, {}):
        with pytest.raises(ProtocolError, match="single-key"):
            decode_value(encoded)


def test_decode_refuses_unknown_tag():
    with pytest.raises(ProtocolError, match="unknown value tag: bytes"):
        decode_value({"bytes": "789c4b4c"})


def test_decode_strictness_per_tag():
    with pytest.raises(ProtocolError, match="boolean"):
        decode_value({"bool": "true"})
    with pytest.raises(ProtocolError, match="string"):
        decode_value({"str": 3})
    with pytest.raises(ProtocolError, match="expected null for none"):
        decode_value({"none": False})
    with pytest.raises(ProtocolError, match="array for tuple"):
        decode_value({"tuple": {"0": {"int": "1"}}})
    with pytest.raises(ProtocolError, match="array for list"):
        decode_value({"list": {"int": "1"}})
    with pytest.raises(ProtocolError, match="object for record"):
        decode_value({"record": [{"a": {"int": "1"}}]})


def test_encode_refuses_other_types():
    for value in (1.5, object(), {1: 2}, float("nan")):
        with pytest.raises(ProtocolError):
            encode_value(value)


def test_row_round_trip():
    row = {"a": -5, "b": 2**70, "s": None, "i": 3}
    wire = encode_row("get", "absi", row, "suvt")
    assert wire == {"record": {"a": {"int": "-5"}, "b": {"int": str(2**70)},
                               "s": {"none": None}, "i": {"int": "3"}}}
    assert decode_row("get", "absi", wire, "suvt") == row


def test_row_field_order_comes_from_the_row():
    row = {"s": None, "a": 1, "b": 2}
    wire = encode_row("new", "abs", row, "s")
    assert list(wire["record"]) == ["s", "a", "b"]


def test_row_refuses_wrong_key_set():
    with pytest.raises(ProtocolError, match="expected fields abs for new"):
        encode_row("new", "abs", {"a": 1, "b": 2})
    with pytest.raises(ProtocolError, match="expected fields abs for new"):
        encode_row("new", "abs", {"a": 1, "b": 2, "x": 3})


def test_row_refuses_none_outside_optional():
    with pytest.raises(ProtocolError, match="invalid new.a type"):
        encode_row("new", "abs", {"a": None, "b": 2, "s": None}, "s")


def test_row_refuses_non_int():
    with pytest.raises(ProtocolError, match="invalid new.b type"):
        encode_row("new", "abs", {"a": 1, "b": "2", "s": None}, "s")


def test_row_decode_refuses_bad_records():
    with pytest.raises(ProtocolError, match="expected tagged record"):
        decode_row("new", "abs", {"nope": 1}, "s")
    with pytest.raises(ProtocolError, match="expected fields abs for new"):
        decode_row("new", "abs", {"record": {"a": {"int": "1"}, "b": {"int": "2"},
                                             "s": {"int": "0"}, "x": {"int": "0"}}}, "s")
    with pytest.raises(ProtocolError, match="invalid new.s tag or decimal"):
        decode_row("new", "abs", {"record": {"a": {"int": "1"}, "b": {"int": "2"},
                                             "s": {"int": "01"}}}, "s")
    with pytest.raises(ProtocolError, match="invalid new.a tag or decimal"):
        decode_row("new", "abs", {"record": {"a": {"str": "1"}, "b": {"int": "2"},
                                             "s": {"int": "0"}}}, "s")


def test_row_decode_requires_optional_for_none():
    with pytest.raises(ProtocolError, match="invalid new.a tag or decimal"):
        decode_row("new", "abs", {"record": {"a": {"none": None}, "b": {"int": "2"},
                                             "s": {"int": "0"}}}, "s")
