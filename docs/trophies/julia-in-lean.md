# What Diffo found in julia-in-lean

**Date:** 2026-12-03

## TL;DR

[julia-in-lean](https://github.com/MilesCranmer/julia-in-lean) rewrites parts of Julia's base library as a Lean model, so that people can prove things about Julia code. Diffo ran 462 of its definitions and the real Julia functions on the same inputs and found three errors, all in the model and none in Julia. They make eight definitions wrong, seven of which model the public functions `log`, `log2`, `log10` and `sincosd`. We reproduced each one with the unmodified model and an official Julia build, without using Diffo. We reported all three to the project on 2026-12-03.

| # | Function | Wrong inputs | Example | Julia | Model |
|---|---|---|---|---|---|
| 1 | `log`, `log2`, `log10` for `Float64` and `Float32` (6 definitions) | Positive numbers below 2^-1023 (`Float64`) or 2^-127 (`Float32`) | `log2(5.0e-324)` | -1074.0 | -1023.0 |
| 2 | `sincosd` for `Float16` (1 definition) | 10 of all 65,536 inputs | cosine in `sincosd(Float16(13.125))` | 0.97363 | 0.97412 |
| 3 | `Base.pack8bools`, internal (1 definition) | 240 of the 256 valid inputs | `pack8bools(0x1000000)` | 8 | 0 |

All line numbers below refer to model commit `de862b56ffbf2dd2ea210b82b3c235b0550624ec` and Julia commit `f755f49a9e41380d7da126b3c1db9fe7f83dd027` (1.15.0-DEV). Model paths start at `julia-base/JuliaLean/`.

## Why the logarithm of a tiny number is wrong

Floating-point numbers close to zero are stored with fewer digits than usual. Julia first multiplies such a number by 2^54 to get a full set of digits, then subtracts 54 from the exponent to undo the multiplication. The exponent it subtracts from lies between 3 and 54, so the result is usually negative. `Float32` works the same way with 25 in place of 54.

```julia
# base/special/log.jl, _log(x::Float64, ...)
m = ((xu >> 52) % Int) & 0x07ff - 54
```

```lean
-- base/special/log.lean:794, logImpl64
(xBits, (xBits / 2^52 % 2048 : Nat) - 54)
```

The model does this subtraction in `Nat`, Lean's type for whole numbers from zero up. There, 3 - 54 is 0. The model therefore undoes only part of the multiplication and treats the number as larger than it is. Numbers from 2^-1023 up to the normal range come out right, because their exponent is exactly 54 and 54 - 54 is 0 in both types.

The error can be large. For `5.0e-324`, the smallest positive `Float64`, the model's `log` gives -709.09 and Julia gives -744.44. The same file has a second version, `logImpl` at line 206, that converts to `Int` before subtracting. The wrong version is the one behind the public `log`: `Bindings/base/math.lean:295` uses `log_64` and `log_32`.

## Why `sincosd` is off in the last digit for `Float16`

`sincosd(x)` returns the sine and cosine of an angle in degrees, and Julia defines it as `(sind(x), cosd(x))`. `Float16` has too little precision for the conversion from degrees, so Julia has separate `Float16` versions of `sind` and `cosd`. They compute in `Float32` and round once at the end.

```lean
-- base/special/trig.lean:1837
def sincosd (T : FTy) (x : FV T) : Jl (FV T × FV T) := do return (← sind T x, ← cosd T x)
```

The model calls its general `sind` and `cosd` for every type, so the `Float16` case never goes through `Float32`. Diffo tried all 65,536 `Float16` inputs. The sine differs for 4 of them and the cosine for 6, each in the last bit. The model does contain the `Float32` detour as `degF16` at line 3218, but `sincosd` does not use it.

## Why `pack8bools` loses bits

`pack8bools` takes eight booleans stored in one 64-bit word, one per byte, and packs them into a single byte. Julia does it in three steps, and each step shifts the word that the previous step has just updated. The model shifts the original word all three times.

```julia
# base/bitarray.jl:266
z |= z >>> 7
z |= z >>> 14
z |= z >>> 28
```

```lean
-- base/bitarray.lean:491
and_int (or_int (or_int (or_int z (lshr_int z (u64 7)))
  (lshr_int z (u64 14))) (lshr_int z (u64 28))) (u64 255)
```

Of the 256 words that hold eight booleans, 240 give a wrong byte. The function is internal to Julia, but the model calls this version when it copies an array of booleans into a bit array (line 601).

The model also has a correct version, `Models1Group15.pack8bools` at line 5265, and the proof in `Proofs/base/bitarray/copyto_append.lean:776` is about that one. The property that the wrong version should satisfy is written down as `BitArrayPackHelpers` in `Proofs/base/bitarray/common/count.lean:872`. We found no proof of it, and there cannot be one, because the 240 inputs contradict it.

## Why the proofs did not rule the errors out

The model has proved theorems about `log2`, `pack8bools` and `sincosd`. In the examples above, Julia's answers satisfy them. They did not rule the errors out because they are about another copy or say too little. Paths in this section start at `julia-base/JuliaLean/`.

| Function | What is proved | About which definition | Why the error remains |
|---|---|---|---|
| `log2`, `Float64` | `log2Pow2Exact`: log2(2^k) = k for every k from -1074 to 1023 (`Proofs/base/math/Universal.lean:41`) | `MathFuncs.log2`, which is right | `log2_64` breaks the same property for 51 values of k, from -1074 to -1024 |
| `pack8bools` | `Pack8BoolsBitIncidence`: which input bits decide each output bit (`Proofs/base/bitarray/copyto_append.lean:1736`) | `Models1Group15.pack8bools`, which is right | `base.bitarray.pack8bools` breaks the same property, for example at 2^24 |
| `sincosd` | `P_special_trig_1543`: `sincosd` has a result (`Proofs/base/math/MathCovRows.lean:743`) | `TrigMisc.sincosd`, a copy with the same body | "Has a result" means `∃ r, x = r`, which is true of every value, right or wrong |

Lean confirms the first two rows. `Theorems.lean` states each property for any copy of the function and proves that the tested copy does not have it.

The project's own test missed the logarithm for the same reason as the proof. Its list of inputs (`Proofs/base/special/log/Check.lean`) contains the bit pattern 1, which is `5.0e-324`, but the test runs the functions in `MathFuncs`.

The first error also affects `log` and `log10` and the three `Float32` functions. For the inputs that go wrong, we saw only theorems of the kind "has a result" about other copies of these. We did not search for them systematically.

## Where the reports stand

| # | Function | Issue | Reported | Status |
|---|---|---|---|---|
| 1 | `log`, `log2`, `log10` | [#3](https://github.com/MilesCranmer/julia-in-lean/issues/3) | 2026-12-03 | Awaiting maintainer feedback |
| 2 | `sincosd` for `Float16` | [#4](https://github.com/MilesCranmer/julia-in-lean/issues/4) | 2026-12-03 | Awaiting maintainer feedback |
| 3 | `pack8bools` | [#5](https://github.com/MilesCranmer/julia-in-lean/issues/5) | 2026-12-03 | Awaiting maintainer feedback |

Each issue suggests a fix. We tried each fix on a copy of the definition outside the model and compared it with Julia. The logarithms agreed on 60,000 inputs, most of them below the normal range, and `sincosd` agreed on all 65,536. `pack8bools` agreed on the 256 valid words and on 20,000 random ones. We then applied each patch alone (`fix-3.diff`, `fix-4.diff`, `fix-5.diff`) to a clean checkout of `de862b56`: the changed modules, `JuliaLean.Bindings.base.math`, and all proof modules that import them (`Proofs.base.special.log.Check`, `Proofs.base.special.trig`, `Proofs.base.math`, `Proofs.base.bitarray`, and `Proofs.base.abstractarray.specifications`) build cleanly without breaking any existing proof. On the day of the reports, the tested commit was still the newest one, and no earlier issue described these errors.

## How to fix

Model paths below start at `julia-base/JuliaLean/`.

| # | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 (`log`, `log2`, `log10` for `Float64` and `Float32`) | `base/special/log.lean:794, 858` (`logImpl64`, `logImpl32`) | Cast `(xBits / 2^52 % 2048 : Nat)` and `(xBits / 2^23 % 256 : Nat)` to `Int` before subtracting `54` and `25` (`fix-3.diff`). | Julia (`base/special/log.jl`) computes `((xu >> 52) % Int) & 0x07ff - 54` in signed `Int` so subnormal exponents undo the `2^54` / `2^25` rescaling instead of truncating at `0` in `Nat`. | Built `JuliaLean.base.special.log`, `Bindings.base.math`, `Proofs.base.special.log.Check`, and `Proofs.base.math` from a clean checkout, `Findings.lean` against Julia `f755f49a9e`, and 60,000 subnormal/random inputs. | Connecting `log2Pow2Exact` (`Proofs/base/math/Universal.lean`) to `log2_64` in addition to `MathFuncs.log2`. |
| 2 (`sincosd` for `Float16`) | `base/special/trig.lean:1837` (`sincosd`) | Move `degF16` above `sincosd` and dispatch `T = .f16` through `degF16 (sind .f32)` and `degF16 (cosd .f32)` (`fix-4.diff`). | Julia (`base/special/trig.jl:1543, 1603-1606`) defines `sincosd(x) = (sind(x), cosd(x))`, whose `Float16` methods compute in `Float32` and round once to `Float16`. | Built `JuliaLean.base.special.trig`, `Bindings.base.math`, `Proofs.base.special.trig`, and `Proofs.base.math` from a clean checkout, `Findings.lean`, and all 65,536 `Float16` inputs (0 differences). | Replacing the tautological `HasResult` property (`P_special_trig_1543`) with a value specification. |
| 3 (`Base.pack8bools`) | `base/bitarray.lean:491` (`pack8bools`) | Rebind `z` sequentially across the shifts by `7`, `14`, and `28` (`let z := or_int z (lshr_int z ...)` three times) before masking with `255` (`fix-5.diff`). | Julia (`base/bitarray.jl:266`) mutates `z` in place (`z \|= z >>> 7; z \|= z >>> 14; z \|= z >>> 28`), cascading the shifted bits into the low byte, just as `Models1Group15.pack8bools` already does. | Built `JuliaLean.base.bitarray`, `Proofs.base.bitarray`, and `Proofs.base.abstractarray.specifications` from a clean checkout, `Findings.lean`, all 256 valid 8-bool words, and 20,000 random `UInt64` words. | Proving `BitArrayPackHelpers` (`Proofs/base/bitarray/common/count.lean:872`) on `base.bitarray.pack8bools`. |

## What we do not count as an error

`Base.Ryu.mulshift` for `UInt128` also gives different answers. Julia computes it in a number type without a size limit, and the model stays within 128 bits. Julia never calls the function with `UInt128`, so this does not affect any result a user can see.

Six internal functions have a documented limit on their arguments or are only called within one. Outside those limits some of them differ from Julia or stop. We tested them within the limits, where they agree except for `mulshift` on `UInt128`.

## What was tested, and in which combinations

Each test calls one function once, with fresh arguments, on both sides. There are no sequences of calls and no function's result is passed to another, because these functions keep no state between calls. What we combined is functions with argument types: `log2` on `Float32` and `log2` on `Float64` are two combinations. A Lean program listed the definitions that cite Julia source lines, and we kept those that can be called with plain values such as numbers and booleans. Each was matched with the method Julia really runs for the same types. That gave 462 definitions in 4,125 combinations.

The inputs were random, without coverage feedback: Diffo ran in its `run` mode, where earlier answers do not influence later inputs. The generator knows only the argument types, the numbers that appear in the cited Julia source, and the documented limits of six internal functions.

| Setting | Value |
|---|---|
| At most 65,536 possible inputs | Try all of them |
| More possible inputs | Boundary values first, at most 4,000, then 2,000 random inputs |
| Random floats | 10% boundary values, 20% integers and simple fractions, 15% close to 1, 25% ordinary sizes, 30% with every exponent equally likely |
| Random integers | 50% with every number of bits equally likely; 10% each for boundary values, powers of two, multiples of powers of ten, midpoints between floats, and text read as a number |
| Numbers from the source | In 25% of the random inputs, one argument is set to such a number or a value next to it |
| Comparison | Exact value, with all NaNs equal. For exceptions, the class only |
| Diffo options | `--count 2000 --seed 17 --timeout 20` (seconds per input) |

The settings matter for the logarithms. Numbers below 2^-1023 are a tiny part of the number line, and a generator that draws ordinary decimals would almost never produce one. The smallest positive number is a boundary value here, so each of the six logarithm definitions failed on its second input.

## What the driver looks like

The driver is the small program that receives an input, calls the function and prints the answer. There is one for Julia and one for Lean. Both are generated, and each serves all 4,125 combinations. These are the two entries for `log2` on `Float64`:

```julia
# Worker.jl
"f04039" => raw"let g = (x0,) -> (Base.:(log2))(x0); Entry{typeof(g),Tuple{Float64,}}(g, false) end",
```

```lean
-- worker/Fn/C94.lean
def f04039 : List String → Option String := Wire.Run.run fun x0 => @JuliaLean.base.special.log.log2_64 x0
```

A request is one line with the name of the entry and its arguments. Floats travel as their bit pattern, so no digits are lost in printing. An answer is a value or the class of an exception, such as `!DomainError`. This is the exchange for `log2(5.0e-324)`, whose bit pattern is 1:

```text
request:  f04039 1
Julia:    13875810354254053376
Lean:     13875581655835475968
```

The entries call the functions directly and contain no logic of their own. Converting values is shared code, in `worker.jl.in` for Julia and `Wire.lean` for Lean. A thin Python program, `worker.py`, translates between these lines and Diffo's messages.

## How long it ran

There were two runs, both on one machine with 80 hardware threads (Intel Xeon Gold 6230). Seconds were enough to find the errors. The long run added nothing new.

| | Recorded run | 24-hour run |
|---|---|---|
| Date | 2026-12-02 | 2026-12-02 02:44 to 2026-12-03 02:45 PST |
| Tool | Diffo, every observation saved | `campaign.py`, which compares the two drivers directly |
| Scope | All 462 definitions, 4,125 combinations | The 383 definitions with more than 65,536 possible inputs, 3,741 combinations |
| Processes | 30 at a time | 48 at a time |
| Time | 7.1 process-hours in total, 4 seconds for a typical combination | 24 hours, 3 process-hours for each definition |
| Inputs | 34,432,715 | 61,070,272,894 |
| Seed | 17 | 20261202 |
| Errors found | All three | The logarithms and `pack8bools` again, nothing new |

The next table shows what each wrong function needed in the recorded run, and how much the 24-hour run added. `sincosd` is not in the 24-hour run because its 65,536 inputs had all been tried.

| Function | Inputs, recorded run | Wrong | First wrong input | Time | Inputs, 24-hour run | Wrong |
|---|---:|---:|---:|---:|---:|---:|
| `log2`, `Float64` | 2,187 | 81 | 2nd | 2.8 s | 43,737,063 | 2,225,673 |
| `log`, `Float64` | 2,187 | 81 | 2nd | 2.8 s | 43,608,281 | 2,217,951 |
| `log10`, `Float64` | 2,187 | 81 | 2nd | 2.7 s | 43,687,995 | 2,222,728 |
| `log2`, `Float32` | 2,181 | 112 | 2nd | 3.0 s | 28,651,212 | 1,463,839 |
| `log`, `Float32` | 2,181 | 112 | 2nd | 3.0 s | 28,456,421 | 1,454,260 |
| `log10`, `Float32` | 2,181 | 112 | 2nd | 3.1 s | 28,544,947 | 1,456,754 |
| `sincosd`, `Float16` | 65,536 | 10 | 19,089th | 118 s | 0 | 0 |
| `pack8bools` | 2,076 | 451 | 37th | 2.0 s | 213,287,720 | 47,091,695 |

The times include starting both drivers and reducing the example, but not building them. The `pack8bools` inputs were arbitrary 64-bit words, so most of them are outside the 256 valid ones; we checked those 256 separately. While building the tools we had already seen all three errors in shorter comparisons without Diffo. An earlier 24-hour run on this project had tested only `gcd` on 8-bit integers and found no difference. The full results describe the method, its limits and what else the inputs would have caught.

## Appendix: Reproduction

You need the model at the commit above with Lean v4.34.1, and Julia at the commit above. We used the archive from build 1187 of Julia's own CI (SHA-256 `3dd156ce5003aed50bfffa96c99610d833f84d19b541e99813d9b2040afa1519`). `Base.GIT_VERSION_INFO.commit` shows which commit a Julia binary was built from.

### Show the wrong answers without Diffo

Both scripts print the answers for the same inputs, as bit patterns.

```bash
julia --startup-file=no experiments/julia-functions/findings/findings.jl

# In the model's julia-base directory, with DIFFO set to this repository:
lake build JuliaLean.base.special.log JuliaLean.base.special.trig JuliaLean.base.bitarray JuliaLean.base.ryu.utils
lake env lean --run "$DIFFO/experiments/julia-functions/findings/Findings.lean"
```

Output on 2026-12-03:

| Input | Julia | Model |
|---|---|---|
| `log2(5.0e-324)` | 13875810354254053376 (-1074.0) | 13875581655835475968 (-1023.0) |
| `log(5.0e-324)` | 13873131416795836867 (-744.44) | 13872820470454844257 (-709.09) |
| `log10(5.0e-324)` | 13867767316136018804 (-323.31) | 13867497231575896608 (-307.95) |
| `log2(1.0f-45)` | 3272933376 (-149.0) | 3271426048 (-127.0) |
| `log(1.0f-45)` | 3268316880 (-103.28) | 3266318132 (-88.03) |
| `log10(1.0f-45)` | 3258149364 (-44.85) | 3256413273 (-38.23) |
| `sincosd(Float16(13.125))` | 13124, 15306 | 13124, 15307 |
| `pack8bools(1 << 24)` | 8 | 0 |
| `mulshift(2, typemax(UInt128), 128)`, not counted | 1 | 0 |

### Check why the proofs did not rule them out

With Lean v4.34.1, in the model's `julia-base` directory:

```bash
lake build JuliaLean.base.special.log JuliaLean.base.special.trig JuliaLean.base.bitarray JuliaLean.Proofs.base.math.Universal
lake env lean "$DIFFO/experiments/julia-functions/findings/Theorems.lean"
```

The second command takes about 2 seconds. It prints the axioms of the two proofs, which are Lean's three standard ones, and then 51 and `some (-1024)`: the number of powers of two that `log2_64` gets wrong, and the largest of them.

### Find the errors again with Diffo

Build the drivers once. `MODEL` is the model checkout, `JULIA` the Julia binary and `RUN` a directory for the results. Compiling the 195 model modules takes about 15 minutes, and building the drivers about 4 more.

```bash
cargo build --release
cd experiments/julia-functions
(cd "$MODEL/julia-base" && lake build $(cat "$OLDPWD/evidence/modules.txt"))
python3 prepare.py all --root "$RUN" --model "$MODEL/julia-base" --julia "$JULIA" --modules evidence/modules.txt
python3 target.py --root "$RUN" --julia "$JULIA" \
  --julia-commit f755f49a9e41380d7da126b3c1db9fe7f83dd027 --model-commit de862b56ffbf2dd2ea210b82b3c235b0550624ec
```

Then run one function. This takes about 3 seconds and reports 81 wrong answers in 2,187 inputs for `log2` on `Float64`:

```bash
../../target/release/diffo run --target "$RUN/targets/base.special.log.log2_64" --unit f04039 \
  --count 2000 --seed 17 --timeout 20 --output "$RUN/log2"
```

The other units are `f04040` (`log_64`), `f04041` (`log10_64`), `f04042` (`log2_32`), `f04043` (`log_32`), `f04044` (`log10_32`) and `f00011` (`base.bitarray.pack8bools`). For `f04112` (`base.special.trig.sincosd`), use `--count 0`, because the first batch already holds every input. On 2026-12-03 we followed these steps in an empty `RUN` directory, with the model and Diffo already compiled. The list of functions was identical, and all eight units gave the same number of wrong answers as the recorded run.

### Repeat the full runs

```bash
python3 record.py --root "$RUN" --diffo ../../target/release/diffo --jobs 30
python3 campaign.py --root "$RUN" --julia "$JULIA" --output "$RUN/campaign" --hours 24 --jobs 48 --seed 20261202
```

A second 24-hour run draws each batch from the same numbered seeds, but the size of a batch depends on how fast the machine is, so the totals will differ. To repeat one batch exactly, call `batch` in `campaign.py` with the `seed` and `count` from its line in `campaign.jsonl`. We did this for one `log2` batch of 210,550 inputs and got the same 10,621 differences and the same hash of all answers.
