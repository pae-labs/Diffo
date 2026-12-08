# What Diffo found in ryanncode/tensor-sieve

**Date:** 2026-12-06

## TL;DR

[ryanncode/tensor-sieve](https://github.com/ryanncode/tensor-sieve) is a Lean 4 formalization of the tensor sieve and of the finite-field point-count certificates implemented in Rust in [ryanncode/krein](https://github.com/ryanncode/krein). Diffo ran all 30 accepted function pairs on the same inputs. Twenty-three agreed on every input. Seven differed on 3,493 inputs, and we reproduced all seven without the generator and the classifier of Diffo, on the unmodified Rust code and the unmodified Lean model. Five units (2,687 inputs) are errors of the model, from three causes: `distinctPrimeFactorsFuel` prepends prime factors in descending order across three units, `isEllipticNonsingular` accepts composite moduli, and `MultiplicityWitness.isValid` enforces three extra conditions that the paired Rust invariant check omits. The other two units (806 inputs) come from our own pairing of one model step against the whole Rust traversal and are not counted as errors. Reported as [tensor-sieve #1](https://github.com/ryanncode/tensor-sieve/issues/1).

| # | Where | Function | Wrong inputs | Example | Rust (`krein`) | Model |
|---|---|---|---|---|---|---|
| 1 | **Model** | `distinctPrimeFactorsFuel`, and `distinctPrimeFactors` and `nextSlice` through it | Integers (or slices containing an integer) with at least two distinct prime factors | `6` (and slice `[6]`) | `[2, 3]` (slice `[3, 2]`) | `[3, 2]` (slice `[2, 3]`) |
| 2 | **Model** | `isEllipticNonsingular` | Composite moduli `p ≥ 5` with `4a³ + 27b² ≢ 0 (mod p)` | `p = 6`, `a = -1`, `b = 0` | `false` | `true` |
| 3 | **Model** | `MultiplicityWitness.isValid` | Certificates accepted by `validate_invariants` that fail the model's extra bound, crossing-flag, or Hasse–Weil checks | `p = 29`, `m = 6`, `crossed = true` | `true` | `false` |

The model is at commit `709d7998b0d9eaebc180fc67e1b09a174439db6a`, built with Lean `v4.32.0`, the toolchain that `lean-toolchain` names. The original is `ryanncode/krein` at commit `b4bdcb2d824c340ebe90367789232fa2f1555781`, built with Rust `1.92.0` (and Node `v24.20.0` for the checked-in WebAssembly bundle).

## Why the model differs from Krein

1. **Reversed prime-factor lists (`TensorSieve/Operator.lean:50-68, 329-334` vs `src/lib.rs:243, 379`).** `distinctPrimeFactorsFuel` trials divisors from `p = 2` upward and prepends each new prime divisor to its accumulator (`p :: acc`), returning factors in descending order; `distinctPrimeFactors` calls it with `acc = []`. Rust's `distinct_prime_factors` pushes each divisor onto a `Vec<u64>`, returning them in ascending order (`[2, 3]` on `6`, `[2, 3, 5, 7]` on `210`). `nextSlice` maps `x / p` over `distinctPrimeFactors x` and deduplicates in order, so descending `p` produces ascending quotients (`[2, 3]` on `[6]`, `[6, 10, 15]` on `[30]`) where Rust produces descending quotients (`[3, 2]` and `[15, 10, 6]`). This single cause explains all 2,166 differences across `distinct_prime_factors_fuel` (715), `distinct_prime_factors` (715), and `next_slice` (736); inputs with zero or one distinct prime factor agree.
2. **Composite moduli accepted in `isEllipticNonsingular` (`AlpogeToy/Contracts/FixtureContract.lean:36-37` vs `src/alpoge_toy/mod.rs:126`).** Rust's `is_elliptic_nonsingular` checks `p >= 5 && is_prime(p)` before testing the discriminant modulo `p`. The model checks only `5 ≤ p ∧ ((4 * a ^ 3 + 27 * b ^ 2) % (p : Int) != 0)`, accepting composite `p` such as `6`, `8`, or `9` whenever the discriminant is nonzero modulo `p` (319 inputs).
3. **Extra checks in `MultiplicityWitness.isValid` (`AlpogeToy/Certificates/CertificateSchema.lean:51-68` vs `src/alpoge_toy/certificates.rs:93`).** Line 51 documents `MultiplicityWitness.isValid` as a `Decidable soundness check matching ZeroMultiplicityCertificate::validate_invariants`. In addition to the structural checks of `validate_invariants`, `isValid` requires `w.deducedUpperBound == expectedBound` (lines 53-61), `w.crossedCharacteristicP == (w.prime ≤ w.multiplicityM)` (line 66), and `checkHasseWeilSqBool w.fieldSize w.genus w.projectivePoints` (line 67). Rust's `validate_invariants` checks positivity, field size, verified flags, degree capacity, and `projective_points <= deduced_upper_bound`, so it accepts 202 witnesses that `isValid` rejects.

## Why the proofs did not rule them out

In the theorem audit, `isEllipticNonsingular` (319 inputs) is `leaves_out`: the theorems in `AlpogeToy` assume a prime field (`Fact (Nat.Prime p)`), leaving composite `p` outside their hypotheses. On the other four units (2,368 inputs), the theorems could not be judged automatically because they quantify over auxiliary parameters not fixed by the single-call input (2,166 inputs on the three factor/slice units) or take witness arguments for which the audit driver had no reader (202 inputs on `validate_multiplicity_witness`). Set-membership theorems about `distinctPrimeFactors` hold regardless of list order.

## What we do not count as an error

Two units (`emission_spectrum_down` and `emission_spectrum_loop`, 403 inputs each, 806 in all) differed because our pairing matched `emissionSpectrumDown` (`TensorSieve/Operator.lean:337-345`), which advances the spectrum from the head of each slice, against `run_compute_wasm` of `krein`, which computes the full traversal. On `(6, 2)`, both start at `(2, (6, 2))`, and the second entry is `(1, (3, 1))` in Rust against `(1, (2, 1))` in Lean. That mismatch comes from the grain of our harness pair and is counted under `harness`, not as an error of either side.

Twenty-three connected units agreed on every input; 29,332 of the 32,825 inputs agreed in all. Fourteen candidate pairs marked for review, one rejected by the source check, and 46 definitions without a counterpart are listed in `experiments/sample/models/15/NOTES.md`.

## What was tested

This model is the fifteenth of the 20 that the sampling protocol draws. An agent, `codex`, connected it in one session of four hours at most. It built the model, enumerated 537 definitions across `TensorSieve`, `PTSymmetry`, and `AlpogeToy`, and sent 91 candidates to pairing. The pairing accepted 30, and all 30 got a unit.

Each unit ran on 1,000 inputs drawn by `generator.py` from `units.py`, plus boundary seeds (small composites, primes and composite moduli from 0 to 40, and perturbed `ec_p29`-shaped certificates). The seed was `2026120715`, and `kit/run.py models 1000 2026120715 8` ran the inputs on eight processes.

The clock ran from 07:36:05 to 07:59:45, which is 1,420 s, on a machine with 80 cores whose load was 7 to 26. Diffo classified 32,825 inputs. All 3,493 differences were present in the first check inside the clock, at 07:57:04 (21 minutes after the clock began).

| Unit | Inputs | Different | Error |
|---|---:|---:|---|
| `next_slice` | 1,024 | 736 | 1 |
| `distinct_prime_factors` | 1,017 | 715 | 1 |
| `distinct_prime_factors_fuel` | 1,017 | 715 | 1 |
| `is_elliptic_nonsingular` | 1,365 | 319 | 2 |
| `validate_multiplicity_witness` | 1,053 | 202 | 3 |
| `emission_spectrum_down` | 1,060 | 403 | not counted (`harness`) |
| `emission_spectrum_loop` | 1,060 | 403 | not counted (`harness`) |

The harness passed all four checks: codec (2,016 round trips per adapter), determinism (2,006 observations across three passes per adapter), all 6 fixtures cited from the tests of the project, and the fourth check after the clock, which kept 1 planted error out of 15 tried (`checkHasseWeilSqBool`) and detected 1 of 1. Neither `tensor-sieve` nor `krein` was modified (`model_changes = 0`).

## What the driver looks like

The original driver is a Rust executable that includes Krein's `src/lib.rs` and `src/alpoge_toy/` unchanged so private functions can be called, and invokes the checked-in WebAssembly module for `run_compute_wasm`. The Lean driver is `Driver.lean`, which serves all 30 units over `DiffoWire.lean`. This is the reduced request for `distinct_prime_factors` and both answers:

```text
{"op":"run","theorem":"distinct_prime_factors","value":{"record":{"a0":{"int":"6"}}}}
original: {"ok":{"list":[{"int":"2"},{"int":"3"}]}}
lean:     {"ok":{"list":[{"int":"3"},{"int":"2"}]}}
```

## Where the report stands

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 to 3 | All three errors across the five units | [tensor-sieve #1](https://github.com/ryanncode/tensor-sieve/issues/1) | 2026-12-07 | Awaiting maintainer feedback |

## Appendix: Reproduction

The script sends the reduced input of every difference to the two drivers of the run, built by the commands in `experiments/sample/models/15/NOTES.md`, without the generator or the classifier of Diffo. Pass unit names to run a subset.

```bash
python3 experiments/sample/repro/15/drivers.py experiments/sample
```

Direct reproduction without Diffo against unmodified checkouts `M` (`tensor-sieve` at `709d799`) and `O` (`krein` at `b4bdcb2`):

```bash
cd "$M" && lake env lean --stdin <<'EOF'
import TensorSieve.Operator
import AlpogeToy.Contracts.FixtureContract
#eval distinctPrimeFactors 6
#eval nextSlice [6]
#eval AlpogeToy.Contracts.isEllipticNonsingular 6 (-1) 0
EOF
```

Lean prints `[3, 2]`, `[2, 3]`, and `true`, where Krein's `distinct_prime_factors(6)`, `next_slice(&[6])`, and `is_elliptic_nonsingular(6, -1, 0)` return `[2, 3]`, `[3, 2]`, and `false`.
