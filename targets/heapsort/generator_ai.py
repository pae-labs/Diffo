import json
import random
import re
import sys

from diffo_hypothesis import fuzz_one_input
from hypothesis import strategies as st
from hypothesis.control import BuildContext
from hypothesis.internal.conjecture.data import ConjectureData


MIN_INT = -(1 << 63)
MAX_INT = (1 << 63) - 1
MAX_LENGTH = 32
RESTRICTION = "bounded_int_list"

STRATEGY = st.lists(st.integers(MIN_INT, MAX_INT), max_size=MAX_LENGTH)
DECIMAL = re.compile(r"(?:0|-?[1-9][0-9]{0,18})")

SEEDS = (
    [],
    [0],
    [MIN_INT],
    [MAX_INT],
    [-1, -1],
    [MAX_INT, MIN_INT],
    [0] * MAX_LENGTH,
    [MIN_INT, MAX_INT] * (MAX_LENGTH // 2),
)


def encode(values):
    return {"list": [{"int": str(value)} for value in values]}


def bounded_int_list(value):
    if not isinstance(value, dict) or value.keys() != {"list"}:
        return False
    items = value["list"]
    if not isinstance(items, list) or len(items) > MAX_LENGTH:
        return False
    for item in items:
        if not isinstance(item, dict) or item.keys() != {"int"}:
            return False
        decimal = item["int"]
        if not isinstance(decimal, str) or DECIMAL.fullmatch(decimal) is None:
            return False
        if not MIN_INT <= int(decimal) <= MAX_INT:
            return False
    return True


def draw(rng):
    data = ConjectureData(random=rng)
    with BuildContext(data, wrapped_test=draw):
        value = data.draw(STRATEGY)
    data.freeze()
    return value


def dispatch(request):
    if not isinstance(request, dict):
        raise ValueError("request must be an object")
    if request.get("unit") != "heapSort":
        raise ValueError("unknown unit")

    op = request.get("op")
    if op == "describe":
        return {"restrictions": [{
            "id": RESTRICTION,
            "kind": "budget",
            "source": "generator_ai.py: bounded_int_list",
        }]}
    if op == "seeds":
        return {"samples": [encode(values) for values in SEEDS]}
    if op == "generate":
        seed = request.get("seed")
        count = request.get("count")
        if type(seed) is not int or type(count) is not int or count < 0:
            raise ValueError("generate requires an integer seed and a nonnegative integer count")
        rng = random.Random(seed)
        return {"samples": [encode(draw(rng)) for _ in range(count)]}
    if op == "fuzz":
        hex_data = request.get("data")
        if not isinstance(hex_data, str) or re.fullmatch(r"(?:[0-9a-f]{2})*", hex_data) is None:
            raise ValueError("data must be a lowercase hex string encoding whole bytes")
        buffer = bytes.fromhex(hex_data)
        value = fuzz_one_input(STRATEGY, buffer)
        if value is None:
            return {"protocol_error": f"no sample for heapSort in {len(buffer)} bytes"}
        return {"sample": encode(value)}
    if op == "check":
        if "value" not in request:
            raise ValueError("check requires value")
        return {"holds": {RESTRICTION: bounded_int_list(request["value"])}}
    if op == "violate":
        if request.get("restriction") != RESTRICTION:
            raise ValueError("unknown restriction")
        return {"samples": [encode([0] * (MAX_LENGTH + 1))]}
    raise ValueError("unknown operation")


def reject_constant(value):
    raise ValueError(f"invalid JSON constant {value}")


if __name__ == "__main__":
    for line in sys.stdin.buffer:
        try:
            response = dispatch(json.loads(line, parse_constant=reject_constant))
        except Exception as error:
            response = {"protocol_error": str(error) or type(error).__name__}
        print(json.dumps(response, separators=(",", ":")), flush=True)