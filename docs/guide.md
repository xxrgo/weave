# Investigate a change

[Weave](../README.md) · [Scans](#during-an-ordinary-request) · [Workbench](#compare-and-inspect) · [Project map](#understand-the-whole-project) · [Languages](#language-packs) · [Examples](#try-the-work-removal-example)

Run `weave` from your project root or pass `--root` to select a checkout. Use `--stateless` to ignore any index or saved notes. For a first scan, try the [parcel example](../README.md#quick-start).

The PowerShell examples use `$weave` for the path to your [verified binary](../README.md#get-the-cli). In an extracted Windows bundle, set `$weave = (Resolve-Path .\weave.exe).Path`. In a source build, set `$weave = (Resolve-Path .\target\release\weave.exe).Path`. Run commands that use `examples/parcels` from the bundle or source root.

## During an ordinary request

### Which work can change hands?

A draft might already contain a destination that someone wants to preview. The planning step also decides whether the shipment can leave. Even when those operations never call each other, Weave can [connect the fields they use](architecture.md#when-a-different-reader-depends-on-the-same-work). Keep the displayed destination fixed and try an item that must block release. That test can distinguish an immediate preview from a shortcut that loses validation.

The existing agent chooses the outcome and scope. A request such as “optimize my game” can start with `weave scan --metric time`. The command accepts no prompt. If the agent already knows the relevant files or symbol, it can start there. A contract, editor selection, trace, source search and test location all use the same interface.

```powershell
& $weave scan
& $weave scan --metric time --path src --path runtime
& $weave scan --metric memory --anchor 'src/catalog.py#load_pages'
& $weave scan --root examples/parcels --anchor 'checkout.py:10-13'
```

Choose real project-relative paths. A repeated `--path` sets the entry areas for one comparison. A supported call path may leave the area with every hop cited. Use `--anchor` instead for a single operation or source range. `--metric` accepts `time`, `throughput` or `memory` and is optional. Use `--limit` for one to five findings. A structural lead can identify where to measure without proving the cost.

If a range crosses definitions, look for `narrow` links and choose the operation to inspect. Weave leaves that range unresolved. A [comparison of two callers](architecture.md#processing-order-and-request-order) can reveal why the order a reader needs differs from the order its caller requested. Try a later key, an earlier one and the later key again.

### Read a suggested experiment

An empty finding list can still include one experiment. For example, a new export needs to preserve the difference between a missing value and a blank label. The [runnable example](../tools/check_discovery.py) starts with a plain `weave scan`.

```text
Experiment · outcome  display passes the result of caption to decorate. Which inputs could become indistinguishable?
  Verify card.py:3 caption · card.py:1 caption · card.py:3 decorate · card.py:2 decorate
  Check   Vary one detail that matters. Compare values before caption and at decorate. If the distinction is lost, test branching earlier and preserve required effects.
```

The example tries both inputs. Exporting the label loses the distinction. Changing the shared conversion breaks the existing display. Exporting the original value preserves both results. Skip a suggested experiment if it cannot change your decision or verification. The agent chooses the outcome and checks the result independently.

**Check who else depends on the work.** In the same script, one caller reads a count and another exports the rows. Removing the rows passes the count test and breaks export. For the same immutable input, producing both results once halves the number of conversions in the example. A shortcut that skips conversion altogether misses invalid input.

**Look for an earlier result.** The example also compares a preview showing `size` and a sender that reserves `octets`. Both use the same calculation. Can the sender supply the preview count before building the text? Try a multibyte character and an invalid byte. Two matching answers can still use the wrong units or hide a decoding error. A [source comparison](architecture.md#comparing-representations) can also point to a read before a conversion or a later copy that gets more expensive after reusing storage.

**Check who needs the data later.** A reader may save an offset and copy bytes so another operation can check them or return an owned value. Can those callers use ranges in the original input? Repeat the check after refilling the input buffer. Measure how long the input must stay alive, including the case where the caller keeps only a few bytes.

### Trace a caller or a measurement

Weave uses local syntax trees and bounded comparisons. No language server is required. If a test, trace or profiler already shows what ran, pipe one [workload observation](architecture.md#following-a-workload) to `weave scan --stateless --observe`. A miss can point to another caller or method. A hit can lead to a test of the work a shortcut would discard. Use the same input with `weave what-if --scan --stateless --observe --replace file --with proposal` to check whether a path remains. Measure the changed program independently.

Continue with `weave scan --anchor "file#symbol"` using a relevant caller, callee, test or recorded constraint. An `alternative` points to an existing implementation. A `continue` link shows two calls leading to another entry. Shared helpers, loop calls and verification examples may appear as navigation even when no change is suggested.

Inspect the strongest objection before writing a patch. For example, a map that keeps the last duplicate cannot safely replace a search returning the first. Compare proposals with `weave what-if --scan` on the same scope. A changed evidence ID can mean the code simply moved. The proposal review carries the earlier check and any linked obligations. If an experiment disappears or changes, the optional `replay_experiment` reminder points back to the original check, even with zero findings. Run the relevant checks independently. See `weave guide checks` for [worked examples and optional commands](decisions.md).

### Check what the scan covered

Partial coverage describes the checkout. An intact entry can still be usable inside a partially parsed file. The short report identifies a next check when a route stops. For exact locations, `coverage.scope.stops` records unresolved calls and `coverage.scope.gaps` records missing syntax coverage. `coverage.excluded` gives counts by reason without naming rejected inputs. An empty answer never establishes that the work is optimal.

The optional `ask` compatibility command supports text search, diagnostic matching, exact record IDs and branch comparisons. Its word matching can miss a request. Use `scan` for a structured investigation. Agent skills can work without the optional prompt hook.

Use the short answer during the first investigation. It includes the finding ID, locations and any objection and check. Use `--json` for full evidence, fingerprints and recorded relationships.

Use repository-relative paths. Accepted references include `file#symbol`, `file:symbol`, `file#Owner::method`, `file:line`, `file:line-line`, `file#Lstart-Lend` and `file:line:column`. A column selects its line. A missing qualified name cannot redirect the investigation to another operation. Weave can follow a failing assertion or trace a candidate up to two calls past an entry point. Check the inferred bindings before relying on them.

## Continuing an investigation

- A question with no direct solution can surface a loop, materialization, guard or timing boundary worth measuring. A missing baseline stays outside the findings. An empty answer never blocks the task.
- Prepared projects can compare relevant local Git branch tips. Force this in a one-shot query with `--branches` or disable it with `--no-branches`. Weave neither fetches nor changes the checkout.

For repeated checks after setup, run `weave ask 'Simplify book_shipping' --root examples/parcels --serve` and reload the printed URL after each edit. A prepared view can keep one source snapshot in memory. Every reload still checks the live files, local exclusions and applicable branch evidence. A new process automatically reconciles the checkout. See [freshness and recovery](architecture.md#freshness-and-recovery) for when reuse is safe.

## Compare and inspect

```powershell
& $weave scan --root examples/parcels --serve
```

Open the printed loopback URL. In this example, select the guard in `book_shipping` and follow the call to `carrier_rate`. The second caller passes a different priority and has no matching local guard. Select **Check** to see how to test the proposed reuse. The cited assertions are starting points. Weave has not run them.

- **Graph** shows relationships. Select a connection for its meaning and supporting locations. **Trace** highlights connected evidence without rearranging the graph. A dashed name match still needs a binding check.
- **Outline** lists the same locations. Text matches and single locations open here. The inspector shows the selected symbol, location and evidence type. The information button beside a location opens the full fingerprint and revision.
- Press **Ctrl+K** or **⌘K** to find a file, symbol or finding. Use **J** and **K** to move between findings, **N** and **P** for sources, and **?** for shortcuts. Back and Forward retrace selections. The copy button gives you a local `--anchor` value, or a location with the branch and revision for another checkout.

Reload an ordinary task view to query the current checkout again. The page flags a changed snapshot or a missing linked finding. Press **Ctrl+C** to stop. `--once` stops after the first successful page request. A busy `--port` falls back to an available port.

In the current source build, add `--include-source` to `scan` or `ask` with `--html` or `--serve` to inspect the selected line in context. Expand **Source** in the Inspector on small screens. The Workbench uses the same in-memory snapshot as the report. It skips branch references, text-only matches, missing or mismatched files, and unusually long lines. Up to 64 short excerpts can travel with a page. **Review the code before sharing the HTML.** Collapsing the panel leaves the excerpts in the file. Omit the flag to keep these excerpts out of the page.

### Compare a proposal

`what-if` reads one complete replacement from stdin or `--with FILE`. Repeat `--replace PATH --with FILE` for several eligible sources. Weave evaluates all replacements together in memory, leaving source, index and records untouched. The comparison cannot predict runtime behavior. Switch between **Current checkout** and **Proposed replacement** to follow the same saved decision. Select its premise to see why it was made. A changed premise can reopen the question even while the evidence for a guarantee remains unchanged.

```powershell
& $weave what-if --scan --anchor 'checkout.py#book_shipping' --root examples/parcels --replace checkout.py --with .\proposal.py --serve
& $weave scan --root examples/parcels --html | Set-Content -Encoding utf8 .\shipping-review.html
```

Replace `.\proposal.py` with your candidate file. `--html` writes a single offline document to stdout. Reports and exports may contain private paths and explicit observations. Keep them local.

## Understand the whole project

`weave map` groups the admitted files, traces supported calls across boundaries and connects them to checks, decisions, previous investigations and open questions. It works before setup. An area inferred from a path is a navigation aid. People and agents supply responsibilities, obligations and rationale.

```powershell
& $weave map --stateless
& $weave map --path src
& $weave map --gaps
& $weave map --serve
```

Open the private URL to explore the system map. Select a card to highlight direct relationships. Double-click a group to open it. Use **Ctrl+K** or **⌘ K** to find an area, file or contract. In an area, open **Paths** and choose **Trace this path** to follow a caller to the referenced function. The **Test refs** layer shows references in tests. Run the actual tests before relying on an outcome.

Drag or pinch the graph, use the wheel to zoom around the pointer, or focus the canvas and use the arrow keys. **Fit** frames the whole level. **0** also fits the drawing. Drag the desktop pane dividers or move them with the arrow keys. Double-click to reset a divider. The Workbench follows the system reduced-motion preference.

The selection is limited to 512 MiB of source. A prepared graph has a separate 512 MiB budget. A source tree can produce a much larger graph than its own size. Check **Coverage** for omissions. Older clients, including 52-r1, may refuse a large graph. Upgrade all readers before refreshing a shared index.

The default terminal overview shows up to 32 areas. Use `map --json` for the complete inventory or `map --area ID` for a specific area. The shorter list from `status` is a starting point. Report actual reviews in batches with `finish-init`. Subsequent reviews accumulate and distinguish changed files from untouched ones.

### Bring an existing map

The [map input example](decisions.md#map-a-decision-to-a-subsystem) works with any local workflow. If the repository has AEL, the following Windows example previews its exported declarations in Weave. Run it from the target checkout.

```powershell
$OutputEncoding = [Text.UTF8Encoding]::new($false)
ael --version
$declarations = ael --no-daemon inspect --all --json
if ($LASTEXITCODE) { throw 'Could not read the architecture' }
$declarations | & $weave map --stateless --from -
$declarations | & $weave scan --stateless --from - --anchor 'src/worker.rs#run'
```

Replace the example anchor with a real file and symbol. Both commands leave project state untouched. The full AEL export includes component and operation bindings, file references, inherited restrictions, conditions and verifier purposes. The smaller `ael map --json` export only supplies an overview. A rule with allowed values is conditional. Verify which values are active before applying it.

After reviewing ownership and missing or omitted references, an authorized caller can save the projection. Run `weave setup` first if the project is unprepared. Use the full snapshot from the preview. For a different existing map, also supply its stored revision using `--replace REVISION`.

```powershell
$declarations | & $weave map --from - --save --snapshot HASH
```

If `weave status` flags an earlier map format, refresh from the original declaration source. Earlier maps can lack conditions and component bindings. `weave map --export` emits portable declarations without the review history or captured fingerprints. Review private data before sharing. Weave never starts AEL, runs its verifiers or grants acceptance.

Ordinary scans then bring relevant reported constraints, test references and reachable goals into the first answer. A new task can start with a caller several steps away. Inspect the linked source before acting. Use `weave map --path file` for detail when the brief answer is insufficient.

## Language packs

Run `weave languages` to see the extensions and limits of the six packs built into this executable. Use `weave languages --json` for a machine-readable list. They work offline without setup. A scan reports file counts by pack in `coverage.packs` for the checkout and `coverage.scope.packs` for the selection.

- **Rust** and **Python** each have a pack for declarations, calls, tests and local modules. A direct `self.method()` can lead to a method on a known owner.
- **Lua** supports `.lua` files, local functions, table functions, colon methods and literal `require` calls. Try `weave scan --stateless --anchor "rank.lua#M::pick"` or select a line in a script. [Lua examples and limits](architecture.md#lua-modules-and-scripts) cover module paths, returned values and dynamic dispatch.
- **JavaScript and TypeScript** share a pack, including JSX and TSX. A TSX caller can reach a TS helper. A named import can follow explicit re-exports and aliases, including a named function exported as the default. Use a range to select a top-level callback. Check the cited import chain against the project's loader.
- **C#** supports type and method anchors such as `weave scan --stateless --anchor "Price.cs#Shop::Price::Quote"`. Weave can follow simple same-owner calls and explicit static calls in the same namespace. Check assembly references, conditional compilation and runtime dispatch separately.
- **C++** has a separate syntax index for definitions, call expressions and supporting declarations, including code in tests. A targeted scan can follow a typed receiver, identify a visible header and cite nearby checks. [Inspect data and directives](architecture.md#inspect-a-c-data-dependency) to trace constants, tables, wrappers and guarded macros. Optional compiler reports are experimental and unverified. Check the build, dispatch and actual execution independently.
- Other eligible UTF-8 files, including unfamiliar extensions, participate through file paths, labels, exact occurrences and explicit records. A diagnostic in a test-like path establishes an occurrence only.

See [how language packs supply evidence](architecture.md#language-packs) for supported bindings and the checks needed when adding a language.

## Follow a C++ call

Use a source location from the current checkout. For example, `weave scan --stateless --anchor "src/queue.cpp#Queue::send"` selects one definition. If the name is overloaded, repeat with one of the suggested ranges. Add `--json` for individual caller and callee sites, including calls on the same line. An unresolved call keeps its reason. A call in a callback can be deferred. A nearby check may cover a different effect entirely.

`weave map --stateless --path src/queue.cpp` shows project links. The map's test references are distinct from a passing test. On a prepared checkout, `weave scan --no-refresh` uses available local evidence without publishing a new graph. For a nested Git checkout, select that root separately. The index is never shared between repositories.

## Decide whether a local change could be enough

First check whether the call is necessary. A loop may use the same parameters throughout a batch. An independent early exit may let a caller skip the operation. Compare error timing, output identity and effects before taking the shortcut. For a review, tests of two separate flags can suggest checking what happens together.

A **growth** question asks whether work multiplies as the input grows. For example, each item may search a list that expands on misses. Or an inner loop may revisit a second collection for each outer key. Compare these loops with any competing calls on the same path. Time the step against the whole user operation before editing. Count comparisons at N and 2N, and vary duplicate rates. An index can cost memory, change equality or disturb order. The supplied Python check exercises both a valid shortcut and a rejected one.

Suppose the local fix worked perfectly. Trace the work that would remain and check whether the next reader actually needs it. For example, a caller can pass both the original buffer and the first result to a later operation. Two buffers that give the same first answer may produce different final outputs. Vary the rest of the buffer and inspect the next use. Preserve a correct local fix when the larger change loses.

If you have one representative serial measurement, supply the total and the selected step's non-overlapping contribution, in milliseconds. A target is optional. Both examples use **illustrative values**.

```powershell
& $weave scan --root examples/parcels --anchor 'rates.py#carrier_rate' --split-ms '2000,80' --stateless
& $weave scan --root examples/parcels --anchor 'rates.py#carrier_rate' --serial-ms '2000,80,1000' --stateless
```

Removing the entire 80 ms step would leave 1,920 ms with other work fixed. That puts the ceiling below 1.042× the original rate. The 1,000 ms target in the second example requires another 920 ms saved elsewhere. This comparison cannot locate the cost or predict the gain. Time any cited stage separately. Overlap or a design that shifts work requires a new measurement. No wording or speed target is needed for a source investigation.

## When a good objection depends on another design

Suppose a one-pass reader lost data. A second consumer needed the same input. Can validation and publication work together so they no longer need two passes? Which results must remain invisible until success? A scan can cite both readers, even across a supported intermediate call, or preserve a local improvement alongside a caller that takes a different route.

Use `weave what-if --design -` when prerequisites or competing options are difficult to track. This works before writing any code. The investigator supplies the choices. Weave follows their dependencies, points out cycles and conflicts, and finds other affected users and checks in the selected sources. [Run the example and follow a branch](decisions.md#what-would-have-to-change-for-a-rejected-idea-to-work).

Already have a map from AEL or another tool? Supply it with `--from FILE`. Start at an operation or at a dependency that changed. Weave can trace a reported rejection in either direction and prioritize the associated readers and tests. Without a map, name known files directly with repeated `--path`. Confirm what the scan actually reached. The primary scan admits up to 100,000 candidates and 512 MiB by default. Use `--max-files 150000` for a wider file selection, or `--max-files 10000 --max-mib 128` on `scan` or `what-if` to reduce work. Widening a scan cannot identify the user's workload on its own.

A nested checkout stays separate. To test a proposed change that also requires a library change, name the authorized checkout with `--also library=../library` on a design comparison. The library's notebook stays private. Weave checks both selections for changes. For linked `--observe` counts, include the measured `design.snapshots` as `snapshots` alongside the main `snapshot`. [Scope, limits and comparison identity](architecture.md#proposed-designs).

## See a decision that crosses tasks

A request for a delivery preview can expose a pricing bug. Suppose pricing, restocking and the new preview use one quantity function. It replaces both zero and a missing reading with one. Pricing needs zero to survive. Restocking needs the missing-value default.

Weave traces those paths before an edit. On a fresh project, `setup` and `status` can show up to two live questions under `opportunities`. A scan of the relevant operation can bring the question back. If earlier investigations were explicitly saved, their separate checks, constraints, objections and retry conditions can travel with the finding. Nobody has to assign a common label to those tasks. The connection remains a question about code until someone tests the behavior.

Run `python -B tools/check_discovery.py PATH_TO_WEAVE` for a disposable example. Two proposed edits remove the source pattern. Removing the default breaks restocking. Applying it only to missing counts also preserves a deliberate zero. The script checks the earlier cases and the new previews.

Use `weave impact` to review reported links and live decisions reached by separate recorded goals. A shared call does not prove the same change is right for every caller. Keep scope local, verify each goal independently, and raise any larger product decision separately. Only explicit record commands write investigation history.

## Check a shipping rule

The following scans need no setup or Git history.

```powershell
& $weave scan --root examples/parcels --stateless
& $weave scan --root examples/parcels --anchor 'checkout.py#book_shipping' --stateless
```

The quote and booking paths both call `carrier_rate`. A booking checks the account and selects priority rates. The quickest way to challenge a shared implementation is to try a denied booking with an invalid weight. Which error wins? See [the runnable Python example](../examples/parcels/test_checkout.py).

For another checkout, pass its directory with `--root` or run the binary from that directory. The current directory is the default scope. One-shot mode keeps analysis in memory and bypasses any prepared Weave state.

## Try the work-removal example

Run this [reproducible check](../tools/check_discovery.py) from either the source folder or the extracted package. It uses the Python standard library and the compiled executable.

```powershell
python -B tools/check_discovery.py $weave
```

In a temporary checkout, Weave finds a renderer that reads a style for every row. Can it read the style only when the first row needs it? For 4,096 rows with a fixed style, the check confirms that 4,096 calls become one and every label stays identical. It rejects the shortcut for a changing style. The count describes this example and gives no wall-time or productivity estimate.

On a fresh checkout the script verifies that an unauthorized write is denied. The [source checks](verification.md) exercise retained examples with an isolated simulated owner.

The same command checks a customer order. An invoice already sends sorted, distinct product codes to the counter. Removing the step that restores order still gets every bill right, but the counter can hand out two items when the customer ordered three. The check exercises both entries on 1,365 orders. See [when two operations run in sequence](decisions.md#when-two-operations-run-in-sequence).

For saved evidence, retry conditions and independent checks, see [memory and rechecks](memory.md).
