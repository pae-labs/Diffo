"""Compare zlib-wrapped streams on a fixed, valid corpus. No external inputs."""

import argparse
import json
from pathlib import Path
import platform
import subprocess
import sys
import zlib


LEVEL = 6
CAP = 64
STREAM_LIMIT = 4096  # Receipt size limit, not a compression-ratio requirement.
FIXTURES = (
    ("empty", b""),
    ("text", b"Lean and zlib round trip.\n"),
    ("repeated", b"abc" * 20),
    ("binary64", bytes((i * 151) % 256 for i in range(64))),
)


def inflate(encoded):
    decoder = zlib.decompressobj(wbits=zlib.MAX_WBITS)
    # One sentinel byte distinguishes an exact-cap frame from excess output,
    # while letting inflate read the checksum at the boundary. Never flush unbounded.
    decoded = decoder.decompress(encoded, CAP + 1)
    if len(decoded) > CAP:
        raise ValueError("zlib decoded output exceeds cap")
    if not decoder.eof or decoder.unconsumed_tail or decoder.unused_data:
        raise ValueError("zlib did not consume exactly one complete frame")
    return decoded, encoded  # eof and empty tails establish full consumption.


def byte_field(reply, key, limit):
    value = reply[key]
    if (not isinstance(value, list) or len(value) > limit
            or any(type(n) is not int or not 0 <= n <= 255 for n in value)):
        raise ValueError(f"{key} is not a bounded JSON byte array")
    return bytes(value)


def compare(executable, name, original):
    encoded = zlib.compress(original, LEVEL)
    decoded, consumed = inflate(encoded)
    request = {"input": list(original), "zlibEncoded": list(encoded),
               "zlibConsumed": list(consumed), "zlibDecoded": list(decoded)}
    process = subprocess.run([executable], input=json.dumps(request) + "\n",
                             stdout=subprocess.PIPE, text=True, check=True, timeout=30)
    lines = process.stdout.splitlines()
    if len(lines) != 1:
        raise ValueError(f"expected one native reply, received {len(lines)}")
    reply = json.loads(lines[0])
    if not isinstance(reply, dict):
        raise ValueError("expected a native JSON object")
    lean_encoded = byte_field(reply, "leanEncoded", STREAM_LIMIT)
    lean_decoded = byte_field(reply, "leanDecoded", CAP)
    from_zlib = byte_field(reply, "fromZlib", CAP)
    from_lean, lean_consumed = inflate(lean_encoded)
    verdicts = {}
    for key in ("leanVerdict", "zlibVerdict"):
        verdict = reply[key]
        if not isinstance(verdict, dict) or verdict.get("q") != "holds":
            raise ValueError(f"{key} did not hold: {verdict!r}")
        verdicts[key] = {"q": verdict["q"]}
    directions = {"leanToLean": lean_decoded, "leanToZlib": from_lean,
                  "zlibToZlib": decoded, "zlibToLean": from_zlib}
    for direction, observed in directions.items():
        if observed != original:
            raise ValueError(f"{direction} decoded {observed.hex()}, expected {original.hex()}")
    return {"fixture": name, "request": request, "leanEncoded": list(lean_encoded),
            "zlibConsumedFromLean": list(lean_consumed), "verdicts": verdicts,
            "decoded": {key: list(data) for key, data in directions.items()}}


def build_context():
    package = Path(__file__).resolve().parent
    manifest = json.loads((package / "lake-manifest.json").read_text(encoding="utf-8"))
    locked = {p["name"]: p["rev"] for p in manifest["packages"]}
    revisions = {"lean-zip": locked["«lean-zip»"], "zipCommon": locked["zipCommon"]}
    toolchain = subprocess.check_output(["lean", "--version"], cwd=package, text=True).strip()
    return {"lakeLockedRevisions": revisions, "packageDirectoryLeanVersion": toolchain}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("native_exe", type=Path)
    args = parser.parse_args()
    executable = args.native_exe.resolve()
    try:
        context = build_context()
    except (OSError, subprocess.CalledProcessError, ValueError, KeyError) as exc:
        sys.exit(f"package build context: {exc}")
    cases = []
    for name, data in FIXTURES:
        try:
            cases.append(compare(executable, name, data))
        except (OSError, subprocess.SubprocessError, ValueError, KeyError, zlib.error) as exc:
            sys.exit(f"{name}: {exc}")
    print(json.dumps({"versions": {"python": platform.python_version(),
                                   "zlibBuild": zlib.ZLIB_VERSION,
                                   "zlibRuntime": zlib.ZLIB_RUNTIME_VERSION},
                      "packageBuildContext": context,
                      "compressionLevel": LEVEL, "decodedByteCap": CAP,
                      "counts": {"fixtures": len(cases),
                                 "selfCheckerHolds": sum(len(c["verdicts"]) for c in cases),
                                 "decodedMatches": sum(len(c["decoded"]) for c in cases)},
                      "cases": cases}, indent=2))


if __name__ == "__main__":
    main()
