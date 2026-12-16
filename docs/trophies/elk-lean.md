# What Diffo found in elk-lean

**Date:** 2026-12-03

## TL;DR

[elk-lean](https://github.com/openedges/elk-lean) rewrites the Eclipse Layout Kernel (ELK), a Java library that places the boxes and lines of a diagram, in Lean. Diffo ran 249 tests on the model and ELK 0.12.2, from single functions to whole layouts. It found 31 errors with separate causes. 16 of them change a layout that a user can ask for, and four of those 16 change only the last digits or the sign of zero. In two of the 31 ELK itself is wrong: labels overlap, and a spacing is lost. A third error in ELK gives `NaN` instead of coordinates. We do not count it, because elk-lean's authors had noted it for one graph. We reported these three to ELK on 2026-12-03. The other 29 are errors in the model. We reported 17 of them to elk-lean on the same day, in [elk-lean #1](https://github.com/openedges/elk-lean/issues/1), [#2](https://github.com/openedges/elk-lean/issues/2), [#3](https://github.com/openedges/elk-lean/issues/3) and [#4](https://github.com/openedges/elk-lean/issues/4). A day later the author had fixed 16 of the 17, and ELK's maintainer had confirmed the three errors in ELK. ELK fixed the `NaN` error on 2026-12-15 and the other two on 2026-12-16. We reported the remaining 12 in helper functions on 2026-12-08 in [elk-lean #5](https://github.com/openedges/elk-lean/issues/5), and the author fixed all 12 the next day. The most frequent one draws a line from a box to itself as a straight line along the border of the box. We reproduced all of them with both sides unmodified, without using Diffo.

The model is at commit `56a01f0a3fe26ab8d1b4aea8cdeb5ffd876a7a45`. ELK 0.12.2 is commit `cd287dc28adc79628ebaaee93d4e47b9e54f4622` and ran on OpenJDK 21.0.13.1 on x86. The model was made from a Rust version of ELK, and the project states that the results of ELK in Java are the reference. We do not know which errors come from the Rust version.

## Which layouts are wrong

The numbers are those that the scripts in `repro/10` print. Missing numbers are differences that we do not count. The names of examples are files in `repro/10/graphs`.

| # | What the model does | When | Example | ELK | Model |
|---|---|---|---|---|---|
| 22 | Removes the bends of a line from a box to itself if one option is set. ELK asks for two | `insideSelfLoops.yo` without `insideSelfLoops.activate` | one box | the line goes around, 164x66 | a straight line along the border of the box, 164x56 |
| 27 | Joins lines from copies of the lists that ELK reads while they change | Layer unzipping and parallel lines | `unzip` | a line ends at 172,12 | it ends at 152,12 and misses its box |
| 30 | Stores the sides of connection points in five places where ELK does not, and later uses the old ones | Interactive crossing minimisation, order of points | `interactive` and `order` | a layout; a point at height 40 | an exception; a point at height 30 |
| 29 | Takes a spacing of 0 around the connection points as not set and uses another spacing. It also takes the graph's value, where ELK reads only the box's own | `NETWORK_SIMPLEX` with flexible sizes | `flexible` | points at 70, 30, 0 | 20, 0, -10 |
| 17 | Uses 1 as the sign of 0, where Java has 0 | Lines that branch, with vertical, horizontal or empty pieces | `junctions` | the branch belongs to line `e0` | to line `e1` |
| 26 | Takes boxes of equal size in their order of insertion | `box` layout with `GROUP_MIXED` | `group` | `a` above `b` | `b` above `a` |
| 32 | Stores a link between two parts of a line on one side only | Lines with several parts, read from JSON and written back | parts `s` and `t` | `t` refers to `s` | `t` does not |
| 13 | Does not round the spacing to 32 bits | `box` layout | spacing 33.3 | height 83.29999923706055 | 83.3 |
| 28 | Releases all positions before it starts. ELK does not, and loses a spacing of 20. **ELK is wrong** | Compaction of separate parts | `components` | 74x104 | 94x104 |
| 18 | Separates rectangles that have the same right border. ELK leaves some of them on top of each other. **ELK is wrong** | Three or more labels above or below a box | `labels` | two labels overlap, 124x156 | no overlap, 124x167 |
| 16, 25, 31 | Add numbers in another order | Several layouts | `random`, `ports`, `margins` | 62.54950975679639 | 62.5495097567964 |
| 36 | Does not add 0.0 to a position | Lines placed relative to the root | root at -0.0 | 0.0 | -0.0 |

Two errors from the tables further down also change a layout, which we found when we prepared the reports:

- 24, a blank around a number. With the `box` layout, two boxes of 10x10 and the option `"spacing.nodeNode":" 50"`, ELK uses the spacing of 50 and gives 40x100. The model ignores the option and gives 65x40.
- 37, an option given twice in the text format. With `spacing.nodeNode: 5` and then `spacing.nodeNode: 50`, ELK uses 5 and gives 55x40. The model uses 50 and gives 40x100.

The authors knew of number 26 in part. A comment in `Tests/Core/Engine.lean` says that `GROUP_*` packing in the `box` layout still differs from Java. We still count it, because the list of known differences in the change log says that every deterministic difference is fixed.

Number 22 explains about 7,611 of the 8,346 different answers in 99,991 layouts with the main algorithm, `layered`. This is the place (`OrthogonalSelfLoopRouter.lean:280`):

```lean
let insideSelfLoopYo := (← getEdge lEdge).props.getD CoreOptions.INSIDE_SELF_LOOPS_YO false
...
if insideSelfLoopYo then
  modifyEdge lEdge fun x => { x with bendPoints := #[] }
```

## What is wrong in ELK itself

ELK users can run into all three with a small graph, in Java and in elkjs, the JavaScript version. All three were in ELK's code when we reported them, and we found no earlier report in ELK's issues. ELK fixed 39 on 2026-12-15, and 18 and 28 on 2026-12-16. 18 and 39 are the same kind of mistake: a sorted set treats two different things as equal when the number that it sorts by is equal, and drops one of them.

- 18, labels overlap. `RectangleStripOverlapRemover` sorts by the right border. We called it directly with random rectangles. Of 100,000 sets of three, 2,478 still overlapped, and of 100,000 sets of eight, 41,383. With a queue instead of the set none did.
- 39, `NaN`, not counted. The example is `nan`: ELK answers `NaN`x44 and the model 94x114. Component compaction is an option that moves the separate parts of a drawing closer together. It sorts by the center of rectangles, and two boxes with a straight line between them have the same center. Rounding can make them overlap by about 1e-14. One is then dropped, the parts overlap, and the algorithm waits for two parts that each have to come first. It never places them. Of 40,000 random graphs with one decimal in the sizes, 769 got `NaN`. We saw none with whole numbers. Telling equal centers apart fixes the example, but `NaN` still appears in 86 of the 40,000. The model's change log says that ELK gives `NaN` for the graph of ELK's issue 213, which uses the same option, and that the model keeps finite numbers on purpose. A documented difference does not count. We did not check whether that graph has the same cause.
- 28, the spacing is lost. Of 3,000 random graphs with three separate boxes, 326 lost it, and with eight boxes 1,355. Without compaction it was always kept. There are two causes. ELK does not release all positions after a step, although the comment on the function says so. Fixing this lowers the numbers to 91 and 917. The main cause is that ELK leaves out the spacing when it decides which parts could collide. Adding it there keeps the spacing for single boxes, but gives `NaN` for many parts with several boxes, so we know no simple fix.

The model has the main cause of 28 as well. We laid out 3,000 random graphs with whole numbers on both sides. ELK lost the spacing in 900 of them, and in 659 of these the model gave exactly the same wrong layout. Comparing the two sides cannot show such an error. We found the main cause by measuring the spacing itself.

## Which conversions and helper functions are wrong

Four errors are in the conversion between ELK's text format, JSON and the graph. These functions are behind the command `elk convert`.

| # | What | Example | ELK | Model |
|---|---|---|---|---|
| 33 | Short names of options | `layering.layerId` | `layering.layerId` | `elk.alg.layered.layering.layerId`, which ELK does not know |
| 34 | Whole decimal numbers in options | 2.0 | `"2.0"` | `"2"` |
| 35 | A label without a text | label of width 3 | `{"width":3.0}` | `{"text":"","width":3.0}` |
| 37 | An option given twice | `aspectRatio: 1 aspectRatio: 2` | 1.0 | 2.0 |

The project has a test for number 37, and the test expects the model's answer. ELK's own answer may not be intended either. Loading the text gives no error, but ELK has a separate check, which we did not run, that reports "Property is already assigned".

The other 13 are in helper functions and the reading of options. We found no layout that changes because of 2, 4, 7, 8, 9 or 12, and the model itself does not use `toRadians`, the functions of 5 or the bound of 23.

| # | Function | Example | ELK or Java | Model |
|---|---|---|---|---|
| 1 | `toRadians`, `toDegrees` | `toRadians(33)` | 0.5759586531581288 | 0.5759586531581287 |
| 2 | `powd`, `powf` with the exponent -2147483648 | base 0 | 1.0 | infinity |
| 4 | `fuzzyEquals`, `fuzzyCompare` with infinity and NaN | infinity, infinity, 1 | equal | not equal |
| 5 | `ElkPadding.parse`, `ElkMargin.parse` | `]left=.5` | left 0 | left 0.5 |
| 7 | `ElkRectangle.equals` | 0.0 and -0.0 | not equal | equal |
| 8 | Open splines through points | two points | 0.0 | -0.0 |
| 9 | Text of the smallest numbers | `Double.MIN_VALUE` | `4.9E-324` | `5.0E-324` |
| 10 | `trim` | a text with control characters | removes them | keeps them |
| 12 | `toSafePathName` | some Unicode characters | `a-b` | `a_b` |
| 14 | `containingGraph` of a connection point | a point of a box | the graph | the box |
| 15 | `allIncidentEdges` | a box with a point | 2 lines | 3 lines |
| 23 | Lower bound of `deflectionDampening` | 0 | not allowed | allowed |
| 24 | Reading the text of an option | `" 1"` | 1.0 | no value |

No theorem mentions any of these functions. The project's tests run most of them, but not with the inputs that differ.

We had predicted number 2 before the run. We did not record which of the others we suspected while we wrote the drivers, so we cannot say how many only the run would have found.

## Where the reports stand

| # | Error | Issue | Reported | Status |
|---|---|---|---|---|
| 39 | `NaN` after component compaction | [ELK #1249](https://github.com/eclipse-elk/elk/issues/1249) | 2026-12-03 | Fixed in [`01bff50`](https://github.com/eclipse-elk/elk/commit/01bff501159b00654df47b39825f19464d29f515), merged in [ELK pull request #1253](https://github.com/eclipse-elk/elk/pull/1253) on 2026-12-15 |
| 18 | Overlapping labels | [ELK #1250](https://github.com/eclipse-elk/elk/issues/1250) | 2026-12-03 | Fixed in [`6949e70`](https://github.com/eclipse-elk/elk/commit/6949e704e37c770ea3c08a9769451562286bf88b), merged in [ELK pull request #1254](https://github.com/eclipse-elk/elk/pull/1254) on 2026-12-16 |
| 28 | Spacing lost by component compaction | [ELK #1251](https://github.com/eclipse-elk/elk/issues/1251) | 2026-12-03 | Fixed in [`936b18b`](https://github.com/eclipse-elk/elk/commit/936b18b30c7d2aefc94a44d4ded35f485bdb222f), merged in [ELK pull request #1255](https://github.com/eclipse-elk/elk/pull/1255) on 2026-12-16 |
| 22 | Lines from a box to itself lose their bends | [elk-lean #1](https://github.com/openedges/elk-lean/issues/1) | 2026-12-03 | Fixed in [`a96fd19`](https://github.com/openedges/elk-lean/commit/a96fd199be09b28243dba853dd97b82694039d84) |
| 27, 29, 30 | Joining of lines, spacing of connection points, stored sides | [elk-lean #2](https://github.com/openedges/elk-lean/issues/2) | 2026-12-03 | Fixed in [`72d8684`](https://github.com/openedges/elk-lean/commit/72d8684099d9060e154f1f986b0b39ad2fe92073) |
| 13, 16, 17, 24, 25, 26, 31 | Other layouts | [elk-lean #3](https://github.com/openedges/elk-lean/issues/3) | 2026-12-03 | Fixed in [`809c71b`](https://github.com/openedges/elk-lean/commit/809c71ba18d9ba758654fd091da71a1db505f17d) |
| 32 to 37 | JSON and text format | [elk-lean #4](https://github.com/openedges/elk-lean/issues/4) | 2026-12-03 | Fixed in [`b993858`](https://github.com/openedges/elk-lean/commit/b99385865a0ca34bf84ad95176d437f6a2113cb5), except labels without a text |
| 1, 2, 4, 5, 7, 8, 9, 10, 12, 14, 15, 23 | Helper functions | [elk-lean #5](https://github.com/openedges/elk-lean/issues/5) | 2026-12-08 | Fixed in [`36744e6`](https://github.com/openedges/elk-lean/commit/36744e67aea6330845a652ebccd4863f20119c79) |

On 2026-12-04 the author of elk-lean thanked us for the four issues, fixed them on the default branch and closed them. We built `Model.lean` with elk-lean at `0cfcf45788c853916b2eaf9ce02212698fc408f6` and compared its answers with the saved ones of ELK in `original.out`. The examples of 16 of the 17 reported errors now agree with ELK. We did not repeat the Diffo runs on the fixed version. These differences are left:

- 35, a label without a text. The author leaves it as it is for now, because the model stores the text of a label as a `String`, which cannot be missing.
- Two remainders that our issues mention. With long names, 33 still writes `org.eclipse.elk.alg.layered.layering.layerId`, where ELK has no `alg`. And 24 still accepts the text `nan`.

On the same day a maintainer of ELK labelled the three ELK issues as bugs, planned them for release 0.12.3 and opened a pull request for each: [#1253](https://github.com/eclipse-elk/elk/pull/1253) for 39, [#1254](https://github.com/eclipse-elk/elk/pull/1254) for 18 and [#1255](https://github.com/eclipse-elk/elk/pull/1255) for 28. #1253 was merged on 2026-12-15 and closed #1249; #1254 and #1255 were merged on 2026-12-16 and closed #1250 and #1251. We checked all three pull requests against our harnesses and the 177 standalone JUnit tests of `alg.common` and `alg.layered` (plus the new regression tests in the pull requests): all pass, and on our random graph suites #1253 reduces `NaN`/infinite layouts from 1,095 to 0 of 120,000, #1254 reduces label overlaps from 119,114 to 0, and #1255 reduces lost component spacings from 4,704 to 0 of 21,000. We have not compared the model with ELK at `6949e70`. Now that #1254 and #1255 are merged, elk-lean will differ from ELK wherever it copies the old behavior.

The three ELK issues also suggest a full fix for 18 (`labels.diff`) and partial ones for 39 (`nan.diff`) and 28 (`locks.diff`). With each of them 177 of ELK's own tests still pass. These are the tests of the two changed modules that run without ELK's test framework. 84 test files need the framework, and we did not run them.

We also tested each saved `elk-lean` patch alone from a clean checkout of `56a01f0a` (where all 17,784 checks of `lake test` pass): `fix-1.diff` passes 17,784/17,784, `fix-2.diff` passes 17,782 with 2 failing tests that checked the old cached port sides (30), `fix-3.diff` passes 17,781 with 3 stored `box` fixture files (`box_GROUP_MIXED_false`, `box_GROUP_MIXED_true`, `boxgroup`) that recorded the old tie order (26), `fix-4.diff` passes 17,767 with 10 failing tests that expected the old option names, numbers, and repeated options (33, 34, 37), and `fix-helpers.diff` passes 17,784/17,784. On the maintainer's `0cfcf45`, which updates those tests and adds regression cases, 17,822 pass and 0 fail.

We have no change for 1, 2, 4, 5, 7, 8, 9, 10, 12, 23 and 35.

On 2026-12-14 a reviewer commented on both pull requests and requested changes on #1255. The author answered each comment and pushed `bf699af` to #1254 and `457496f7` to #1255. Both commits change comments, the name of one helper and the tests only. The reviewer approved both pull requests on 2026-12-16, and they were merged to `master` on the same day as `936b18b` (#1255) and `6949e70` (#1254).

## How to fix

| # | Place | Change | Why it agrees with the original | What was tested | What is missing |
|---|---|---|---|---|---|
| 18 (ELK) | `RectangleStripOverlapRemover.java` (`alg.common`) | Replace `SortedSet<RectangleNode>` with `PriorityQueue<RectangleNode>` so rectangles sharing a right border are not dropped (`labels.diff`; maintainer [PR #1254](https://github.com/eclipse-elk/elk/pull/1254), merged to `master` as `6949e70`). | `TreeSet` treats distinct rectangles with `compare == 0` as duplicates and discards them before overlap removal. | 177 standalone JUnit tests of `alg.common`/`alg.layered` and `Lab.java` (119,114 → 0 overlaps) on both `labels.diff` and PR #1254. | 84 test files needing ELK's SWT/Xtext test framework were not run. |
| 28 (ELK) | `OneDimensionalComponentsCompaction.java` / `OneDimensionalCompactor.java` (`alg.layered`) | Maintainer [PR #1255](https://github.com/eclipse-elk/elk/pull/1255), merged to `master` as `936b18b`, checks `hasRequiredSpacing(hulls)` and rolls back an axis compaction when component spacing drops below `spacing` (our partial `locks.diff` only unlocked `CGroup.reposition`). | Separate components without an axis-aligned visibility edge otherwise move closer than the configured component spacing. | 177 standalone JUnit tests and `Comp.java` across 21,000 random graphs (`locks.diff`: 4,704 → 2,882; PR #1255: 4,704 → 0). | 84 framework test files not run. |
| 39 (ELK, not counted) | `ScanlineConstraintCalculator.java`, `LongestPathCompaction.java`, `ComponentsCompactor.java` (`alg.layered`) | Maintainer [PR #1253](https://github.com/eclipse-elk/elk/pull/1253), merged to `master` as `01bff50`, breaks equal-center `TreeSet` ties by node id and catches `CyclicConstraintsException` to retain finite uncompacted positions (our partial `nan.diff` only broke ties). | Rounding overlaps and dropped scanline nodes can create constraint cycles whose unresolved positions remain `NaN`. | 179 standalone JUnit tests (including `Issue1249Test`) and `Nan.java` across 120,000 random graphs (`nan.diff`: 1,095 → 115; PR #1253: 1,095 → 0). | 84 framework test files not run. |
| 22 | `OrthogonalSelfLoopRouter.lean:280` | Remove the branch that clears `bendPoints` whenever `insideSelfLoops.yo` is set without `insideSelfLoops.activate` (`fix-1.diff`; upstream [`a96fd19`](https://github.com/openedges/elk-lean/commit/a96fd199be09b28243dba853dd97b82694039d84)). | Java ELK routes inside self-loops only when `insideSelfLoops.activate` is also enabled on the node. | Clean `lake build`, `lake test` (`fix-1.diff`: 17,784/17,784; `0cfcf45`: 17,822/17,822), and `repro/10/run.sh`. | Nothing (merged upstream). |
| 27 | `LongEdgeJoiner.lean` | Iterate edge lists live as dummy nodes are spliced out rather than over pre-copied snapshots (`fix-2.diff`; upstream [`72d8684`](https://github.com/openedges/elk-lean/commit/72d8684099d9060e154f1f986b0b39ad2fe92073)). | Java ELK mutates and reads the port edge lists in place while joining long edges. | Clean `lake build`, `lake test` (`fix-2.diff`: 17,782/17,784; `0cfcf45`: 17,822/17,822), and `unzip` graph in `repro/10`. | Nothing (merged upstream). |
| 29 | `NetworkSimplexPlacer.lean` | Read `spacing.portsSurrounding` from the node itself without falling back when it is `0` or inheriting from the parent graph (`fix-2.diff`; upstream [`72d8684`](https://github.com/openedges/elk-lean/commit/72d8684099d9060e154f1f986b0b39ad2fe92073)). | Java ELK checks `node.hasProperty(PORTS_SURROUNDING)` on the node alone and honors an explicit `0` margin. | Same as row 27, plus `flexible` graph in `repro/10`. | Nothing (merged upstream). |
| 30 | `PortPlacement.lean`, `NorthSouthPortPreprocessor.lean`, `SortByInputModelProcessor.lean`, `AbstractBarycenterPortDistributor.lean` | Stop caching port sides in internal properties where Java ELK recomputes or leaves them unset (`fix-2.diff`; upstream [`72d8684`](https://github.com/openedges/elk-lean/commit/72d8684099d9060e154f1f986b0b39ad2fe92073)). | Java ELK does not persist stale port sides across those five intermediate processors. | Same as row 27, plus `interactive` and `order` graphs in `repro/10`. | Nothing (merged upstream). |
| 13 | `BoxLayoutProvider.lean` | Round `spacing.nodeNode` through 32-bit float where Java casts via `float` (`fix-3.diff`; upstream [`809c71b`](https://github.com/openedges/elk-lean/commit/809c71ba18d9ba758654fd091da71a1db505f17d)). | Java ELK's `BoxLayoutProvider` stores that spacing in a `float` intermediate before accumulating `double` coordinates. | Clean `lake build`, `lake test` (`fix-3.diff`: 17,781/17,784; `0cfcf45`: 17,822/17,822), and `repro/10`. | Nothing (merged upstream). |
| 16, 25, 31 | `RandomLayoutProvider.lean`, `CalculateGraphSize.lean`, `FinalSplineBendpointsCalculator.lean`, `ComponentsCompactor.lean`, `Spore/ElkGraphImporter.lean` | Match Java's left-to-right floating-point addition order (`fix-3.diff`; upstream [`809c71b`](https://github.com/openedges/elk-lean/commit/809c71ba18d9ba758654fd091da71a1db505f17d)). | IEEE 754 addition is non-associative, so parenthesizing sums in Java's evaluation order matches the last bit. | Same as row 13, plus `random`, `ports`, and `margins` graphs. | Nothing (merged upstream). |
| 17 | `ElkUtil.lean` (`determineJunctionPoints`) | Return `0.0` instead of `1.0` for `Math.signum(0.0)` (`fix-3.diff`; upstream [`809c71b`](https://github.com/openedges/elk-lean/commit/809c71ba18d9ba758654fd091da71a1db505f17d)). | Java's `Math.signum(0.0)` is `0.0`, which decides whether collinear segments generate a junction point. | Same as row 13, plus `junctions` graph. | Nothing (merged upstream). |
| 24 | `LayoutOptionData.lean` (`parseValue` for doubles) | Trim surrounding ASCII whitespace before parsing double option strings (`fix-3.diff`; upstream [`809c71b`](https://github.com/openedges/elk-lean/commit/809c71ba18d9ba758654fd091da71a1db505f17d), which also rejects lowercase `"nan"`). | Java's `Double.parseDouble` trims ASCII `<= U+0020` and accepts only exact `"NaN"`. | Same as row 13 (`"nan"` remains accepted in our `fix-3.diff` and is rejected in upstream `809c71b`). | Nothing in upstream `0cfcf45`. |
| 26 | `BoxLayoutProvider.lean` (`GROUP_MIXED`) | Order equal-area boxes with Java's `PriorityQueue` binary-heap sift order instead of stable insertion order (`fix-3.diff`; upstream [`809c71b`](https://github.com/openedges/elk-lean/commit/809c71ba18d9ba758654fd091da71a1db505f17d)). | Java's `PriorityQueue` breaks ties according to heap array sifting rather than FIFO order. | Same as row 13, plus `group` graph and the three `box` fixtures. | Nothing (merged upstream). |
| 32 | `Json/Importer.lean` | Populate the reverse `incomingSections` link when importing multi-section edges from JSON (`fix-4.diff`; upstream [`b993858`](https://github.com/openedges/elk-lean/commit/b99385865a0ca34bf84ad95176d437f6a2113cb5)). | Java ELK's `ElkGraphJson` links both `outgoingSections` and `incomingSections` on imported `ElkEdgeSection`s. | Clean `lake build`, `lake test` (`fix-4.diff`: 17,767/17,777; `0cfcf45`: 17,822/17,822), and `repro/10`. | Nothing (merged upstream). |
| 33 | `Json/Exporter.lean` | Keep short option keys as written and strip `.alg.` from long `org.eclipse.elk.*` option IDs (short keys in `fix-4.diff`; both short and long keys in upstream [`b993858`](https://github.com/openedges/elk-lean/commit/b99385865a0ca34bf84ad95176d437f6a2113cb5)). | Java ELK registers layered options under `org.eclipse.elk.layered.*` (without `.alg.`) and preserves short keys on export. | Same as row 32 (`fix-4.diff` leaves long `org.eclipse.elk.alg.*` IDs; upstream `b993858` fixes them). | Verify long option IDs in `0cfcf45` (noted in line 107). |
| 34 | `Json/Exporter.lean` | Format whole floating-point option values with `.0` (e.g. `"2.0"` instead of `"2"`) (`fix-4.diff`; upstream [`b993858`](https://github.com/openedges/elk-lean/commit/b99385865a0ca34bf84ad95176d437f6a2113cb5)). | Java's `Double.toString(2.0)` produces `"2.0"`. | Same as row 32. | Nothing (merged upstream). |
| 35 | `Json/Exporter.lean` (label without `text`) | No patch saved (also left unchanged by the author in `0cfcf45`): representing an absent `text` field requires changing `ElkLabel.text` from `String` to `Option String`. | Java ELK allows `ElkLabel.getText()` to be `null` and omits `"text"` in JSON when unset. | Reproduced in `repro/10`. | Data-model change (`Option String`) in `ElkGraph`. |
| 36 | `Json/TransferOverlay.lean` | Add `+ 0.0` when offsetting edge coordinates by a root at `-0.0` so IEEE `-0.0 + 0.0` normalizes to `0.0` (`fix-4.diff`; upstream [`b993858`](https://github.com/openedges/elk-lean/commit/b99385865a0ca34bf84ad95176d437f6a2113cb5)). | Java ELK adds the root offset `0.0` (`-0.0 + 0.0 == +0.0` in IEEE 754 round-to-nearest-even). | Same as row 32. | Nothing (merged upstream). |
| 37 | `Text/Loader.lean` | Keep the first assignment when the `.elkt` loader sees a duplicate property key (`fix-4.diff`; upstream [`b993858`](https://github.com/openedges/elk-lean/commit/b99385865a0ca34bf84ad95176d437f6a2113cb5)). | Java ELK's Xtext loader ignores subsequent assignments to an already-set property on the same element. | Same as row 32. | Nothing (merged upstream). |
| 14, 15 ([elk-lean #5](https://github.com/openedges/elk-lean/issues/5)) | `Elk/Graph/Util.lean:139, 146` (`containingGraph`, `allIncidentEdgesForShape`) | Walk one more parent from `.port p` in `containingGraph` and return `incomingEdges ++ outgoingEdges` without port edges on `.node n` in `allIncidentEdgesForShape` (`fix-helpers.diff`). | Matches `ElkGraphUtil.containingGraph(port)` (`port.getParent().getParent()`) and `allIncidentEdges(ConnectableShape)` in Java ELK. | Clean `lake build`, `lake test` (17,784/17,784), and `repro/10`. | Fixed upstream in [`36744e6`](https://github.com/openedges/elk-lean/commit/36744e67aea6330845a652ebccd4863f20119c79) ([elk-lean #5](https://github.com/openedges/elk-lean/issues/5)). |
| 1, 2, 4, 5, 7, 8, 9, 10, 12, 23 ([elk-lean #5](https://github.com/openedges/elk-lean/issues/5)) | `ElkMath.lean`, `ElkPadding.lean`, `ElkRectangle.lean`, `ElkUtil.lean`, `LayoutOptionData.lean` | No patch saved for these 10 helper differences. | Java's `Math.toRadians`, `pow` at `Integer.MIN_VALUE`, `Double.equals` on `±0.0`, `String.trim` (`<= U+0020`), Ryu `Double.toString`, and exclusive lower bound `> 0`. | Reproduced in `repro/10`. | Fixed upstream in [`36744e6`](https://github.com/openedges/elk-lean/commit/36744e67aea6330845a652ebccd4863f20119c79) ([elk-lean #5](https://github.com/openedges/elk-lean/issues/5)). |

## What we do not count as an error

- `KVector.parse` (6). For texts such as `{-21;2, ` Java answers and the model reports an error, in all 295 different answers. Only one side accepts the input. The detailed report of the run counted this one, which is why it says 32.
- Sine, cosine and logarithm. The model copies the functions that Java has on ARM processors. Our machine is an x86 one, where Java gives other last digits. The runs of whole layouts use a replacement on the Java side so that this does not hide other differences.
- `NaN` after component compaction (39), see [above](#what-is-wrong-in-elk-itself). ELK is wrong, but the model's authors had written it down.
- Documented differences, such as integers without a limit (3, 11), the order of 0.0 and -0.0 in some places (38), boxes without height, and lenient names of options.
- ELK fails. It throws for some combinations of options, and some of its results depend on memory addresses.
- Not settled. Some differences were not sorted by cause: two tests with malformed JSON, 24,783 answers of `json.export` of which we looked only at samples, 2 of `rectpacking`, and some with label placement, component compaction and comment boxes. There may be further errors among them.

## What was tested

There are tests for single functions of the mathematics and helper modules, for classes such as hulls, spanning trees and compaction, and for functions on whole graphs. Eleven tests run one layout algorithm each, through the public entry point, on random graphs with random options. Nine tests read, lay out and write JSON or ELK's text format. The graphs are small, with at most 8 boxes drawn on each level. Numbers are compared bit by bit, with all NaNs equal. The inputs are in `p/10` and its projects `more`, `json` and `text`. The shared settings apply.

| Seed | What | Tests | Inputs | Tests with differences |
|---:|---|---:|---:|---:|
| 43 | Numbers, texts, small data | 153 | 15,323,977 | 25 |
| 44 | Graphs, options, shared algorithms | 76 | 7,616,929 | 18 |
| 45 | Layout algorithms | 11 | 1,099,941 | 8 |
| 47 | JSON | 5 | 500,491 | 5 |
| 48 | Text format | 4 | 400,024 | 4 |

Together these are 24,941,362 inputs in about 35,800 process-seconds. 189 tests agree on every input. The first different answer came early in most tests: the 2nd input for `layout.layered`, the 1st for `powd`, the 25th for `BoxLayoutProvider.layout`, and the 493rd for `determineJunctionPoints`. `evidence/units.tsv` has every test.

We found number 39 after these runs, while we checked number 28 with random graphs of our own. We then made a Diffo test for it with compaction always on and one decimal in every size (`p/10/compaction`). With seed 47 it ran 20,003 inputs in 101 seconds on one process. 2,969 answers differ, and in 24 of them ELK gives `NaN` and the model does not. The first of these was the 409th input. So Diffo finds this error, but we wrote the test because we already knew of it. The run with seed 45 had also recorded it, or something like it: in 10 graphs with compaction, ELK gives `NaN` or infinity and the model stops with an error. We overlooked these among thousands of other differences, and we have not checked whether they have the same cause. The new test is not part of the totals above.

88 layouts gave no answer in time or ran out of stack. We asked again for 45 of them. Both sides fail alike, except for one where ELK does not end and the model runs out of stack.

## What the driver looks like

```java
// p/10/java/MathUnits.java
u.put("ElkMath.powd", a -> ElkMath.powd(a.d(0), a.i(1)));
```

```lean
-- p/10/Units/Math.lean
fn "ElkMath.powd" ElkMath.powd,
```

Floating-point numbers are sent as their bits. 4607182418800017408 is 1.0 and 9218868437227405312 is infinity.

```text
request:  {"op":"run","theorem":"ElkMath.powd","value":{"record":{"a0":{"int":"0"},"a1":{"int":"-2147483648"}}}}
ELK:      {"ok":{"int":"4607182418800017408"}}
Lean:     {"ok":{"int":"9218868437227405312"}}
```

## Appendix: Reproduction

```bash
cd experiments/lean-models
sh fetch.sh 10 && sh build.sh 10
sh repro/10/run.sh                             # without Diffo; writes original.out and model.out
python3 kit/run.py p/10 100000 43 12           # the recorded runs
python3 kit/run.py p/10/more 100000 44 12      # also runs the layouts, which were recorded with seed 45
python3 kit/run.py p/10/json 100000 47 5
python3 kit/run.py p/10/text 100000 48 4
python3 kit/run.py p/10/compaction 20000 47 1  # the later run for number 39
repro/10/elk/run.sh                            # the errors in ELK with and without the changes; saved as output.txt
```
