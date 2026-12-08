import json
from pathlib import Path
import subprocess
import sys


THEOREM = "Example5.valid_length_succeeds"


def dispatch(req, side, child):
    op = req.get("op")
    if op != "echo" and req.get("theorem") != THEOREM:
        return {"protocol_error": "unknown theorem"}
    if op == "check_q" and side == "lean":
        return {"q": "unchecked", "why": "valid_length_succeeds concerns validateAndProcess, not processInput"}
    if op not in ("echo", "run"):
        return {"protocol_error": "unknown operation"}

    value = req.get("value")
    if not isinstance(value, dict) or value.keys() != {"str"} or not isinstance(value["str"], str):
        return {"rejected": "setup" if side == "original" else "type"}
    text = value["str"]
    if len(text) > 16 or any(not (" " <= c <= "~" or c in "é界🙂") for c in text):
        return {"rejected": "budget" if side == "original" else "precondition"}

    # The alphabet excludes line breaks. Frame as op byte + unmodified UTF-8 + LF;
    # reply '-' for None, '+' followed by the (possibly empty) string for Some.
    child.stdin.write((b"e" if op == "echo" else b"r") + text.encode("utf-8") + b"\n")
    child.stdin.flush()
    result = child.stdout.readline()
    if result == b"-\n" and op == "run":
        return {"ok": {"none": None}}
    if result.startswith(b"+") and result.endswith(b"\n"):
        return {"ok": {"str": result[1:-1].decode("utf-8")}}
    raise RuntimeError(f"invalid or missing frame from {side}: {result!r}")


def main(side):
    binary = {"original": "original-worker", "lean": "lean-worker"}[side]
    with subprocess.Popen([Path(__file__).resolve().parent / "build" / binary],
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as child:
        for line in sys.stdin.buffer:
            print(json.dumps(dispatch(json.loads(line), side, child)), flush=True)
        child.stdin.close()
        if child.wait() != 0:
            raise RuntimeError(f"{side} worker exited with status {child.returncode}")


if __name__ == "__main__":
    main(sys.argv[1])
