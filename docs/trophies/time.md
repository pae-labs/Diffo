# What Diffo found in bergmannjg/time

**Date:** 2026-12-03

## TL;DR

[bergmannjg/time](https://github.com/bergmannjg/time) rewrites Haskell's date and time library `time` in Lean. Diffo ran 36 of its functions and the Haskell functions on the same inputs and found four errors, all in the model. They make nine functions wrong. The most visible one is that every date before 17 November 1858 falls on a Wednesday. We reproduced all four with the unmodified model and the `time` 1.12.2 that comes with ghc 9.6.7, without using Diffo. All four were reported on 2026-12-03 as [time #2](https://github.com/bergmannjg/time/issues/2).

| # | Function | Wrong inputs | Example | Haskell | Model |
|---|---|---|---|---|---|
| 1 | `dayOfWeek`, and six functions that use it | Dates before 1858-11-17 | `dayOfWeek` of 1776-07-04 | Thursday | Wednesday |
| 2 | `fromMondayStartWeekValid`, `fromSundayStartWeekValid` | A negative day of the week | `fromSundayStartWeekValid 2005 28 (-3)` | no date | a date (day 53561) |
| 3 | `fromWeekDate` | A day of the week outside 1 to 7 | `fromWeekDate 2023 3 0` | day 59960 | day 59966 |
| 4 | `toWeekCalendar`, and two functions that use it | Dates in the years up to 0 | week of 1 January of the year -5 | week 52 of the year -6 | week -260 of the year -6 |

Days are counted from 17 November 1858, as both sides do. Line numbers refer to model commit `398905ecd3d0480782702a5e247badd8b29c295b` and start at `Time/Calendar/`.

A [second pass](#second-pass-2026-12-05) found seven more errors, all in `parse`. The most visible is that a format without a date field gives no answer. Five more turned up while we read the code and tested the fix. All twelve were reported on 2026-12-06 as [time #3](https://github.com/bergmannjg/time/issues/3), with a fix for ten of them.

## Why these answers are wrong

All four errors have to do with numbers below zero or outside a range. Three come from `Int.toNat`, which turns every negative number into 0.

```lean
-- Week.lean, dayOfWeek
toDayOfWeek <| (d.modifiedJulianDay.toNat + 3)
-- WeekDate.lean, toWeekCalendar
let j1p := firstDayOfWeekCalendar wt ws $ Nat.pred y0.toNat
```

1. `dayOfWeek` converts the day number before it adds 3. Day 0 was a Wednesday, so every earlier day becomes a Wednesday too. The same error reaches `firstDayOfWeekOnAfter`, `toWeekCalendar`, `fromWeekCalendar`, `fromWeekCalendarValid`, `fromWeekDate` and `fromWeekDateValid`.
2. `clip?` in `Clip.lean` should reject values outside a range. It converts first, so -3 becomes 0, and 0 is allowed here.
3. `fromWeekDate` passes the day of the week on without limiting it to 1 to 7. Its comment says: "Invalid week and day values will be clipped to the correct range."
4. `toWeekCalendar` looks for the start of the previous and the next year. For the year -5 it uses the years 0 and 1, so it counts weeks from the wrong place. The function also suffers from error 1. That cannot explain this answer, because a wrong weekday moves the start of a year by at most six days.

## Why the project did not notice

The project proves that conversions between dates and day numbers are right, and these agree with Haskell on every input. No theorem mentions the functions that are wrong. Its tests of them are single examples with dates in 2023.

We suspected all four errors when we read the model to write the driver. The run confirmed them and showed which functions and inputs they reach.

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 1 to 4 | All four errors | [time #2](https://github.com/bergmannjg/time/issues/2) | 2026-12-03 | Fixed in [`6fe017e`](https://github.com/bergmannjg/time/commit/6fe017e81f87cf25a97fa92dccd8dc00bedbb895). Closed as completed on 2026-12-14 |
| P1 to P12 | The errors in `parse` of the second pass | [time #3](https://github.com/bergmannjg/time/issues/3) | 2026-12-06 | Confirmed, not fixed. Closed as completed on 2026-12-14 and fixed in part in [`9b34456`](https://github.com/bergmannjg/time/commit/9b34456e58adda048a72aaaae9f521fb8b5e2b74): P1, P4 and P8 to P11 are fixed, P3, P6 and P12 in part, and P2, P5 and P7 stay |

The issue suggests a small fix for all four. With it the model, its tests and its proofs still build. We then printed the results of seven of the functions for 50,001 dates and 93,574 combinations of year, week and day, without using Diffo (`Compare.hs` and `Compare.lean`). The fixed model and Haskell give the same 143,575 lines, and the unmodified model differs on 109,890 of them.

On 2026-12-14 the author closed both issues as completed, without a comment. The fix of #2 is `6fe017e`. It makes the four changes of the issue and adds a test for each in `test/Test/Calendar.lean`. It is our fix, except that it leaves `clipToNonemptyIco?` as it is. At `9b34456`, the head of `main`, the model, its tests and its proofs build, `lake test` passes, and the model and `time` 1.12.2 give the same 143,575 lines of `Compare.hs` and `Compare.lean`.

The fix of #3 is `9b34456`. It adds a test for each of the twelve items. It fixes six of them, three in part, and leaves three in place. We ran the 29 lines of `secondpass-output.txt` on `9b34456`: the model agrees with Haskell on 18 of them, and the unmodified model on none. The nine that still differ are two of P2, two of P3, two of P5, two of P6 and one of P7.

| Item | On `9b34456` |
|---|---|
| P1 | Fixed: `""`, `"%H:%M"` and `"%Y"` now give 1 January 1970. One difference with another cause remains: `%d` or `%e` without a month gives the first of the month, and Haskell gives that day of January. We have not reported it. |
| P2 | Stays. The author's test asserts that `"%Y"` on `"999"` gives none. Haskell gives the year 999. |
| P3 | Fixed in part. `%C` with `%y`, and `%e` with a month, now agree with Haskell. `%C` alone gives the year 300 and Haskell the year 370, and the author's test asserts the year 300. `%f`, `%G` and `%g` are still dropped. |
| P4 | Fixed. |
| P5 | Stays. The author notes "exact match". |
| P6 | Fixed in part. Ten zone names are accepted: `UTC`, `GMT`, `EST`, `EDT`, `CST`, `CDT`, `MST`, `MDT`, `PST` and `PDT`. A numeric offset such as `+0100` is read but gives the zone 0, where Haskell gives 60 minutes. The military letter `A` is refused, where Haskell gives 60 minutes. The summer flag of `PDT` is false, where Haskell's is true. |
| P7 | Stays. The author notes that a space in the format matches exactly one space. |
| P8 to P11 | Fixed. |
| P12 | Fixed in part. `%p`, `%I` and `%s` are accepted. `%P`, `%l`, `%k` and a negative `%s` are still refused. |

The author gives no reason for P2, P5 and P7. So of the seven errors of #3 that we count, two are fixed and five are confirmed, not fixed: the author fixed P3 and P6 only in part, and keeps P2, P5 and P7, as the author of elk-lean keeps the label without a text.

## How to fix

Errors 1 to 4 were fixed upstream by the author in `6fe017e`, with the changes of the first four rows. For `parse`, `9b34456` makes changes like ours for P1, P4 and P8 to P11 and part of those for P3 and P6, and implements `%p`, `%I` and `%s` of P12. It leaves P2, P5 and P7 ([above](#where-the-reports-stand)). The last column says what was missing before that.

| Error | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 1 (`dayOfWeek`) | `Time/Calendar/Week.lean:34` | Compute `((d.modifiedJulianDay + 3) % 7).toNat` instead of `d.modifiedJulianDay.toNat + 3` (`fix.diff`). | Haskell's `dayOfWeek` takes `(d + 3) mod 7` on signed `Integer`, whereas `Int.toNat` maps every day before 1858-11-17 to `0`. | `lake build Time Test Verify` and `lake test` from a clean checkout, `repro/01/run.sh`, and 143,575 lines in `Compare.lean` (0 differences). | Maintainer review (`rfl` regression tests verified in `test/Test/Calendar.lean`). |
| 2 (`clip?` in week constructors) | `Time/Calendar/Clip.lean:24, 34` | Return `none` when `x < 0` in `clipToNonemptyIcc?` and `clipToNonemptyIco?` before reading `x.toNat` (`fix.diff`). | Haskell's `clipValid` rejects `x < a` on signed `Int`; converting negative `x` to `0` first wrongly accepts negative weekdays when `a = 0`. | Same clean `lake build Time Test Verify`, `lake test`, and 143,575-line comparison against GHC 9.6.7 `time-1.12.2`. | Maintainer review. |
| 3 (`fromWeekDate`) | `Time/Calendar/WeekDate.lean:77` | Clip `dw` to `1..7` with `clip 1 7 dw (by omega)` instead of passing `dw.toNat` directly (`fix.diff`). | Haskell's `fromWeekDate` clips out-of-range weekday numbers to `1..7`, as the model's own docstring promises. | Same clean build, test suite, and 143,575-line comparison. | Maintainer review. |
| 4 (`toWeekCalendar`) | `Time/Calendar/WeekDate.lean:46, 48` | Pass `y0 - 1` and `y0 + 1` to `firstDayOfWeekCalendar` instead of `Nat.pred y0.toNat` and `Nat.succ y0.toNat` (`fix.diff`). | Haskell computes the start of the previous and next years in `Integer` so years `≤ 0` do not clamp to `0` and `1`. | Same clean build, test suite, and 143,575-line comparison. | Maintainer review. |
| P1 (no month/week/ordinal field) | `Time/Format/Parse/Instances.lean:278` | Fall back to `fromGregorianValid (year cs) 1 (safeLast 1 (cs.filterMap DCMonthDay?))` when `rest` reaches `[]` (`fix-parse.diff`). | Haskell's `buildTime` for `Day` defaults to 1 January (using any parsed `%d`/`%e` day of month) when no month, ordinal day, or week is given. | `lake build Time Test Verify`, `lake test`, `SecondPass.lean`, 100,316 recorded `parse` inputs (3,389 → 9 diffs), and 100,018 `toZonedTime` inputs (0 diffs). | Maintainer feedback on [#3](https://github.com/bergmannjg/time/issues/3). |
| P2 (`%Y` digit count) | `Time/Format/Parse/Instances.lean:112` | No patch saved: changing `ZeroPadding 4` to `SpacePadding` would require backtracking in `Parsec` so adjacent numeric fields like `"%Y%m%d%H%M%S"` keep passing. | Haskell uses backtracking `ReadP` with `SpacePadding`, reading any number of year digits while still splitting `"%Y%m%d%H%M%S"`. | Reproduced in `SecondPass.lean`; accounts for all 9 remaining differences on the 100,316 `parse` inputs. | A parser change that handles unseparated `"%Y%m%d..."` tests in `test/Test/Parse.lean`. |
| P3 (`%C`, `%f`, `%G`, `%g`, `%e` dropped) | `Time/Format/Parse/Instances.lean:185, 206` | Add `makeDayComponent` branches for `.G`, `.C \| .f`, `.g`, and `.e` (`fix-parse.diff`). | Haskell records century, year-of-century, and space-padded day-of-month components for those specifiers instead of discarding them. | Same clean build, `lake test`, `SecondPass.lean`, and 100,316 recorded `parse` inputs. | For week-based `%G`/`%g`/`%f`, combining them with ISO week `%V` when calendar and week year differ is still approximated through Gregorian year components. |
| P4 (week without weekday) | `Time/Format/Parse/Instances.lean:271` | Default the missing weekday to `safeLast 4` (Thursday) instead of `safeLast 3` (`fix-parse.diff`). | Haskell's `buildTime` defaults an unspecified weekday in week formats to `4` (Thursday). | Same clean build, `lake test`, `SecondPass.lean`, and 100,316 recorded `parse` inputs. | Maintainer feedback on [#3](https://github.com/bergmannjg/time/issues/3). |
| P5 (case-sensitive literals and names) | `Time/Format/Parse/Class.lean:33`, `Instances.lean:160, 189..227` | Match format letters and locale month/weekday names case-insensitively (`fix-parse.diff`). | Haskell's `parseTimeM` uses `charCI`, `stringCI`, and case-insensitive name lookups. | Same clean build, `lake test`, `SecondPass.lean`, and 100,316 recorded `parse` inputs. | Maintainer feedback on [#3](https://github.com/bergmannjg/time/issues/3). |
| P6 (`%Z` rejected) | `Time/Specifier.lean:178`, `Instances.lean:147, 351` | Parse `'Z'` in `toSpecifier`, accept ASCII zone letters or numeric offsets, and resolve known locale zones, `"UTC"`, or military single-letter zones in `ParseTime TimeZone` (`fix-parse.diff`). | Haskell's `%Z` accepts numeric offsets, locale zone names, `"UTC"`, and military letters `A`–`Z` (except `J`). | Same clean build, `lake test`, `SecondPass.lean`, and 100,316 recorded `parse` inputs. | Arbitrary unknown multi-letter zone names that Haskell accepts with empty offset/name if `acceptTZ` varies. |
| P7 (single space in format) | `Time/Format/Parse/Class.lean:33` | Match one whitespace character followed by `ws` when a format character satisfies `c.isWhitespace` (`fix-parse.diff`). | Haskell treats whitespace in the format string as matching one or more whitespace characters in the input. | Same clean build, `lake test`, `SecondPass.lean`, and 100,316 recorded `parse` inputs. | Maintainer feedback on [#3](https://github.com/bergmannjg/time/issues/3). |
| P8 (`%y` parsed as century) | `Time/Format/Parse/Instances.lean:185` | Emit `.DCCenturyYear a` instead of `.DCCentury a` for `.y` (`fix-parse.diff`). | Haskell's `%y` sets the two-digit year within the century (`1969..2068` when no century is given), not the century itself. | Same clean build, `lake test`, and `SecondPass.lean` (not counted as a Diffo trophy because found by reading). | 1969–2068 pivot when `%y` is used without `%C` (the model's `year` defaults century to `19`). |
| P9 (`%w` 0 with `%W` and `%u` 7 with `%U`) | `Time/Format/Parse/Instances.lean:235, 276` | Map `a == 0` to `7` in `.w` and pass `d % 7` to `fromSundayStartWeekValid` (`fix-parse.diff`). | Haskell normalizes Sunday to `7` for Monday-start weeks and takes `d mod 7` (`0` for Sunday) for Sunday-start weeks. | Same clean build, `lake test`, and `SecondPass.lean` (found by reading). | Maintainer feedback on [#3](https://github.com/bergmannjg/time/issues/3). |
| P10 (`%%` consumes nothing) | `Time/Format/Parse/Class.lean:48` | Consume a literal `'%'` with `pchar '%'` in `parse3` before recursing (`fix-parse.diff`). | Haskell's `%%` matches a single `'%'` character in the input. | Same clean build, `lake test`, and `SecondPass.lean` (found while testing P1). | Maintainer feedback on [#3](https://github.com/bergmannjg/time/issues/3). |
| P11 (out-of-range field ignored) | `Time/Format/Parse/Instances.lean:248` | Sequence `pairs.mapM (makeDayComponent l ...)` instead of dropping `none` results with `List.filterMap id` (`fix-parse.diff`). | In Haskell, any specifier value outside its valid range fails the whole parse rather than dropping that field. | Same clean build, `lake test`, and `SecondPass.lean` (found while testing P1). | Maintainer feedback on [#3](https://github.com/bergmannjg/time/issues/3). |
| P12 (`%p`, `%P`, `%I`, `%l`, `%k`, `%s` missing) | `Time/Specifier.lean:178`, `Instances.lean:149` | No patch saved: implementing 12-hour clock (`%I`/`%l` + `%p`/`%P`), `%k`, and epoch seconds (`%s`) requires new `Specifier` constructors and `TimeOfDay`/`UTCTime` builder state. | Haskell supports 12-hour AM/PM specifiers, space-padded 24-hour `%k`, and Unix epoch seconds `%s` in `parseTimeM`. | Reproduced in `SecondPass.lean` (found by reading; not counted as a Diffo trophy). | Full implementation of those six specifiers. |

## What we do not count as an error

`diffDurationRollOver` differs from `time` 1.12.2 for 21,541 of 100,256 inputs and agrees with version 1.14 on all of them. The model does not name a version, so this is a difference between versions. The four errors show against 1.14 as well.

`defaultTimeLocale` is the German locale in the model (`Locale.lean:94`, `def defaultTimeLocale := deDETimeLocale`) and the US locale in Haskell. The model's own tests rely on it (`"2023-06-Sonntag"` in `test/Test/Parse.lean`), so this is a choice of the author. It is the second pass's `defaultLocale` difference.

Two numeric fields without a separator between them, such as `"%C%y"` on `"1999"`: Haskell finds the split, because its parser (`ReadP`) tries every one, and the model's parser (`Parsec`) takes as many digits as it can for the first field and gives none. This follows from the choice of parser library, so we do not count it. The run had no such input among its differences; `"%Y%m%d"` works in both, because `%Y` takes exactly four digits in the model (see P2).

## What was tested

Each test calls one function once with fresh arguments. Days range over about 20,000 years, with extra weight on the ends of months and years, leap days, year 0 and day 0. Years range from -10,000 to 10,000. Months, weeks and days of the week include invalid values, because the functions promise to reject or limit them. `units.py` has the exact ranges, and the shared settings apply.

The recorded run used seed 31: 3,608,247 inputs in 962 process-seconds, about 27 for each function. 26 functions agree on every input.

| Function | Inputs | Wrong | First wrong input | Errors |
|---|---:|---:|---:|---|
| `dayOfWeek` | 100,016 | 40,443 | 1st | 1 |
| `firstDayOfWeekOnAfter` | 100,064 | 40,457 | 1st | 1 |
| `toWeekCalendar` | 100,128 | 45,171 | 1st | 1, 4 |
| `fromWeekCalendar` | 100,398 | 69,719 | 1st | 1 |
| `fromWeekCalendarValid` | 100,398 | 25,217 | 12th | 1, 4 |
| `fromWeekDate` | 100,374 | 91,300 | 1st | 1, 3 |
| `fromWeekDateValid` | 100,374 | 5,076 | 50th | 1, 4 |
| `fromMondayStartWeekValid` | 100,374 | 10,844 | 27th | 2 |
| `fromSundayStartWeekValid` | 100,374 | 53,656 | 8th | 2 |

With errors 1 and 4 fixed in a copy of the model, the last differences in the functions that they share are gone.

## What the driver looks like

There is one entry for each function on each side. These are the entries for `dayOfWeek`:

```haskell
-- p/01/Original.hs
("dayOfWeek", \[d] -> wd (dayOfWeek (day d)))
```

```lean
-- p/01/Driver.lean
fn "dayOfWeek" DayOfWeek.dayOfWeek,
```

This is the exchange for 16 November 1858, which is day -1. Haskell answers 2 for Tuesday and the model 3 for Wednesday.

```text
request:  {"op":"run","theorem":"dayOfWeek","value":{"record":{"a0":{"int":"-1"}}}}
Haskell:  {"ok":{"int":"2"}}
Lean:     {"ok":{"int":"3"}}
```

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 01 && sh build.sh 01
sh repro/01/run.sh                      # without Diffo; saved as repro/01/output.txt
python3 kit/run.py p/01 100000 31 16    # the recorded run
```

## Second pass (2026-12-05)

A second pass tested the 26 pairs that the pairing review found missing from the first-pass driver, in new units with the new seed 53 (never 31). Thirteen of the pairs got tests, in ten units that went into `Driver.lean` and `Original.hs`; every unit ran with 100,000 random inputs on top of the boundary samples, except `calendarConstants` (four inputs in all) and the two locale units (one input each). Rows are in `units-secondpass.tsv`.

| Unit | Pairs covered | Inputs | Differences |
|---|---|---:|---:|
| `calendarConstants` | `calendarDay`, `calendarWeek`, `calendarMonth`, `calendarYear` | 8 | 0 |
| `fromGregorian` | `fromGregorian` (valid fields) | 100,242 | 0 |
| `gregorianAddDays` | `Days.addDays` through the calendar date | 100,334 | 0 |
| `dateToOrdinalDate` | `OrdinalDate.toOrdinalDate` from a Gregorian record | 100,242 | 0 |
| `ordinalAddDays` | `Days.addDays` through the ordinal date | 100,265 | 0 |
| `monthAndDayToDayOfYear` | `MonthDay.monthAndDayToDayOfYear` (the model's `dy'`) | 100,053 | 0 |
| `enUSLocale` | `enUSTimeLocale` against `defaultTimeLocale` | 2 | 0 |
| `defaultLocale` | `defaultTimeLocale` on both sides | 2 | 2 |
| `parse` | `parseTimeM`, result `ZonedTime`, no whitespace accepted | 100,316 | 3,389 |
| `toZonedTime` | `parseTimeM` with the fixed ISO format | 100,018 | 0 |

Left out, with the reason: nine pairs whose original functions the released `time` package does not let a harness call — `Data.Time.Format.Parse.Class`, a module the package does not expose, exports `parseSpecifiers`, `timeSubstituteTimeSpecifier` and `timeParseTimeSpecifier`, and `Data.Time.Format.Parse.Instances` exports nothing — so the recorded kind of harness cannot call `parseSpecifiers`, `allowEmptyParser`, `parsePaddedDigits`, `makeDayComponent`, `makeDayComponents`, `safeLast` or `readTzOffset` on the original side, and `parse` plus `toZonedTime` reach them only from inside. Four pairs read the host clock or timezone (`clock_gettime`, `getSystemTime`, `getTimeZone`, `getZonedTime`); the test machine has no clock control (no libfaketime), so that state cannot be built from plain data.

### Errors in `parse`

All 3,389 differences of `parse` have a cause in the model. We traced every one, reproduced each cause without Diffo with the unmodified model at `398905e` and `time` 1.12.2 from ghc 9.6.7, and tested a fix. The examples are in `SecondPass.hs` and `SecondPass.lean`; `secondpass.sh` prints both answers, saved in `secondpass-output.txt`. The model calls `Time.parse` with `enUSTimeLocale`, its copy of Haskell's `defaultTimeLocale`. Days are counted from 17 November 1858. Line numbers refer to `Time/Format/Parse/Instances.lean` unless another file is named.

Diffo found P1 to P7: each is the cause of at least one difference of the run. An input can have more than one cause, so the counts overlap. "First" is the number of the first input of the run that shows the cause.

| # | Error | Example | Haskell | Model | Inputs | First | Cause |
|---|---|---|---|---|---:|---:|---|
| P1 | A format without a month, a day of the year or a week gives no answer | `""` on `""`; `"%H:%M"` on `"10:30"` | 1970-01-01; with 10:30 | none | 3,387 | 13 | `rest` ends with `\| _, [] => none` (278). Haskell falls back to 1 January |
| P2 | `%Y` takes exactly four digits | `"%Y"` on `"999"`; `"%Y-%m-%d"` on `"12023-01-01"` | the year 999; the year 12023 | none | 9 | 26,357 | `ZeroPadding 4` (112). Haskell uses `SpacePadding`, which takes any number of digits |
| P3 | `%C`, `%f` and `%g` are read and then dropped. By reading the code: `%G` and `%e` too | `"%C"` on `"3"`; `"%Y %m %e"` on `"2023 02 12"` | the year 370; 2023-02-12 | none; 2023-02-01 | 6 | 9,343 | `makeDayComponent` has no case for them and ends with `\| _ => return []` (240) |
| P4 | A week without a day of the week gives its Wednesday, not its Thursday | `"%W"` on `"22"`; `"%U"` on `"22"` | day 40741 | day 40740 | 2 | 13,729 | `safeLast 3` (271). Haskell uses `safeLast 4` |
| P5 | Letters in the format must match in case. By reading the code: month and weekday names too | `"%Y-%m-%dT%H"` on `"2023-02-12t10"`; `"%B"` on `"JANUARY"` | 2023-02-12 10:00; 1970-01-01 | none | 32 | 72 | `pchar c` (`Class.lean:33`), `pstring` (160) and `==` on names (189, 193, 221, 227). Haskell ignores case (`charCI`, `stringCI`, `toUpper`) |
| P6 | `%Z` is not accepted | `"%Z"` on `"+0100"`, `"EST"`, `"A"` | offset 60, -300, 60 minutes | none | 2 | 17,798 | `toSpecifier` has no `'Z'` (`Specifier.lean:178`), and the zone is built from `%z` only (351) |
| P7 | A space in the format matches exactly one space | `"%Y %m %d"` on `"2023  02 12"` | 2023-02-12 | none | 7 | 19,215 | `pchar c` (`Class.lean:33`). Haskell takes any run of white space there |

We found P8 to P12 while reading the code and testing the fix, not with Diffo, so we do not count them as Diffo's. Each was reproduced in the same way.

| # | Error | Example | Haskell | Model | Cause |
|---|---|---|---|---|---|
| P8 | `%y` is read as the century | `"%D"` (`%m/%d/%y`) on `"01/02/99"` | 1999-01-02 | 9970-01-02 | `.y` gives `DCCentury` (185 to 187). Haskell gives `DCCenturyYear` |
| P9 | Sunday as `%w` 0 with `%W`, and as `%u` 7 with `%U`, gives no answer | `"%W %w %Y"` on `"22 0 2023"`; `"%U %u %Y"` on `"22 7 2023"` | 2023-06-04; 2023-05-28 | none | `%w` keeps 0 (232 to 235) and `SundayWeek` gets 7 (276). Haskell turns 0 into 7 and takes the day modulo 7 for `%U` |
| P10 | `%%` matches no character | `"%Y%%%m"` on `"2023%02"`; `"%Y-%m-%d%%"` on `"2023-02-12"` | 2023-02-01; none | none; 2023-02-12 | `parse3` skips `%` without reading it (`Class.lean:48`) |
| P11 | A field out of range is dropped instead of refusing the text | `"%Y-%m-%d"` on `"2023-02-45"`; `"%m %j %Y"` on `"13 032 2023"` | none | 2023-02-01 | `filterMap id` (248) drops the fields that `makeDayComponent` refuses. Haskell refuses the whole text |
| P12 | `%p`, `%P`, `%I`, `%l`, `%k` and `%s` are not accepted | `"%Y-%m-%d %I %p"` on `"2023-02-12 10 PM"`; `"%s"` on `"0"` | 2023-02-12 22:00; 1970-01-01 | none | `toSpecifier` (`Specifier.lean`) has none of them, and `timeParseTimeSpecifier` fails for the first five (149) |

In the run, P1 hid P10 and P11. The inputs that show them, such as `"%%"` on `""` and `"%m"` on `"83"`, have no date field left, so the unmodified model gave none, as Haskell did. They showed when we ran a model with P1 fixed on the run's inputs.

`fix-parse.diff` fixes P1 and P3 to P11. With it the model, its tests (`lake test`) and its proofs still build. On the 100,316 inputs of the run, compared with the original's recorded answers without Diffo by `parse-fix-check.sh`, the unmodified model differs on 3,389, as Diffo reported, and the fixed model on 9. These nine are P2. Its direct fix, `SpacePadding` for `%Y`, makes a test of the model fail (`"%Y%m%d%H%M%S"`), because the model's parser does not go back to try a shorter year; P2 and P12 have no fix yet. The fixed model also agrees with the original on all 100,018 inputs of `toZonedTime`.

The `parse` unit sends a format of up to 12 characters from `%-_0E CcfYGygBbmdVUWuaAwjHMSqQZ` and a text of up to 18 characters from `0123456789:AaBbJFMNDT+- .Z` (`units.py`), and both sides answer with the parsed `ZonedTime` or none. It ran for 15.8 seconds on one process with seed 53, after 316 boundary samples. The driver lines are:

```haskell
-- p/01/Original.hs
("parse", \[f, t] -> opt zonedW (parseTimeM False defaultTimeLocale (toStr f) (toStr t)))
```

```lean
-- p/01/Driver.lean
fn "parse" (fun (f t : String) => optZoned (Time.parse (α := Time.ZonedTime) Time.TimeLocale.enUSTimeLocale f t)),
```

This is the exchange for P4. Both sides answer the zone, the day and the time of day; only the day differs:

```text
request:  {"op":"run","theorem":"parse","value":{"record":{"a0":{"str":"%W"},"a1":{"str":"22"}}}}
Haskell:  {"ok":{"tuple":[{"list":[{"int":"0"},{"bool":false},{"str":""},{"int":"40741"},{"int":"0"},{"int":"0"},{"int":"0"}]}]}}
Lean:     {"ok":{"tuple":[{"list":[{"int":"0"},{"bool":false},{"str":""},{"int":"40740"},{"int":"0"},{"int":"0"},{"int":"0"}]}]}}
```
