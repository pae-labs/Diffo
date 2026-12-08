"""Build only the two greeting functions' workers in an already-copied target."""
import hashlib
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import tomllib


RECIPE = Path(__file__).resolve().parent


def extract(checkout, target, side):
    spec = f"{side['commit']}:{side['source']}"
    blob = subprocess.check_output(["git", "--no-replace-objects", "-C", checkout, "show", spec])
    if hashlib.sha256(blob).hexdigest() != side["sha256"]:
        raise ValueError(f"SHA-256 mismatch for {spec}")
    dest = target / "upstream" / side["source"]
    dest.parent.mkdir(parents=True, exist_ok=True)
    dest.write_bytes(blob)
    return blob


def build(checkout, target):
    with (RECIPE / "diffo.toml").open("rb") as f:
        manifest = tomllib.load(f)
    extract(checkout, target, manifest["original"])
    source = extract(checkout, target, manifest["lean"])
    out = target / "build"
    out.mkdir()
    subprocess.run(["rustc", "--edition=2021", "--crate-name", "greeting_worker", "-O",
                    target / "GreetingWorker.rs", "-o", out / "original-worker"], cwd=out, check=True)

    # Compile the exact processInput declaration in its original namespace. The
    # rest of the tutorial contains unrelated #eval examples and proofs; none
    # are needed by this function, and no proof claim is made by the worker.
    start = source.index(b"\ndef processInput (") + 1
    stop = source.index(b"\n#eval processInput ", start)
    program = (b"namespace Example5\n\n" + source[start:stop] + b"\nend Example5\n\n"
               + (RECIPE / "GreetingWorker.lean").read_bytes())
    (out / "Greeting.lean").write_bytes(program)

    # `elan run` without --install requires an already installed toolchain.
    elan = shutil.which("elan") or Path.home() / ".elan/bin/elan"
    pinned = [elan, "run", manifest["lean"]["toolchain"]]
    with tempfile.TemporaryDirectory(dir=out) as temp:
        c_file = Path(temp) / "Greeting.c"
        subprocess.run([*pinned, "lean", "-c", c_file, "Greeting.lean"], cwd=out, check=True)
        subprocess.run([*pinned, "leanc", "-O2", "-o", "lean-worker", c_file], cwd=out, check=True)


if __name__ == "__main__":
    if len(sys.argv) != 3:
        raise SystemExit("usage: build.py CHECKOUT TARGET")
    build(Path(sys.argv[1]).resolve(), Path(sys.argv[2]).resolve())
