# Diffo

[![Build](https://github.com/pae-labs/Diffo/actions/workflows/build.yml/badge.svg)](https://github.com/pae-labs/Diffo/actions/workflows/build.yml)
[![Test](https://github.com/pae-labs/Diffo/actions/workflows/test.yml/badge.svg)](https://github.com/pae-labs/Diffo/actions/workflows/test.yml)
[![Publish](https://github.com/pae-labs/Diffo/actions/workflows/release.yml/badge.svg)](https://github.com/pae-labs/Diffo/actions/workflows/release.yml)
[![crates.io](https://img.shields.io/crates/v/diffo-cli.svg)](https://crates.io/crates/diffo-cli)

Differential testing for executable Lean 4 models against the programs they describe.

Diffo runs an original program (in C, Go, Haskell, Java, JavaScript, Julia, Python, Rust, etc.) and its executable Lean 4 model on the same generated inputs, classifies outcomes, shrinks discrepancies, and traces disagreements back to the Lean theorems.

## Highlights

- **Language-agnostic engine** (`diffo-core`, `diffo-fuzz`, `diffo-cli`): communicates with workers over a strict tagged-JSON line protocol (JSONL), supporting both random property-based testing (with automatic shrinking) and LibAFL coverage-guided fuzzing.
- **Built-in harness qualification**: `preflight`, `check-driver`, `check-adapter` (codec round-trip, determinism, upstream examples, planted mutants), `check-restrictions`, and `check-input-types`.
- **Real-world results**: **148 confirmed errors across 19 projects** (138 in Lean models, 10 in original programs; 144 reported in 36 issues, 49 fixed, 10 confirmed). See [docs/trophies/README.md](docs/trophies/README.md).

## Quick Start

### Agent Skill (One-Click Launch)

Install the bundled [Diffo agent skill](skills/diffo/SKILL.md) so your coding agent can build `diffo`, onboard a target, and launch differential testing automatically:

```sh
npx skills add pae-labs/Diffo
# or via skillshub (https://github.com/EYH0602/skillshub):
skillshub add pae-labs/Diffo
```

### 1. Install `diffo`

Requires Rust (`cargo`), Python 3.12+ with [`uv`](https://docs.astral.sh/uv/), and the Lean 4 toolchain(s) required by your target.

Build it in a Diffo checkout:

```sh
uv sync --frozen
cargo build --locked -p diffo-cli
```

The CLI binary is built at `target/debug/diffo`.

Or install it from crates.io. The package is `diffo-cli`; `cargo install diffo` installs an unrelated crate.

```sh
cargo install --locked diffo-cli
```

`prepare` and `check-input-types` run the Python scripts in a checkout's `agents/`. For an installed `diffo`, check out the tag matching `diffo --version`, run `uv sync --frozen` in it, and set `DIFFO_HOME` to that directory. The examples below use `target/debug/diffo`; with an installed binary, use `diffo`.

### 2. Onboard a Project

Diffo supports two standardized workflows (see [docs/onboarding.md](docs/onboarding.md) for the full guide):

1. **Standard Target Onboarding** *(any language, signature, or stateful driver)*:
   Create a `targets/<name>/` directory with `diffo.toml`, `compare.toml`, your original driver, Lean adapter, and input generator, then qualify and run:

   ```sh
   target/debug/diffo preflight --target targets/<name> --unit <unit> < targets/<name>/preflight.json
   target/debug/diffo run --target targets/<name> --unit <unit> --mode random --count 10000 --output runs/<name>
   target/debug/diffo report runs/<name>
   ```

2. **Automatic Fast-Path** *(for projects matching one of the 8 built-in ABIs on Linux with Bubblewrap + Codex)*:

   ```sh
   target/debug/diffo prepare ./your-project --auto --output ready
   target/debug/diffo start ready --output run --seed 1729 --count 248
   ```

   See [docs/cli.md](docs/cli.md) for the supported ABI table and options.

## Repository Layout

```text
crates/
  diffo-core/             Message codec, worker supervisor, classifier, shrinker, checks
  diffo-fuzz/             LibAFL coverage-guided fuzzer integration
  diffo-cli/              The `diffo` command-line tool
  diffo-target-coverage/  Lean edge-coverage instrumentation helper (Linux fuzz mode)
py/diffo_hypothesis/      Python/Hypothesis generator helper library
lean/                     Lean 4 wire codec (`Diffo`) and metatheory helpers
agents/                   Auto-prepare discovery, build, and qualification scripts
skills/diffo/             Agent skill for one-click onboarding and launching Diffo
targets/                  Reference target configurations (heapsort, text-greeting, pyform-range, ...)
docs/                     Onboarding guide, CLI reference, method overview, and trophy ledger
```

## Documentation

- [Onboarding Guide](docs/onboarding.md) — standardized step-by-step guide to connect a fresh project.
- [CLI Reference (`prepare` / `start`)](docs/cli.md) — automatic ABI discovery, timeouts, and exit codes.
- [Method Overview](docs/method/0-overview.md) — pairing, harness construction, differential PBT, and explanation.
- [System Design](docs/system-design.md) — wire protocol, architecture, and trust boundaries.
- [Trophies](docs/trophies/README.md) — confirmed errors, upstream reports, and fix status.

## Citation

If you find this work useful, please cite us as:

```bibtex
@misc{he2026diffodifferentialauditingformalizations,
      title={Diffo: Differential Auditing of Formalizations of Code},
      author={Yifeng He and Yinzhe Zhao and Hao Chen},
      year={2026},
      eprint={2612.15219},
      archivePrefix={arXiv},
      primaryClass={cs.SE},
      url={https://arxiv.org/abs/2612.15219},
}
```

## License

MIT — see [LICENSE](LICENSE).
