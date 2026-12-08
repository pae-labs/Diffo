# What Diffo found in lean-jinja2

**Date:** 2026-12-03

## TL;DR

[lean-jinja2](https://github.com/NitheeshWorks/lean-jinja2) rewrites Jinja2, the Python library that fills in text templates, in Lean. Diffo ran 138 tests on the model and Jinja2 3.1.6. It found 22 errors in the model and one in Jinja2. Most of the 22 are small: they concern unusual characters, number formats or rare arguments. Two change the output of ordinary templates: an `include` after `extends` is lost, and `round` turns integers into floats. The error in Jinja2 is already known to its authors. We reproduced everything with both sides unmodified, without using Diffo. We reported the 22 errors to lean-jinja2 on 2026-12-03, in [lean-jinja2 #1](https://github.com/NitheeshWorks/lean-jinja2/issues/1) and [#2](https://github.com/NitheeshWorks/lean-jinja2/issues/2).

The model is at commit `2677a3ec370b11375a25e85245a06598619f3576`. Jinja2 3.1.6 is commit `15206881c006c79667fe5154fe80c01c65410679` and ran on CPython 3.13.7 with MarkupSafe 3.0.4. One file of the model names another commit of Jinja2, `5ef70112`. It gives the same answers as 3.1.6 on all our examples.

## Which answers are wrong in the model

The project says that it gives the output of Jinja2 except for a list of deviations. None of these is on the list. Files are in `LeanJinja2/RepoImpl`.

| # | What | Template | Jinja2 | Model | Place |
|---|---|---|---|---|---|
| 1 | `include` and `call` after `extends` | `{% extends 'base' %}{% include 'inc' %}` | `IBE` | `BE` | `Render.lean:763` |
| 2 | `round` of an integer | `{{ 42\|round }}` | `42` | `42.0` | `Filters.lean:850` |
| 3 | Integer to the power of a whole float | `{{ 2 ** 2.0 }}` | `4.0` | `4` | `Runtime.lean:373` |
| 4 | A key given twice | `{{ {'a':1,'a':2} }}` | `{'a': 2}` | `{'a': 1, 'a': 2}` | `Render.lean:473` |
| 5 | `pprint` does not sort or break lines | `{{ {'b':1,'a':2}\|pprint }}` | `{'a': 2, 'b': 1}` | `{'b': 1, 'a': 2}` | `Filters.lean:784` |
| 6 | `tojson` with number keys | `{{ {10:'a',9:'b'}\|tojson }}` | `{"9": "b", "10": "a"}` | `{"10": "a", "9": "b"}` | `Format.lean:200` |
| 7 | `wordwrap` joins spaces | `{{ 'a  b c'\|wordwrap(6) }}` | `a  b c` | `a b c` | `Filters.lean:434` |
| 8 | `wordcount` with punctuation outside ASCII | `{{ 'a…b'\|wordcount }}` | `2` | `1` | `Filters.lean:125` |
| 9 | Letters and digits outside ASCII in `lower`, `upper`, `isalpha` and others | `{{ 'é' is lower }}` | `True` | `False` | `Filters.lean:270` |
| 10 | Capitals of ß, µ and ÿ | `{{ 'straße'\|upper }}` | `STRASSE` | `STRAßE` | `Values.lean:113` |
| 11 | The method `title` | `{{ "it's a2b".title() }}` | `It'S A2B` | `It's A2b` | `Methods.lean:108` |
| 12 | `split` with a limit | `{{ 'a b '.split(none,1)\|last }}` | `b` and a space | `b` | `Methods.lean:16` |
| 13 | Text to number | `{{ '1__0'\|int(-1) }}` | `-1` | `10` | `Filters.lean:134` |
| 14 | Flags and precision in `format` | `{{ '%#x'\|format(255) }}` | `0xff` | `ff` | `Format.lean:50` |
| 15 | Width in `format` on safe text | `{{ '[%6s]'\|safe\|format('<') }}` | `[  &lt;]` | `[     &lt;]` | `Format.lean:88` |
| 16 | `last` of safe text is escaped again | `{{ ('a&b'\|safe)[0:2]\|last }}` | `&` | `&amp;` | `Filters.lean:710` |
| 17 | `replace` on safe text | `{{ ('&amp;'\|safe).replace('&amp;','+') }}` | `+` | `&amp;` | `Filters.lean:810` |
| 18 | `default=none` | `{{ [{}]\|map(attribute='a',default=none)\|map('string')\|list }}` | `['']` | `['None']` | `Filters.lean:77` |
| 19 | Characters that cannot be printed, inside lists | `{{ ['\x85'] }}` | written as `\x85` | the raw character | `Values.lean:99` |
| 20 | A boolean as an index | `{{ 'ab'[true] }}` | `b` | empty | `Runtime.lean:198` |
| 21 | `callable` of an undefined value | `{{ x is callable }}` | `True` | `False` | `Filters.lean:289` |
| 22 | Name of a test given as safe text | `{{ ('odd'\|safe) is test }}` | `True` | `False` | `Filters.lean:262` |

In 1, `inc` prints `I` and `base` prints `BE`. Number 16 needs automatic escaping. Number 10 is a borderline case: the project says that letters beyond Latin-1 are left out. These three letters are in Latin-1, and their capitals are not.

Only one theorem mentions a wrong definition. It says that the filter `upper` equals the function `strUpper`, which is true and repeats number 10. The project's tests run most of these filters, but mostly on short ASCII texts.

## What is wrong in Jinja2

`include ... without context` writes its text directly to the output, even where the output should be collected first. So the text comes out in the wrong place:

```text
template:  {% set x %}{% include 'inc' without context %}{% endset %}[{{ x }}]
Jinja2:    I[]
model:     [I]
```

The same happens in a filter block and in a macro. In a recursive loop it raises `TypeError`. The place is `visit_Include` in `src/jinja2/compiler.py`, near line 1097. This is Jinja issue [#2108](https://github.com/pallets/jinja/issues/2108), with a fix in pull request #2161 that was not merged on 2026-12-03. So it is not a new finding.

## Which changes we tested

We wrote and tested theorem-preserving patches for 19 of the 22 errors: `fix-1.diff` fixes error 1 completely (including `include` inside `for` and `with`), and `fix-2.diff` fixes 18 of the 21 errors of [#2](https://github.com/NitheeshWorks/lean-jinja2/issues/2) (errors 2, 3, 4, 6, 7, 8, 10, 11, 12, 13, 14, 15, 16, 17, 18, 20, 21 and 22). Tested both alone and together from a clean checkout, every existing specification theorem and proof builds unchanged (`renderNodes_succ` included), and every step of the verification gate passes (`lake build`, `scripts/Axioms.lean`, `lake exe props` with 13 properties, `lake exe conformance` with 552 cases, and `scripts/traceability-check.py`).

Three errors of [#2](https://github.com/NitheeshWorks/lean-jinja2/issues/2) are left out of `fix-2.diff`: error 5 (`pprint` sorting and line wrapping, because `tests/Bench.lean:170-171` asserts the unwrapped length `7888890` on a million-integer list), and errors 9 and 19 (full Unicode character categories beyond Latin-1 in `isalpha`/`isdigit`/`islower`/`isupper` and in `pyStrRepr`, which need generated Unicode category tables as in `fix-large.diff`, whereas `CONTRIBUTING.md:190` scopes case mapping to ASCII and Latin-1).

## What we do not count as an error

- One side raises, the other answers. There are 20 such causes, for example `[1,2]|batch(0)`, where Jinja2 answers and the model raises, and `'a'|upper(1)`, where Jinja2 raises and the model ignores the extra argument. Many are real gaps in the model.
- Both sides raise another exception. 14 tests differ only in this way.
- Documented deviations. Floats are exact decimals in the model, random numbers differ, and there are more. We left such inputs out. A few still appeared.

## What was tested

There is a test for each of 53 filters, 39 template tests such as `is odd`, 29 methods of texts and dictionaries, and 11 operators. Each calls one function with fresh arguments. One test compares the tokens of a template. The test `render` builds whole templates from a grammar, with blocks, loops, macros, includes and inheritance, and compares the output. `units.py` and `templates.py` have the details, and the shared settings apply. Error messages were not compared, only the class of the exception.

The recorded run used seed 41 on 16 processes and took 22 minutes. The test of `filesizeformat` was run again with seed 43, because our own code had crashed on some inputs. Together they have 13,837,055 inputs. 67 tests agree on every input, 57 differ in an answer or because one side raises, and 14 differ only in the exception.

How soon a test found something, for some of the errors:

| Test | Inputs | Different | First | Errors |
|---|---:|---:|---:|---|
| `filter_round` | 100,338 | 37,233 | 3rd | 2, and 1,975 other exceptions |
| `op_getitem` | 100,383 | 2,598 | 3rd | 20 |
| `op_pow` | 100,166 | 11,677 | 8th | 3 |
| `filter_wordcount` | 100,187 | 11,406 | 196th | 8 |
| `filter_replace` | 100,393 | 148 | 88th | 17 |
| `method_split` | 100,310 | 1,090 | 311th | 12 |
| `render` | 100,367 | 2,604 | 28th | many; in 133 both sides answer |

All other rows are in `evidence/units.tsv`. Nobody had predicted the 22 errors before the run. To separate them we fixed them in a copy of the model and gave it the differing inputs again.

## What the driver looks like

```python
# p/04/original.py, for render
return Environment(loader=DictLoader(TEMPLATES), autoescape=ae, trim_blocks=trim, lstrip_blocks=lstrip).from_string(src).render(v)
```

```lean
-- p/04/Driver.lean
fn "op_getitem" fun (a b : Value) => ansV (getitemV .default [] a b),
fn "render" fun (src : String) (v : Value) (ae trim lstrip : Bool) =>
  ans (do let t ← Environment.fromString { loader := DictLoader templates, autoescape := .const ae, trimBlocks := trim, lstripBlocks := lstrip } src; t.render (vars v))
```

This exchange shows error 20. The text is a single quote and the index is `false`, which Python takes as 0.

```text
request:  {"op":"run","theorem":"op_getitem","value":{"record":{"a0":{"str":"'"},"a1":{"bool":false}}}}
Jinja2:   {"ok":{"str":"'"}}
Lean:     {"ok":{"tuple":[{"str":"undefined"},{"none":null}]}}
```

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 | `include` and `call` after `extends` | [lean-jinja2 #1](https://github.com/NitheeshWorks/lean-jinja2/issues/1) | 2026-12-03 | Awaiting maintainer feedback |
| 2 to 22 | Filters, methods and operators | [lean-jinja2 #2](https://github.com/NitheeshWorks/lean-jinja2/issues/2) | 2026-12-03 | Awaiting maintainer feedback |

## How to fix

Files are in `LeanJinja2/RepoImpl/` unless noted. Both `fix-1.diff` and `fix-2.diff` were tested alone and together from a clean checkout against `lake build`, `scripts/Axioms.lean`, `lake exe props` (13/13), `lake exe conformance` (552/552), `scripts/traceability-check.py`, and the 85 reproduction templates against Jinja2 3.1.6.

| # | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 | `Render.lean:718, 763, 778, 800`, `Proofs/Render.lean:236`, `Proofs/Total.lean:622` | Suppress `.text` and `.output` when `fr.parent.isSome && fr.curBlock.isNone`, clear `parent := none` inside `callMacro` and `setBlock`, and keep pieces emitted by `include` and `callBlock` in `renderNodes` (`fix-1.diff`). | Jinja2 guards root template data and `{{ ... }}` on `parent_template is None` while `{% include %}` and top-level `{% call %}` yield directly into the root stream even inside `if`, `for`, or `with`. | Clean build, `Axioms.lean` (`renderNodes_succ` preserved), `props`, `conformance` (552/552), traceability, and all `extends`/`include` templates in `repro/04`. | Maintainer feedback on [#1](https://github.com/NitheeshWorks/lean-jinja2/issues/1). |
| 2 | `Filters.lean:856` (`Filters.round`) | Return an `.int` instead of `.float` when `meth == "common"` and the input is `.int` or `.bool` (`fix-2.diff`). | Python's `round(int, ndigits)` returns `int`, and Jinja2's `do_round` only forces `float` for `"ceil"` and `"floor"` or float inputs. | Clean build, `Axioms.lean`, `props`, `conformance` (552/552), traceability, and `round` templates. | Maintainer feedback on [#2](https://github.com/NitheeshWorks/lean-jinja2/issues/2). |
| 3 | `Runtime.lean:382` (`arith` `.pow`) | Return a float when `a.isFloat \|\| b.isFloat` instead of checking only `a.isFloat` (`fix-2.diff`). | In Python, `int ** float` promotes to `float` even when the exponent has no fractional part (`2 ** 2.0 == 4.0`). | Same clean gate and `pow` templates. | Maintainer feedback. |
| 4 | `Render.lean:475` (`evalE` `.dict`) | Deduplicate evaluated dictionary literal keys by `Value.pyEq`, keeping the first key object and the last value (`fix-2.diff`). | Python dictionary literals overwrite earlier entries with equal keys (`{1: 'a', True: 'b'}` is `{1: 'b'}`) while preserving insertion order. | Same clean gate and `dict` templates. | Unhashable key rejection (`{[1]: 2}`) is a separate one-side-raises gap. |
| 5 | `Filters.lean:784` (`Filters.pprint`) | No patch saved: `pprint.pformat` sorts dict keys and wraps lines at 80 columns, which conflicts with `tests/Bench.lean:170-171` (`{{ x\|pprint\|length }}` asserting `7888890`). | Python's `pprint.pformat` sorts dicts and wraps multi-element containers across lines. | Reproduced in `repro/04/cases.txt` (rows 2–3). | Maintainer decision on updating `tests/Bench.lean` and adding `pformat` layout. |
| 6 | `Format.lean:213` (`jsonDump`) | Sort numeric keys numerically (`m * 10^t < n * 10^s`) before stringifying them, and reject mixed numeric/string key sorting (`fix-2.diff`). | Python's `json.dumps(..., sort_keys=True)` compares original keys (`9 < 10`) before converting keys to JSON strings (and raises `TypeError` when comparing `int` and `str`). | Same clean gate and `tojson` templates. | Maintainer feedback. |
| 7 | `Filters.lean:434` (`wordWrap`) | Split lines into alternating whitespace and non-whitespace runs instead of `splitWs`, preserving internal multi-space runs (`textwrap.TextWrapper` with `replace_whitespace=False`) (`fix-2.diff`). | Jinja2 passes `replace_whitespace=False, drop_whitespace=True` to Python's `TextWrapper`, keeping interior spaces intact. | Same clean gate and `wordwrap` templates. | Non-positive width error handling (`wordwrap(0)`) is a one-side-raises difference. |
| 8 | `Filters.lean:125` (`wordCount`) | Use `isWordC` (`UnicodeTables.word`) instead of treating every code point `≥ 128` other than space as a word character (`fix-2.diff`). | Jinja2 counts matches of `\w+`, so Unicode punctuation like `…` and `—` separates words. | Same clean gate and `wordcount` templates. | Maintainer feedback. |
| 9 | `Filters.lean:270`, `Methods.lean:115` (`lower`/`upper` tests, `isalpha`/`isdigit`) | Not in `fix-2.diff` (table-based change only in `fix-large.diff`, which drops `renderNodes_succ`): full Unicode `Lu`/`Ll`/`Alpha`/`Nd` tables are ~80 KB, and `CONTRIBUTING.md:190` notes ASCII/Latin-1 case scope. | Python's `str.islower`, `isupper`, `isalpha`, and `isdigit` consult the Unicode character database. | Reproduced in `repro/04/cases.txt` (rows 6–7). | Maintainer decision on whether to add full Unicode category tables. |
| 10 | `Values.lean:113, 121, 129`, `Filters.lean:120` (`charUpper`, `strUpper`, `strCapitalize`, `titleList`) | Map `'µ'` to `'Μ'`, `'ÿ'` to `'Ÿ'`, and `'ß'` to `"SS"` (or `"Ss"` at word starts) (`fix-2.diff`). | All three inputs lie in Latin-1 (`U+00DF`, `U+00B5`, `U+00FF`), and Python maps them to `"SS"`/`"Ss"`, `U+039C`, and `U+0178`. | Same clean gate (`upper_eq_strUpper` still holds by `rfl`) and `upper` templates. | Maintainer feedback. |
| 11 | `Methods.lean:108` (`callMethod` `"title"`) | Uppercase after any uncased character (`'`, digits, punctuation) rather than sharing `Filters.title`'s whitespace/hyphen separator rule (`fix-2.diff`). | Python's `str.title()` capitalizes the first cased character after any uncased character (`"it's a2b" -> "It'S A2B"`), unlike Jinja2's `\|title` filter. | Same clean gate and `str.title` template. | Beyond Latin-1 cased letters (same scope as row 9). |
| 12 | `Methods.lean:24` (`splitMax`) | Return the unsplit remainder `[l]` instead of `[rstripList l]` when `maxsplit` reaches `0` with `sep = none` (`fix-2.diff`). | Python's `'a b '.split(None, 1)` strips leading whitespace before the remainder and keeps trailing whitespace in `['a', 'b ']`. | Same clean gate and `split` templates. | Maintainer feedback. |
| 13 | `Filters.lean:134, 676` (`parseIntStr`, `parseFloatStr`, `Filters.int`) | Validate single underscores between alphanumerics, map Unicode decimal digits via `UnicodeTables.digit`, reject ASCII `0x1c..0x1f`, and support bases `0` and `2..36` (`fix-2.diff`). | Python's `int(s, base)` and `float(s)` reject leading/trailing/double underscores and ASCII file/group separators, accept Unicode `Nd` digits, and handle bases `0` and `2..36`. | Same clean gate and `int-digits`, `int-base`, `int-space` templates. | Maintainer feedback. |
| 14 | `Format.lean:76..155` (`pctPad`, `pctOne`, `pctFormat`) | Support `#` alternate prefixes, sign-aware zero padding, integer/string precision, booleans in `%x`/`%X`/`%o`, ASCII-escaped `%a`, and `%c` rejection on `Markup` (`fix-2.diff`). | Matches Python's `printf`-style `%` formatting and `Markup.__mod__` rules used by Jinja2's `format` filter. | Same clean gate and `format-conv` templates. | Length modifiers (`%ld`) and `*` dynamic width remain one-side-raises differences. |
| 15 | `Format.lean:148` (`pctFormat` on `Markup`) | Escape the argument with `escapeOf` before applying `pctOne` width padding for `%s` (and escape before padding for `%r`/`%a`) (`fix-2.diff`). | `Markup('[%6s]') % '<'` converts `'<'` to `Markup('&lt;')` (length 4) before padding to width 6, yielding `'[  &lt;]'`. | Same clean gate and `23 markup width` templates. | Maintainer feedback. |
| 16 | `Filters.lean:713` (`Filters.last`) | Wrap the last character back in `Markup` when the input sequence is `Markup` (`fix-2.diff`). | Indexing/iterating a `markupsafe.Markup` string in Python yields `Markup` characters, so `('a&b'\|safe)\|last` is not double-escaped under `autoescape`. | Same clean gate and `last` templates. | Maintainer feedback. |
| 17 | `Filters.lean:826`, `Methods.lean:134` (`Filters.replace`, `str.replace`) | Keep `old` unescaped (`strOf`) when `v` is already `Markup` and `old` is `Markup` (`fix-2.diff`). | `Markup('&amp;').replace(Markup('&amp;'), '+')` searches for the literal substring `'&amp;'` without escaping `old` a second time to `'&amp;amp;'`. | Same clean gate and `replace` templates. | Maintainer feedback. |
| 18 | `Filters.lean:80` (`attrGet`) | Treat `default = some .none` as unset (`pure r`) so missing attributes still evaluate to `Undefined` (`fix-2.diff`). | In Jinja2's `make_attrgetter`, `default=None` means "no default supplied", returning `Undefined` rather than `None`. | Same clean gate and `default-none` templates. | Maintainer feedback. |
| 19 | `Values.lean:99` (`pyStrRepr`) | Not in `fix-2.diff` (table-based change only in `fix-large.diff`): escaping all non-printable Unicode code points (`\x85`, `U+2028`, etc.) requires Python's Unicode printable table (~55 KB). | Python's `repr` escapes every code point whose Unicode category is not printable (`Cc`, `Cf`, `Cs`, `Co`, `Cn`, `Zl`, `Zp`, non-ASCII `Zs`). | Reproduced in `repro/04/cases.txt` (row 1). | Maintainer decision on embedding a Unicode printable table. |
| 20 | `Runtime.lean:201` (`pyItem`) | Index `.tuple`, `.namedTuple`, `.str`, and `.markup` with `.bool b` as index `1` (`true`) or `0` (`false`), just as `.list` already does (`fix-2.diff`). | In Python `bool` subclasses `int`, so `'ab'[True]` evaluates `'ab'[1] == 'b'`. | Same clean gate and `index-bool` template. | Maintainer feedback. |
| 21 | `Filters.lean:238` (`Value.isCallable`) | Return `true` for `.undef _` in `Value.isCallable` (`fix-2.diff`). | `jinja2.runtime.Undefined` defines `__call__` (to fail on call), so `callable(undefined)` is `True` in Python. | Same clean gate and `callable` template. | Maintainer feedback. |
| 22 | `Filters.lean:259` (`applyTest` `"filter"` / `"test"`) | Extract string text via `v.text?` instead of matching only `.str s`, accepting `Markup` names as well (`fix-2.diff`). | `markupsafe.Markup` is a `str` subclass in Python, so `'odd' in env.tests` succeeds on `Markup('odd')`. | Same clean gate and `names` template. | Maintainer feedback. |
| Jinja2 (not counted) | `src/jinja2/compiler.py:1097` (`visit_Include`) | Upstream [Jinja #2108](https://github.com/pallets/jinja/issues/2108) / PR #2161 (already known before our run): emit `include ... without context` through the current frame buffer instead of `yield from`. | Inside `{% set %}`, `{% filter %}`, `{% macro %}`, and `recursive` loops, output is collected in a local buffer rather than yielded from the root generator. | Reproduced in `repro/04/cases.txt` (rows 59–61). | Upstream Jinja2 review of PR #2161. |

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 04 && sh build.sh 04
zsh repro/04/run.sh                                  # without Diffo; writes compare.txt
p/04/venv/bin/python kit/run.py p/04 100000 41 16    # the recorded run
```

`repro/04/cases.txt` has 73 templates, and `repro/04/compare.txt` shows both answers for each.
