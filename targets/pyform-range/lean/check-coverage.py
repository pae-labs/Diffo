"""Check per-request model coverage against the ordinary worker (Linux)."""

from contextlib import contextmanager
import ctypes
import json
import os
from pathlib import Path
import select
import subprocess
from time import monotonic

SIZE = 64 * 1024
TIMEOUT = 5
HERE = Path(__file__).resolve().parent
COVERAGE_INFO = {"op": "coverage_info", "value": {"none": None}}


def expect(condition, message):
    if not condition:
        raise AssertionError(message)


def coverage_env(shmid=None, size=SIZE):
    env = os.environ.copy()
    env.pop("DIFFO_LEAN_COVERAGE_SHMID", None)
    env.pop("DIFFO_LEAN_COVERAGE_MAP_SIZE", None)
    if shmid is not None:
        env["DIFFO_LEAN_COVERAGE_SHMID"] = str(shmid)
        env["DIFFO_LEAN_COVERAGE_MAP_SIZE"] = str(size)
    return env


@contextmanager
def start(name, shmid):
    with subprocess.Popen(
        [HERE / ".lake" / "build" / "bin" / name],
        env=coverage_env(shmid), stdin=subprocess.PIPE, stdout=subprocess.PIPE,
    ) as worker:
        try:
            yield worker
            worker.stdin.close()
            expect(worker.wait(timeout=TIMEOUT) == 0, f"{name} exited with {worker.returncode}")
        except BaseException:
            worker.kill()
            worker.wait()
            raise


def request(worker, payload):
    worker.stdin.write(json.dumps(payload).encode() + b"\n")
    worker.stdin.flush()
    deadline = monotonic() + TIMEOUT
    reply = bytearray()
    while not reply.endswith(b"\n"):
        remaining = deadline - monotonic()
        timeout_message = f"{worker.args[0]} timed out replying to {payload['op']}"
        expect(remaining > 0, timeout_message)
        ready, _, _ = select.select([worker.stdout], [], [], remaining)
        expect(ready, timeout_message)
        chunk = os.read(worker.stdout.fileno(), 65536)
        expect(chunk, f"{worker.args[0]} closed stdout before replying to {payload['op']}")
        reply.extend(chunk)
    expect(worker.poll() is None, f"{worker.args[0]} exited before the map could be read")
    return json.loads(reply)


def tagged_int(value):
    return {"int": str(value)}


def slice_request(step):
    return {
        "op": "run", "theorem": "PyLean.RangeSlice.rangeSliceSeq_proven",
        "value": {"record": {
            "a": tagged_int(0), "b": tagged_int(8), "s": tagged_int(1),
            "u": {"none": None}, "v": {"none": None}, "t": tagged_int(step),
        }},
    }


def slice_reply(indices, result):
    return {"ok": {"tuple": [
        {"tuple": list(map(tagged_int, indices))},
        {"tuple": list(map(tagged_int, result))},
    ]}}


def edge_set(addr):
    return {i for i, bit in enumerate(ctypes.string_at(addr, SIZE)) if bit}


def replay(addr, shmid, ordinary):
    with start("diffo-adapter-coverage", shmid) as covered:
        info = request(covered, COVERAGE_INFO)
        expect(set(info) == {"guard_count", "map_size"}, f"bad coverage handshake: {info}")
        expect(info["map_size"] == SIZE, f"bad coverage map size: {info}")
        expect(0 < info["guard_count"] < SIZE, f"bad guard count: {info}")
        expect(not edge_set(addr), "startup/handshake wrote the shared map")
        echo = {"op": "echo", "value": {"none": None}}
        expect(request(covered, echo) == {"ok": echo["value"]}, "unexpected echo reply")
        expect(not edge_set(addr), "echo wrote the shared map")

        positive_reply = slice_reply((0, 8, 2), (0, 8, 2, 4))
        negative_reply = slice_reply((7, -1, -2), (7, -1, -2, 4))

        def run(step, expected):
            payload = slice_request(step)
            reply = request(covered, payload)
            baseline = request(ordinary, payload)
            expect(reply == baseline == expected, f"step={step}: unexpected reply: {reply}")
            edges = edge_set(addr)
            expect(edges and max(edges) < info["guard_count"], f"step={step}: invalid edges")
            return edges

        positive = run(2, positive_reply)
        ctypes.memset(addr, 0, SIZE)
        checked = {**slice_request(2), "op": "check_q", "output": positive_reply}
        verdict = request(covered, checked)
        baseline = request(ordinary, checked)
        expect(verdict == baseline == {"q": "holds"}, f"unexpected check_q reply: {verdict}")
        expect(not edge_set(addr), "check_q wrote the shared map")
        negative = run(-2, negative_reply)
        ctypes.memset(addr, 0, SIZE)
        # The same Lean process can lazily initialize closed values on first use.
        # A warm positive request must not see any negative-only or stale edges.
        expect(run(2, positive_reply) <= positive, "repeat did not isolate positive edges")
        return info, positive, negative


def expect_attachment_failure(shmid, size):
    result = subprocess.run(
        [HERE / ".lake/build/bin/diffo-adapter-coverage"],
        env=coverage_env(shmid, size), input=json.dumps(COVERAGE_INFO).encode() + b"\n",
        capture_output=True, timeout=TIMEOUT, check=False,
    )
    expect(result.returncode != 0 and not result.stdout, "invalid coverage attachment answered")
    expect(b"cannot attach Lean coverage map" in result.stderr, f"unexpected error: {result.stderr}")


def main():
    expect((HERE / ".lake/build/bin/diffo-adapter-coverage").is_file(), "coverage worker not built")
    libc = ctypes.CDLL(None, use_errno=True)
    libc.shmget.argtypes = (ctypes.c_int, ctypes.c_size_t, ctypes.c_int)
    libc.shmat.argtypes = (ctypes.c_int, ctypes.c_void_p, ctypes.c_int)
    libc.shmat.restype = ctypes.c_void_p
    libc.shmdt.argtypes = (ctypes.c_void_p,)
    libc.shmctl.argtypes = (ctypes.c_int, ctypes.c_int, ctypes.c_void_p)
    shmid = libc.shmget(0, SIZE, 0o600)  # IPC_PRIVATE
    if shmid < 0:
        raise OSError(ctypes.get_errno(), "shmget")
    addr = libc.shmat(shmid, None, 0)
    try:
        if addr == ctypes.c_void_p(-1).value:
            raise OSError(ctypes.get_errno(), "shmat")
        expect_attachment_failure(shmid, SIZE // 2)
        expect_attachment_failure(-1, SIZE)
        short_id = libc.shmget(0, SIZE // 2, 0o600)
        if short_id < 0:
            raise OSError(ctypes.get_errno(), "shmget")
        try:
            expect_attachment_failure(short_id, SIZE)
        finally:
            libc.shmctl(short_id, 0, None)  # IPC_RMID
        expect_attachment_failure(short_id, SIZE)  # IPC_STAT now fails for this id.
        with start("diffo-adapter", shmid) as ordinary:
            reply = request(ordinary, COVERAGE_INFO)
            expect(reply == {"protocol_error": "unknown operation: coverage_info"},
                   f"plain adapter did not reject coverage as unsupported: {reply}")
            for payload, reason in (
                ({"op": "unknown"}, "property not found: value"),
                ({"op": "unknown", "value": {"none": 1}}, "expected null for none"),
            ):
                reply = request(ordinary, payload)
                expect(reply == {"protocol_error": reason}, f"value validation changed: {reply}")
            first = replay(addr, shmid, ordinary)
            ctypes.memset(addr, 0, SIZE)
            # Replay the same cold order: switching it can move a lazy first-use
            # edge from one request to another without changing the coverage union.
            second = replay(addr, shmid, ordinary)
            expect(first == second, "new worker changed handshake or cold request coverage")
            info, positive, negative = first
            new_edges = negative - positive
            expect(new_edges, "negative slice did not add any model edges")
            print(f"guards={info['guard_count']} map={info['map_size']} "
                  f"positive={len(positive)} negative={len(negative)} "
                  f"negative-only={len(new_edges)}; restart matched")
    finally:
        if addr != ctypes.c_void_p(-1).value:
            libc.shmdt(addr)
        libc.shmctl(shmid, 0, None)  # IPC_RMID


if __name__ == "__main__":
    main()
