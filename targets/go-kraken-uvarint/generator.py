import json
import random
import re
import sys


LIMIT = 12
HEX = re.compile(r"(?:[0-9a-f]{2})*")
BUDGET = "max_bytes"
SEEDS = ("", "00", "8001", "007f", "ff" * 9 + "01", "80" * 10,
         "80" * 9 + "02", "80" * 10 + "00")


def draw(rng, mode):
    def continuation(n):
        return bytes(rng.randrange(128, 256) for _ in range(n))

    if mode == 0:  # Every bounded byte string has a chance to appear.
        return rng.randbytes(rng.randrange(LIMIT + 1))
    if mode == 1:  # A successful multi-byte encoding, optionally with trailing data.
        n = rng.randrange(2, 11)
        end = 1 if n == 10 else rng.randrange(1, 128)
        return continuation(n - 1) + bytes([end]) + rng.randbytes(rng.randrange(LIMIT - n + 1))
    if mode == 2:
        return continuation(rng.randrange(1, 11))
    if mode == 3:
        return continuation(9) + bytes([rng.randrange(2, 128)])
    return continuation(10) + rng.randbytes(rng.randrange(1, LIMIT - 9))


def reply(req):
    if req.get("unit") != "uvarint":
        raise ValueError("unknown unit")
    op = req["op"]
    if op == "describe":
        return {"restrictions": [{"id": BUDGET, "kind": "budget", "source": "generator.py: LIMIT"}]}
    if op == "seeds":
        return {"samples": [{"bytes": s} for s in SEEDS]}
    if op == "generate":
        rng = random.Random(req["seed"])
        start = rng.randrange(5)
        return {"samples": [{"bytes": draw(rng, (start + i) % 5).hex()}
                            for i in range(req["count"])]}
    if op == "check":
        value = req["value"]
        s = value.get("bytes") if isinstance(value, dict) and len(value) == 1 else None
        valid = isinstance(s, str) and len(s) <= 2 * LIMIT and HEX.fullmatch(s) is not None
        return {"holds": {BUDGET: valid}}
    if op == "fuzz":
        s = req["data"]
        if not HEX.fullmatch(s):
            raise ValueError("invalid hex data")
        return {"sample": {"bytes": s[:2 * LIMIT]}}
    if op == "violate" and req["restriction"] == BUDGET:
        return {"samples": [{"bytes": "00" * (LIMIT + 1)}]}
    raise ValueError("unknown request")


if __name__ == "__main__":
    for line in sys.stdin:
        try:
            answer = reply(json.loads(line))
        except (ValueError, KeyError, TypeError, AttributeError) as exc:
            answer = {"protocol_error": str(exc)}
        print(json.dumps(answer, separators=(",", ":")), flush=True)
