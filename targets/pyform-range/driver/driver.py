"""CPython side of the RangeSlice pilot. No model code is imported here."""

import json
import re
import sys


NAMES = {
    "rangeNewLength": "new", "lenOverflow": "len", "rangeBoolNonEmpty": "bool",
    "getItemSeq": "get", "searchTwin": "search", "rangeSliceSeq": "slice",
    "sliceErrors": "errors",
}
THEOREMS = {f"PyLean.RangeSlice.{name}_proven": unit for name, unit in NAMES.items()}
EXTRAS = {"new": "", "len": "", "bool": "", "get": "i", "search": "x", "slice": "uvt", "errors": "uvtn"}
DECIMAL = re.compile(r"(?:0|-?[1-9][0-9]*)\Z")


class ProtocolError(ValueError):
    pass


class IntProbe(int):
    """Inherits int equality; range search takes the generic sequence path."""


def decode(node):
    if type(node) is not dict or len(node) != 1:
        raise ProtocolError("expected one tagged value")
    tag, value = next(iter(node.items()))
    if tag == "none" and value is None:
        return None
    if tag == "int" and type(value) is str and DECIMAL.fullmatch(value):
        return int(value)
    if tag == "bool" and type(value) is bool or tag == "str" and type(value) is str:
        return value
    if tag == "tuple" and type(value) is list:
        return tuple(decode(x) for x in value)
    if tag == "record" and type(value) is dict:
        return {k: decode(v) for k, v in value.items()}
    raise ProtocolError(f"invalid tag or payload: {tag}")


def encode(value):
    if value is None:
        return {"none": None}
    if type(value) is int:
        return {"int": str(value)}
    if type(value) is bool:
        return {"bool": value}
    if type(value) is str:
        return {"str": value}
    if type(value) is tuple:
        return {"tuple": [encode(x) for x in value]}
    if type(value) is dict:
        return {"record": {k: encode(v) for k, v in value.items()}}
    raise TypeError(f"no pilot encoding for {type(value).__name__}")


def mathematical_length(r):
    # CPython exposes no unbounded length method. This calculation supplies
    # the argument to slice.indices (and the search budget), not observed len.
    if r.step > 0:
        return max(0, (r.stop - r.start - 1) // r.step + 1)
    return max(0, (r.start - r.stop - 1) // -r.step + 1)


def range_fields(r):
    try:
        length = len(r)
    except OverflowError:
        length = None  # unobservable; not the calculated mathematical length
    return r.start, r.stop, r.step, length


def error_text(exc):
    return f"{type(exc).__name__}: {exc}"


def value_or_message(call, *args):
    try:
        return call(*args)
    except ValueError as exc:
        return error_text(exc)


def search_one(r, x):
    return x in r, r.count(x), value_or_message(r.index, x)


def run(unit, fields):
    """Evaluate a short unit on native input fields; return its wire response."""
    if unit not in EXTRAS:
        raise ProtocolError(f"unknown unit: {unit}")
    if type(fields) is not dict or set(fields) != set("abs" + EXTRAS[unit]):
        raise ProtocolError(f"wrong input fields for {unit}")
    for key, val in fields.items():
        if type(val) is not int and not (val is None and key in "suvt"):
            raise ProtocolError(f"invalid type of field {key}")

    a, b, s = fields["a"], fields["b"], fields["s"]
    try:
        r = range(a, b) if s is None else range(a, b, s)
    except ValueError as exc:
        if unit == "new":
            return {"error": error_text(exc)}
        return {"rejected": "setup"}

    if unit == "new":
        result = range_fields(r)
    elif unit == "len":
        try:
            result = len(r)
        except OverflowError as exc:
            return {"error": error_text(exc)}
    elif unit == "bool":
        result = bool(r)
    elif unit == "get":
        try:
            result = r[fields["i"]]
        except IndexError as exc:
            return {"error": error_text(exc)}
    elif unit == "search":
        if mathematical_length(r) > 32:
            return {"rejected": "budget"}
        x = fields["x"]
        result = (*search_one(r, x), *search_one(r, IntProbe(x)))
    else:
        sl = slice(fields["u"], fields["v"], fields["t"])
        if unit == "slice":
            try:
                sliced = r[sl]
                indices = sl.indices(mathematical_length(r))
            except ValueError as exc:
                return {"error": error_text(exc)}
            result = indices, range_fields(sliced)
        else:
            n = fields["n"]
            if n > 32:
                return {"rejected": "budget"}
            if n < 0:
                try:
                    result = sl.indices(n)
                except ValueError as exc:
                    return {"error": error_text(exc)}
            elif sl.step == 0:
                seq = [None] * n
                result = (value_or_message(sl.indices, n), value_or_message(seq.__getitem__, sl),
                          value_or_message(r.__getitem__, sl))
            else:
                result = None  # neither implication has an active consequent
    return {"ok": encode(result)}


def dispatch(message):
    if type(message) is not dict:
        raise ProtocolError("request must be a JSON object")
    op = message.get("op")
    if op == "echo" and set(message) == {"op", "value"}:
        return {"ok": encode(decode(message["value"]))}
    if op == "run" and set(message) == {"op", "value", "theorem"}:
        theorem = message["theorem"]
        if type(theorem) is not str or theorem not in THEOREMS:
            raise ProtocolError("unknown theorem")
        return run(THEOREMS[theorem], decode(message["value"]))
    raise ProtocolError("unknown op or unexpected fields")


def unique_keys(pairs):
    obj = {}
    for key, val in pairs:
        if key in obj:
            raise ProtocolError(f"duplicate key: {key}")
        obj[key] = val
    return obj


def main():
    sys.set_int_max_str_digits(0)  # pilot integers are unbounded decimal strings
    for line in sys.stdin:
        try:
            reply = dispatch(json.loads(line, object_pairs_hook=unique_keys))
        except (json.JSONDecodeError, ProtocolError) as exc:
            reply = {"protocol_error": str(exc)}
        print(json.dumps(reply, separators=(",", ":")), flush=True)


if __name__ == "__main__":
    main()
