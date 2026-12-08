"""The message format's tagged values and input rows.

Integers travel as canonical decimal strings because JSON numbers lose
precision past 2^53; every value has one encoding, and the tool refuses
anything else instead of guessing what was meant (docs/system-design.md,
"The message format"). This module owns that discipline for generators:
the scalar and container tags a generator speaks (`int`, `bool`, `str`,
`none`, `tuple`, `list`, `record`) and the record-shaped input rows of a unit.
"""

import re

#: Canonical decimals only: `0`, or an optional minus sign and digits with no
#: leading zero. A JSON number is refused, as is any other spelling.
DECIMAL = re.compile(r"0|-?[1-9][0-9]*")


class ProtocolError(ValueError):
    """A request or a reply that violates the message format."""


def encode_value(value) -> dict:
    """Encode one tagged value.

    Python's `True` is an `int`, so `bool` is decided first: a boolean travels
    as `{"bool": true}`, never as an integer. A tuple travels as a tuple and a
    dict as a record whose fields are named by strings, each named once.
    """
    if type(value) is bool:
        return {"bool": value}
    if type(value) is int:
        return {"int": str(value)}
    if type(value) is str:
        return {"str": value}
    if value is None:
        return {"none": None}
    if type(value) is list:
        return {"list": [encode_value(item) for item in value]}
    if type(value) is tuple:
        return {"tuple": [encode_value(item) for item in value]}
    if type(value) is dict:
        if not all(type(key) is str for key in value):
            raise ProtocolError("record fields are named by strings")
        return {"record": {key: encode_value(item) for key, item in value.items()}}
    raise ProtocolError(f"cannot encode {type(value).__name__} as a tagged value")


def decode_value(encoded) -> object:
    """Decode one tagged value, refusing anything else.

    A tagged value is an object with exactly one tag; an integer is a string
    in canonical decimal form; `none` is null. Unknown tags, JSON numbers in
    place of decimal strings, and multi-tag objects are protocol errors, the
    same refusals the Lean decoder makes.
    """
    if type(encoded) is not dict or len(encoded) != 1:
        raise ProtocolError("expected a single-key object")
    ((tag, data),) = encoded.items()
    if tag == "int":
        if type(data) is not str or not DECIMAL.fullmatch(data):
            raise ProtocolError("expected a canonical decimal integer string")
        return int(data)
    if tag == "bool":
        if type(data) is not bool:
            raise ProtocolError("expected a boolean")
        return data
    if tag == "str":
        if type(data) is not str:
            raise ProtocolError("expected a string")
        return data
    if tag == "none":
        if data is not None:
            raise ProtocolError("expected null for none")
        return None
    if tag == "list":
        if type(data) is not list:
            raise ProtocolError("expected an array for list")
        return [decode_value(item) for item in data]
    if tag == "tuple":
        if type(data) is not list:
            raise ProtocolError("expected an array for tuple")
        return tuple(decode_value(item) for item in data)
    if tag == "record":
        if type(data) is not dict:
            raise ProtocolError("expected an object for record")
        return {key: decode_value(item) for key, item in data.items()}
    raise ProtocolError(f"unknown value tag: {tag}")


def encode_row(unit: str, fields: str, row: dict, optional: str = "") -> dict:
    """Encode one input row of `unit` as a tagged record.

    `fields` names the row's fields, one letter each, and `optional` names the
    letters that may travel as `{"none": null}`. Row key order decides field
    order, so a reply is byte-stable across runs.
    """
    if type(row) is not dict or row.keys() != set(fields):
        raise ProtocolError(f"expected fields {fields} for {unit}")
    record = {}
    for key, value in row.items():
        if value is None and key in optional:
            record[key] = {"none": None}
        elif type(value) is int:
            record[key] = {"int": str(value)}
        else:
            raise ProtocolError(f"invalid {unit}.{key} type")
    return {"record": record}


def decode_row(unit: str, fields: str, value: object, optional: str = "") -> dict:
    """Decode one input row of `unit` from a tagged record."""
    if type(value) is not dict or value.keys() != {"record"}:
        raise ProtocolError("expected tagged record")
    record = value["record"]
    if type(record) is not dict or record.keys() != set(fields):
        raise ProtocolError(f"expected fields {fields} for {unit}")
    row = {}
    for key, cell in record.items():
        if key in optional and cell == {"none": None}:
            row[key] = None
        elif (type(cell) is dict and cell.keys() == {"int"}
              and type(cell["int"]) is str and DECIMAL.fullmatch(cell["int"])):
            row[key] = int(cell["int"])
        else:
            raise ProtocolError(f"invalid {unit}.{key} tag or decimal")
    return row
