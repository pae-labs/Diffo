"""Build the pinned Lean adapter with SanitizerCoverage on Model.c only."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import tomllib

HERE = Path(__file__).resolve().parent
RUNTIME = HERE.parents[2] / "crates" / "diffo-target-coverage"


def main():
    with (HERE.parent / "diffo.toml").open("rb") as config:
        target = tomllib.load(config)["lean"]
    if (HERE / "lean-toolchain").read_text().strip() != target["toolchain"]:
        raise SystemExit("Lean toolchain pins disagree")
    vendor = HERE.parent / target["checkout"]
    output = HERE / ".lake/build/bin/diffo-adapter-coverage"
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="diffo-coverage-", dir=output.parent) as tmp:
        staging = Path(tmp)
        checkout = staging / "vendor/python-formalization"
        checkout.mkdir(parents=True)
        # Build in a separate project: neither Lake's upstream build cache nor the
        # real ordinary adapter is opened for writing. Use only committed upstream source.
        with (staging / "pinned.tar").open("w+b") as archive:
            subprocess.run(["git", "-C", vendor, "archive", target["commit"], "lean"],
                           stdout=archive, check=True)
            archive.seek(0)
            subprocess.run(["tar", "-xf", "-", "-C", checkout], stdin=archive, check=True)
        project = staging / "lean"
        project.mkdir()
        for name in ("lakefile.toml", "lake-manifest.json", "lean-toolchain",
                     "DiffoAdapter.lean", "DiffoAdapterMain.lean", "DiffoAdapterCoverage.lean"):
            shutil.copyfile(HERE / name, project / name)
        lake = ["lake", "+" + target["toolchain"]]

        def run(*args, **kwargs):
            return subprocess.run(args, cwd=project, check=True, **kwargs)

        run(*lake, "build", "diffo-adapter")
        prefix = Path(run(*lake, "env", "lean", "--print-prefix", text=True,
                          stdout=subprocess.PIPE).stdout.strip())
        leanc = prefix / "bin/leanc"
        ir = project / ".lake/build/ir"
        model = checkout / "lean/.lake/build/ir/PyLean/RangeSlice/Model.c"
        model_object = staging / "Model.coverage.o"
        ffi_object = staging / "coverage-ffi.o"
        coverage_c = staging / "DiffoAdapterCoverage.c"
        coverage_object = staging / "DiffoAdapterCoverage.o"
        run(*lake, "env", "lean", "-c", coverage_c, "DiffoAdapterCoverage.lean")
        compile_flags = ("-c", "-O3", "-DNDEBUG", "-DLEAN_EXPORTING")
        run(leanc, *compile_flags, coverage_c, "-o", coverage_object)
        run(leanc, *compile_flags, HERE / "coverage-ffi.c", "-o", ffi_object)
        # The adapter actually calls Model's sliceIndices and computeSlice;
        # Slice.c is not the implementation of those operations.
        run(leanc, *compile_flags, "-fsanitize-coverage=trace-pc-guard",
            model, "-o", model_object)

        rust_target = HERE / ".lake/build/coverage-rust"
        run("cargo", "build", "--locked", "--release", "--manifest-path", RUNTIME / "Cargo.toml",
            "--target-dir", rust_target,
            env={**os.environ, "LIBAFL_EDGES_MAP_ALLOCATED_SIZE": "65536"})
        runtime = rust_target / "release/libdiffo_target_coverage.a"
        # Keep Lake's compiler/linker/Lean runtime configuration unchanged.
        # Swap exactly the entrypoint and Model object in its link response.
        response = project / ".lake/build/bin/diffo-adapter.rsp"
        args = [json.loads(line) for line in response.read_text().splitlines()]
        for old, new in [(ir / "DiffoAdapterMain.c.o.export", coverage_object),
                         (model.with_suffix(".c.o.export"), model_object)]:
            args[args.index(str(old))] = str(new)
        staged_output = staging / output.name
        run(prefix / "bin/clang", "-o", staged_output, *args, ffi_object, runtime)
        staged_output.replace(output)


if __name__ == "__main__":
    main()
