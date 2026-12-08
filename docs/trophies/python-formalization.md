# What Diffo found in python-formalization

**Date:** 2026-12-03

## TL;DR

[python-formalization](https://github.com/Broyojo/python-formalization) rewrites large parts of CPython and its standard library in Lean, with proofs. Diffo ran 877 tests on the model and CPython 3.15.2. 856 of them agree on every input. We count seven errors, all in the model and all small. The clearest one is that `Enum('C', 'a\x1cb')` has two members in Python and one in the model. Seven more causes concern only which exception is raised or whether one is raised. Because of them, proved theorems about `ipaddress` and `deque` are false for extreme inputs. We reproduced everything with both sides unmodified, without using Diffo. We reported the seven errors and the false theorems on 2026-12-03 as [python-formalization #16](https://github.com/Broyojo/python-formalization/issues/16).

The author confirmed all of it and fixed it on 2026-12-06 in [`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887).

| # | Where | Wrong inputs | Example | CPython | Model |
|---|---|---|---|---|---|
| 1 | Names of an `Enum` given as one text | Names with U+001C to U+001F between or around them | `Enum('C', 'a\x1cb')` | members `a` and `b` | one member |
| 2 | Last line of a token in `tokenize.untokenize` | Tokens that end in `\r\n` | `'a\r\n'` | `'a'` | `''` |
| 3 | `str` methods in the model's bytecode machine | White space other than space, tab and line ends; letters and digits outside ASCII | `'É'.lower()` | `'é'` | `'É'` |
| 4 | The same methods | An empty text to look for | `'abc'.find('')` | 0 | -1 |
| 5 | Table of exception classes | `ImportCycleError`, new in 3.15 | its base classes | `ImportError`, `Exception`, ... | only `object` |
| 6 | The same table | `_IncompleteInputError` | its base classes | `SyntaxError`, ... | only `object` |
| 7 | Formats of the `struct` module, used to compare memoryviews | Formats with `F` or `D`, for complex numbers | two equal views with format `F` | equal | unequal |

The model is at commit `c1c55b0b7c23208288c9604c1fa2faedfd42b586`, and CPython at `5e58eaad7c58df58dfa8ea549c87996e01dd1077`.

## Why these answers are wrong

Number 1 is a missing case. The comment promises Python's rule, and Python's `split()` also takes U+001C to U+001F as white space:

```lean
-- lean/PyLean/CoreLibs/EnumDC/EnumClass.lean:221
/-- The ASCII separators of `.replace(',', ' ').split()`. -/
def isSep (c : Char) : Bool :=
  c == ' ' || c == ',' || c == '\t' || c == '\n' || c == '\r' || c == '\x0b' || c == '\x0c'
```

The others:

- Number 2: the model counts `\r\n` as two line breaks (`PyGrammar/Lexer/Tokenize.lean:189`). Python's own tokenizer does not make such a token, so a caller has to build one.
- Numbers 3 and 4: the bytecode machine has its own short versions of `split`, `strip`, `lower`, `find` and others (`Bytecode/Builtins.lean:1037` and about 1208). The authors may see this as out of scope. Their file calls the machine "enough to run real compiled programs". We count it because the documentation of their test program lists what is excluded and does not list this.
- Numbers 5 and 6: one class is missing and one has a misspelled name (`Bytecode/ObjModel.lean:170, 188`). Number 5 matters only when the import of `struct` fails in a rare way. Number 6 changes nothing that a user can see.
- Number 7: the tables have only the older spellings `Zf` and `Zd` (`BytesObj/Mem/Struct.lean:16`).

The project models many functions more than once. For every error except number 2 we found a second copy that is right.

## Which theorems are false about CPython

These theorems are proved, and they follow the model's definitions. CPython behaves differently for extreme inputs.

`V4InitIntBytes` and `V6InitIntBytes` say which exception `IPv4Address(v)` and `IPv6Address(v)` raise for every integer `v`. Python writes the number into the message, and it refuses to write integers with more than 4,300 digits. So `IPv4Address(10**4300)` raises a plain `ValueError` in CPython and an `AddressValueError` in the model. The project's review record calls the function faithful "for every Int".

`DequeConcatArgs`, `DequeEndsEvict`, `ArrayIterExtendExact` and `BytesIOWritelinesIter` state the error message for a value that cannot be iterated over, for every type name. CPython cuts the name after 200 bytes.

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 to 7 | The seven errors in the model | [python-formalization #16](https://github.com/Broyojo/python-formalization/issues/16) | 2026-12-03 | Fixed in [`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887) |
| not counted | Theorems that are false for extreme inputs, and `int` of a text in `warnings` | the same issue | 2026-12-03 | Fixed in the same commit |

On 2026-12-06 the author confirmed every item on CPython 3.15.2 as an error in the model and closed the issue. The commit restates the `ipaddress`, netmask and `_pydatetime` theorems with the 4,300-digit case and proves them again, applies the `%.200s` cut to the `deque`, `array` and `BytesIO` messages, and fixes the rest. It adds a test for each item; the author's notes are in `reports/reviews/issue16-2026-12-06.md` of the project. While writing the tests the author found one more error in the model (`memoryview.count` did not release its iterator), which we do not count. We then built `PyLean` and `pydiff` at `fae21f3` and ran `repro/11/run.sh` against CPython 3.15.2: all seven errors and the reported theorem items are resolved (for non-ASCII case mapping and digits in the bytecode machine, `fae21f3` returns an explicit model fault instead of a wrong answer).

The issue lists numbers 3 and 4 as maybe out of scope. It suggests no changes, because we had not tried any in a full build of the project when we opened the issue. Four of the causes in the next section are not in it: `int` of a text in the type-object model, the quotes of `getattr`, and the messages of `a2b_hex` and `PyFloat_Pack2`.

## How to fix

All items below were fixed upstream by the author in [`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887) (no local `.diff` needed). Paths start at `lean/PyLean/`.

| # | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 (`Enum` string separators) | `CoreLibs/EnumDC/EnumClass.lean:221` (`isSep`) | Extend `isSep` to Python's `Py_UNICODE_ISSPACE` set (including `U+001C`–`U+001F` and Unicode whitespace) ([`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887)). | Python's `Enum('C', s)` calls `s.replace(',', ' ').split()`, which splits on all `Py_UNICODE_ISSPACE` code points. | `lake build PyLean pydiff` on `fae21f3` and `Findings.lean` against CPython 3.15.2 (`Enum('C', 'a\x1cb')` → `[a, b]`). | Nothing (merged upstream). |
| 2 (`lastLineOf` on `\r\n`) | `PyGrammar/Lexer/Tokenize.lean:189` (`lastLineOf`) | Treat a trailing `\r\n` as a single line break rather than two in `lastLineOf` ([`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887)). | CPython's `splitlines()` strips `\r\n` as one line ending, so `'a\r\n'.splitlines()[-1]` is `'a'`. | `lake build PyLean pydiff` and `Findings.lean` (`lastLineOf 'a\r\n'` → `"a"`, and `untokenize` raises on `{\r\n`). | Nothing (merged upstream). |
| 3 (bytecode `str` whitespace/case) | `Bytecode/Builtins.lean:1037..1208` | Use full Python whitespace in `split`/`strip` and raise an explicit model fault on non-ASCII inputs to `lower`/`upper`/`isdigit` ([`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887)). | Matches CPython on all whitespace inputs and explicitly marks non-ASCII Unicode case/digit tables out of scope rather than returning wrong ASCII-only values. | `lake build PyLean pydiff` and `strmethods.py` + `StrMethods.lean` (all 26 whitespace `split`/`strip` cases agree; the 10 non-ASCII case/digit cases return explicit fault). | Full Unicode case/digit tables in the bytecode machine if desired later. |
| 4 (bytecode `str` empty pattern) | `Bytecode/Builtins.lean:1037..1208` (`find`, `replace`, `split`) | Handle empty pattern `""` in `find` (`0`), `replace` (insert between characters), and `split` (`ValueError: empty separator`) ([`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887)). | Matches CPython's `str.find('') == 0`, `'abc'.replace('', '-') == '-a-b-c-'`, and `'abc'.split('')` raising `ValueError`. | `lake build PyLean pydiff` and `strmethods.py` + `StrMethods.lean` (all empty-pattern cases agree with CPython 3.15.2). | Nothing (merged upstream). |
| 5 (`ImportCycleError`) | `Bytecode/ObjModel.lean:170`, `Bytecode/Builtins.lean` | Add `ImportCycleError` as a subclass of `ImportError` and expose it in builtins ([`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887)). | CPython 3.15 defines `ImportCycleError(ImportError)` in the builtin exception hierarchy. | `lake build PyLean pydiff`, `Findings.lean`, and `strmethods.py exceptions` (all `ImportCycleError` MRO and `except ImportError` checks agree). | Nothing (merged upstream). |
| 6 (`_IncompleteInputError`) | `Bytecode/ObjModel.lean:188`, `Bytecode/Builtins.lean` | Rename the misspelled `IncompleteInputError` entry to `_IncompleteInputError` under `SyntaxError` ([`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887)). | CPython names this internal subclass of `SyntaxError` with a leading underscore. | Same as row 5 (all `_IncompleteInputError` and `IncompleteInputError` checks agree). | Nothing (merged upstream). |
| 7 (`struct` formats `F` and `D`) | `BytesObj/Mem/Struct.lean:16` | Add C99 complex float/double format characters `'F'` (8 bytes) and `'D'` (16 bytes) alongside `'Zf'` and `'Zd'` ([`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887)). | CPython's `struct` and `memoryview` accept `'F'` and `'D'` for single- and double-precision complex values. | `lake build PyLean pydiff` and `Findings.lean` (`structParse` and `compareBufs` for `F`, `<F`, and `D` agree). | Nothing (merged upstream). |
| not counted (extreme-input theorems & `int` separators) | `Ipaddress/`, `Datetime/`, `Sequences/`, `PyIO/`, `CoreLibs/Warn/Option.lean` | Enforce the 4,300-digit integer-string limit, truncate type names to `%.200s` in iterable error messages, and reject `\x1c`–`\x1f` in `warnings`'s `int()` ([`fae21f3`](https://github.com/Broyojo/python-formalization/commit/fae21f3a110e2aae7c3404f8fd39520679644887)). | Matches CPython's `sys.get_int_max_str_digits()` check in decimal formatting, `PyErr_Format` `%.200s` truncation, and `PyLong_FromUnicodeObject` whitespace rules, and re-proves the updated theorems. | `lake build PyLean pydiff` and `Findings.lean` (sections B, D, and E agree with CPython 3.15.2). | The four minor uncounted differences not included in #16 (listed in the next section). |

## What we do not count as an error

Our rules count a difference when both sides give an answer, or when only the model refuses and a proved theorem says that this is right. These seven causes are listed apart. In the second row only the model refuses, and we have not checked whether a theorem says so. The project's README promises the same error messages, so it may see them as errors.

| Place | Example | CPython | Model |
|---|---|---|---|
| `int` of a text, in `warnings` | `int('\x1f7')` | `ValueError` | 7 |
| `int` of a text, in the type-object model | `int('\x0b7')` | 7 | `ValueError` |
| `ipaddress` and the Python version of `datetime` | integers of more than 4,300 digits | a `ValueError` about the digits | the usual exception |
| `getattr(ipaddress, "a'b")` | names with a quote | the name as Python prints it | always in single quotes |
| `deque(x)`, `BytesIO.writelines(x)` | type names over 200 bytes | cut name in the message | full name |
| `a2b_hex(b'0')` | odd length | "Odd number of hexadecimal digits" | "Odd-length string" |
| `PyFloat_Pack2(65520.0)` | too large for 16 bits | message without quotes | message with quotes |

Differences that the project documents, such as error texts that it leaves out on purpose, were not compared.

`islice_C` still shows 2 differences in the recorded run. They come from a mistake in our driver. A second test that calls the model's own function agrees on every input.

## What was tested

We took the modules of the project in a random order that was fixed before the first run, and kept the functions with plain arguments such as numbers, texts, bytes and lists. There are 3,214. The tests reach 1,897 of them, directly or through another function. Most tests call one function once. Texts contain control characters and all kinds of white space on purpose, and numbers come near the limits that CPython has. The shared settings apply.

The inputs were not blind. We read the definitions while writing the tests and drew values near likely mistakes. Numbers 3 and 4 were found by reading and confirmed with 60 small programs, of which 39 differ. Diffo did not find them. All the others showed up as differences in a run.

The recorded runs used 14 seeds, 101 to 106, 112 and 117 to 123, and have 87,655,030 inputs for 876 tests. They took about 66,000 process-seconds on up to 14 processes. One more test, `struct_unpack_from`, has only 2,040 inputs, because its many differences made it slow.

| Test | Inputs | Different | First | Why |
|---|---:|---:|---:|---|
| `enum_names` | 100,005 | 43,091 | 4th | 1 |
| `splitlines_last` | 100,027 | 779 | 222nd | 2 |
| `untokenize_fstring` | 100,012 | 1,196 | 120th | 2 |
| `exception_matches` | 100,260 | 233 | 295th | 5 |
| `exception_mro` | 100,070 | 2,848 | 25th | 5, 6 |
| `struct_calcsize` | 100,009 | 1,621 | 55th | 7 |
| `struct_unpack_from` | 2,040 | 50 | 92nd | 7, and NaNs that the file leaves out of scope |

The other 14 tests with differences are 13 for the causes listed apart, and `islice_C`. With each definition fixed in a copy of the model, the differences of the tests in the table were gone, apart from the NaNs.

## What the driver looks like

```python
# p/11/pybatch12.py
unit('enum_names', lambda t: list(enum.Enum('X', t).__members__))
```

```lean
-- p/11/Batch12.lean
def enumNames (s : List Char) : List String := (CoreLibs.EnumDC.splitNames s).map String.ofList
fn "enum_names" enumNames
```

```text
request:  {"op":"run","theorem":"enum_names","value":{"record":{"a0":{"str":"a\u001d"}}}}
CPython:  {"ok":{"list":[{"str":"a"}]}}
Lean:     {"ok":{"list":[{"str":"a\u001d"}]}}
```

## Appendix: Reproduction

CPython 3.15.2 comes from python-build-standalone 20261201 and has to be unpacked in `p/11/py`.

```bash
cd experiments/lean-models
sh fetch.sh 11 && sh build.sh 11
sh repro/11/run.sh                               # without Diffo; writes the .out files in repro/11
python3 kit/run.py p/11 100000 122 1 enum_names  # one recorded test
```

`strmethods.out` has the programs for numbers 3 and 4. The seed of every test is in `evidence/units.tsv`.
