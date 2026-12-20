# Weave

Weave is a local command-line tool for exploring simpler designs and finding what a change could break. Give it a file, function or line from a trace. It compares callers, points to existing implementations and suggests a test that could rule out your change.

You or your coding agent decide what matters. A scan needs no model, account, network, project setup or background service. Weave reads source without running it.

When a helper sorts an input and returns one item, Weave can also show where a caller reads that input afterward. See [the example and limits](docs/architecture.md#caller-reads-after-an-in-place-sort).

## Install with your agent

Open **your project** in Codex or Claude Code. Already using Weave? [Update your installation](#upgrade-a-prepared-project).

If you received the Windows ZIP directly, [verify it](#get-the-cli) and extract it outside your project. Give your agent the extracted folder path and this prompt.

```text
Install Weave from the verified folder I supplied. Use its weave.exe
to confirm that "guide project --json" reports 52-r2 and extractor
52 and that "languages" lists Lua. Read "guide init". From my project
root run "setup --instructions --local-cli". Preserve local edits
and stop on conflicts. Check "status" and scan one source file with
the installed copy in .weave. Leave hooks unchanged. Do not commit.

After setup, run "memory status". Show me the exact project path
and current scope. Explain that optional memory lets my agent save
blocked ideas and when to retry them ("alternatives"), or also
save evidence, measurements and rechecks ("reports"). Access lasts
until revoked for my account in this checkout. Ask which scope I
want or whether to skip. Follow "guide init" and change access only
if I explicitly approve that path and scope in chat. Otherwise keep
the current setting. Verify any change with "memory status".
```

For a first installation from GitHub, paste this in a chat that can download files and run commands.

```text
Install Weave in this project from https://github.com/xxrgo/weave
Follow "Get the CLI" in that README to verify a download or build
from source. From my project root, use that executable to read
`guide init` and run `setup --instructions --local-cli`. Preserve
local edits and stop on conflicts. Run `status` with the installed
copy in .weave. If there's code, use it to run `scan --stateless`
with `--path` on one source file. Report what changed. Leave hooks
unchanged. Do not commit.

After setup, run "memory status". Show me the exact project path
and current scope. Explain that optional memory lets my agent save
blocked ideas and when to retry them ("alternatives"), or also
save evidence, measurements and rechecks ("reports"). Access lasts
until revoked for my account in this checkout. Ask which scope I
want or whether to skip. Follow "guide init" and change access only
if I explicitly approve that path and scope in chat. Otherwise keep
the current setting. Verify any change with "memory status".
```

This adds a local index, a project copy of Weave, skills and a short note in your project instructions. [Memory](docs/decisions.md#a-private-trial-for-one-checkout) is optional and off by default. You can skip the question and still use Weave. Start a fresh chat in the same project and ask your next coding question as usual.

### Get the CLI

Keep the downloads and build outside the project you want to set up. For Lua, use a verified build of this source or a distribution that reports extractor 52 and lists Lua in `weave languages`. Extractor 50 could crash on Lua loops or associate a comparison with the wrong function.

- **Windows x64.** If a 52-r2 bundle is available, use a trusted copy of its release record. Check the ZIP's SHA-256 against that record before extracting it, then check `weave.exe` against the same record before running it. Stop on a mismatch. The bundle is unsigned. If downloading from [GitHub Releases](https://github.com/xxrgo/weave/releases), use only the exact archive named in the corresponding record.
- **Other platforms or no matching ZIP.** Clone [xxrgo/weave](https://github.com/xxrgo/weave) and verify the checkout's origin and commit against the repository's `main` branch. In that checkout, follow the [source build steps](#build-from-source), including the locked Workbench dependencies. Use the resulting `target/release/weave` or `target\release\weave.exe`.

Return to your own project root for setup. Use the full path to the executable you just verified or built.

## Quick start

Can a shipping manifest reuse the first two values from a helper and ignore the third? In the bundled example, that shortcut leaves all 728 label lists correct and gets 348 manifests wrong. Weave shows where two callers test the third value and what each does next. A separate check shows that using an earlier calculation works for both.

From the extracted Windows bundle, run this in PowerShell.

```powershell
.\weave.exe scan --stateless --root examples/parcels --anchor "batches.py#manifest"
```

Look for the two paths through [the parcel code](examples/parcels/batches.py). Three consecutive stops can have parcel counts of **2, 1, 1** or cumulative end positions of **2, 3, 4**. The third output of `pack` says which. Using the end positions as counts would turn four parcels into nine.

Add `--serve --once` to inspect the source graph in your browser at the printed local address. To reproduce the failure and test a simpler design, run `python -B tools/check_discovery.py .\weave.exe --batches` with Python 3.11 or later. This optional check uses temporary files. [How the comparison works](docs/decisions.md#what-can-the-next-reader-accept).

For your own project, run `weave scan --stateless` there or supply `--root`. Start with the operation you are changing. Try `--anchor "src/billing.py#quote"`, a trace location like `--anchor src/billing.py:42`, or `--path src`. An empty result can mean Weave could not follow the path. Inspect the source and any coverage limits.

### Linked Git worktrees

A new worktree may contain the project note while lacking installed skills or a private index. Run `weave guide init` with the verified executable from that worktree, even when your agent cannot see the setup skill. Check the active root and installation scope there. Keep each checkout's private state and permissions separate. A read-only `weave scan --stateless` works before setup.

### Build from source

Build from a source checkout with a Rust toolchain that supports the 2024 edition and a native C compiler for the bundled grammars. On Windows, use the MSVC toolchain. The TypeScript Workbench needs Node.js 22.14 or newer and npm **at build time**. Install the locked dependencies at the source root, then check the UI.

```sh
npm ci --ignore-scripts
npm run check
```

Cargo bundles React, the offline ELK layout worker and local fonts into the executable. The packaged CLI and saved reports need no Node.js installation. See the [Workbench notices](docs/third-party.md).

Run the shipping example from the repository root in any shell with Cargo on the path.

```sh
cargo run --locked -- scan --stateless --root examples/parcels --anchor "checkout.py#book_shipping"
```

The rest of the examples use PowerShell. Build the optimized binary once and save its path.

```powershell
cargo build --release --locked
$weave = (Resolve-Path .\target\release\weave.exe).Path
```

If you already have an extracted Windows bundle, set `$weave = (Resolve-Path .\weave.exe).Path` in that folder. The following scans need no setup or Git history.

```powershell
& $weave scan --root examples/parcels --stateless
& $weave scan --root examples/parcels --anchor 'checkout.py#book_shipping' --stateless
```

The quote and booking paths both call `carrier_rate`. A booking checks the account and selects priority rates. The quickest way to challenge a shared implementation is to try a denied booking with an invalid weight. Which error wins? See [the runnable Python example](examples/parcels/test_checkout.py).

For another checkout, pass its directory with `--root` or run the binary from that directory. The current directory is the default scope. One-shot mode keeps analysis in memory and bypasses any prepared Weave state.

## Try the work-removal example

Run this [reproducible check](tools/check_discovery.py) from either the source folder or the extracted package. It uses the Python standard library and the compiled executable.

```powershell
python -B tools/check_discovery.py $weave
```

In a temporary checkout, Weave finds a renderer that reads a style for every row. Can it read the style only when the first row needs it? For 4,096 rows with a fixed style, the check confirms that 4,096 calls become one and every label stays identical. It rejects the shortcut for a changing style. The count describes this example and gives no wall-time or productivity estimate.

On a fresh checkout the script verifies that an unauthorized write is denied. The [source checks](docs/verification.md) exercise retained examples with an isolated simulated owner.

The same command checks a customer order. An invoice already sends sorted, distinct product codes to the counter. Removing the step that restores order still gets every bill right, but the counter can hand out two items when the customer ordered three. The check exercises both entries on 1,365 orders. See [when two operations run in sequence](docs/decisions.md#when-two-operations-run-in-sequence).

## Ask an existing agent to set it up

The [install prompt](#install-with-your-agent) keeps a private copy of the executable so future chats can use it without a global installation. If Weave is already on your path, `weave setup --instructions` installs the skills and project instructions and prepares the index without copying the executable. For guidance alone, `weave teach` installs the same project instructions and skills without preparing an index or configuring a hook. Memory requires a separate owner decision.

### On the next ordinary request

Ask in your own words. An explanation might turn on the one condition that changes the answer. A review might find a sequence that breaks two individually correct features. A working fix can reveal a much simpler design. A typo still needs just a correction.

The [task skill](skills/weave-task/SKILL.md) asks the agent to open the skill that could change a decision. For an open-ended improvement, it also reserves a second look once there is a working result. The agent compares that result against a way around the remaining limit, even when a scan offers no lead.

For example, a fix for a failed retry can make reopening reliable while every ordinary launch still feels slow. Keep the fix. Check how soon someone can use the app, including the first action where deferred work might cause a stall.

| When this happens | Try this question | Skill |
| --- | --- | --- |
| Can I undo this import? | Should later edits survive? | [Reframe](skills/weave-reframe/SKILL.md) |
| Every design copies the same data | Could a different representation make copying unnecessary? | [Invent](skills/weave-invent/SKILL.md) |
| Each part works in isolation | What happens on a retry after a partial success? | [Systems](skills/weave-systems/SKILL.md) |
| An experiment failed | What did it actually rule out? | [Unblock](skills/weave-unblock/SKILL.md) |
| The fix works | With what we know now, would we build it this way? | [Further](skills/weave-further/SKILL.md) |

### Bring just the skills

Each directory under `skills/` has a standalone `SKILL.md`. Add whichever directories you want to a compatible host's project skill location, preserving local edits. The guides work without a parser, model service, AEL or the Weave executable. If the host only reads instructions, give it the relevant guide as text. With the executable, `weave guide systems` prints the same skill.

A manual copy makes skills discoverable. For the automatic reminder, use the authorized installer or include the following note once in project instructions. Keep local policies intact.

> Read weave-task for project questions and decisions. Open the skill that fits the choice. Reuse evidence or run a trusted weave scan (--anchor for known code). Continue if unavailable.
> For open-ended improvements, plan a second look at the original goal. After a good result, read and apply weave-further. Test a way around the remaining limit before settling. Keep routine fixes simple. Use weave-init for setup.

Check what reaches a fresh session in the working directory. If the project has no source yet, start from one interaction, constraint or example. Use scans when there is something to investigate.

### Setup details

The executable is sufficient to follow both workflows. Run these from the target checkout.

```powershell
& $weave setup
& $weave guide init
& $weave guide task
& $weave status
```

1. **Prepare the index.** Setup builds a private `.weave/` directory for this checkout. Repeating setup reuses matching facts. A normal query automatically reconciles changed, renamed, deleted and untracked inputs. No refresh command is required.
2. **Investigate the project.** The [initialization workflow](skills/weave-init/SKILL.md) guides the existing agent through entry points, a failure path, assumptions, earlier attempts and objections. The agent may record that work with `finish-init --snapshot HASH --path source --path check`. This is a caller report, never a trust grant. No opportunity quota applies.
3. **Check delivery separately.** The [ordinary task workflow](skills/weave-task/SKILL.md) uses the question at hand and follows a relevant source reference when available. `setup --skills` installs all seven skills in `.agents/skills` for Codex and `.claude/skills` for Claude Code. `status` reports installed skills and project instructions separately. Only a real task can confirm that the host used them.

Preview the short project instruction with `weave guide project`. To install the skills and route ordinary requests through them in one command, use `weave setup --instructions` where project instruction edits are authorized. It adds a marked block or updates an exact known earlier block. It preserves surrounding text and refuses edited blocks. In a new directory it creates `AGENTS.md` and a `CLAUDE.md` that imports it. Review these project-local changes before sharing them. No global configuration or trust settings are changed.

If the next session has no `weave` on its path, you can explicitly install a private copy of the trusted executable. From the intended project root in PowerShell, with permission for both changes, run

```powershell
& $weave setup --instructions --local-cli
.\.weave\weave.exe scan --stateless
```

Use `./.weave/weave` on Unix. The copy is optional and uses one executable's worth of disk space. A different existing file stops installation. Review it before an upgrade. Moving the original bundle leaves the copy usable. Moving a checkout does **not** transfer its notebook identity. Use a stateless read there. A file's presence never establishes trust. Check a fresh ordinary task to see whether your agent actually used the workflow.

An explicit `setup --codex` adds a project-only Codex `UserPromptSubmit` handler. It passes a bounded data summary, never a blocking decision. Review the executable path and project configuration first. The host separately requires hook trust. A configured command alone cannot prove live delivery. `weave unhook` removes the matching unedited entry. See [delivery and privacy](docs/architecture.md#delivery-and-privacy) and the [Codex hooks reference](https://developers.openai.com/codex/hooks/).

### Upgrade a prepared project

Copy the [update prompt](docs/migrations/52-r2/update.md) into your project's chat. For an older index, replacement CLI or shared installation, use the [migration prompt](docs/migrations/52-r2/migrate.md). Both work in any project. Print them from the trusted target executable with `weave guide update` and `weave guide migrate`. The [prompt history](docs/migrations/README.md) tracks revisions separately from installations.

This build uses extractor generation **52**. Check the executable's hash and `weave guide project --json` before replacing a client. Back up local state and instructions. Update all clients of an index together, including any editor integration. An old client can refuse a newer graph. Use `scan --no-refresh` to inspect existing project evidence without publishing a graph, or `--stateless` to skip all project state.

Use `setup --instructions` to rebuild the index and refresh recognized skills and managed instructions. Plain `setup` only prepares the index. Use `teach` for guidance alone. An edited managed guide stops installation. A different local executable needs a separate, verified replacement. Saved reports remain on disk and require [owner permission](docs/decisions.md#a-private-trial-for-one-checkout) to read or update.

Compare both hosts' skill directories and active instructions before and after the upgrade. The `project_skills` field describes the bundled set. The `skill_review` field in `status --json` lists additional Weave-named entries separately. An unknown name or matching file at another path does not prove ownership. Preserve unrecognized entries and local changes. Retire a file only after confirming its original distribution path, unchanged bytes and removal from the new distribution.

Explicit workflow installation checks for existing skill and instruction conflicts before preparing the index. If someone edits a file during setup or a later write fails, inspect the reported error and the current project state before retrying.

## Follow a C++ call

Use a source location from the current checkout. For example, `weave scan --stateless --anchor "src/queue.cpp#Queue::send"` selects one definition. If the name is overloaded, repeat with one of the suggested ranges. Add `--json` for individual caller and callee sites, including calls on the same line. An unresolved call keeps its reason. A call in a callback can be deferred. A nearby check may cover a different effect entirely.

`weave map --stateless --path src/queue.cpp` shows project links. The map's test references are distinct from a passing test. On a prepared checkout, `weave scan --no-refresh` uses available local evidence without publishing a new graph. For a nested Git checkout, select that root separately. The index is never shared between repositories.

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

The [map input example](docs/decisions.md#map-a-decision-to-a-subsystem) works with any local workflow. If the repository has AEL, the following Windows example previews its exported declarations in Weave. Run it from the target checkout.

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

## During an ordinary request

**Which work can change hands?** A draft might already contain a destination that someone wants to preview. The planning step also decides whether the shipment can leave. Even when those operations never call each other, Weave can [connect the fields they use](docs/architecture.md#when-a-different-reader-depends-on-the-same-work). Keep the displayed destination fixed and try an item that must block release. That test can distinguish an immediate preview from a shortcut that loses validation.

The existing agent chooses the outcome and scope. A request such as “optimize my game” can start with `weave scan --metric time`. The command accepts no prompt. If the agent already knows the relevant files or symbol, it can start there. A contract, editor selection, trace, source search and test location all use the same interface.

```powershell
& $weave scan
& $weave scan --metric time --path src --path runtime
& $weave scan --metric memory --anchor 'src/catalog.py#load_pages'
& $weave scan --root examples/parcels --anchor 'checkout.py:10-13'
```

Choose real project-relative paths. A repeated `--path` sets the entry areas for one comparison. A supported call path may leave the area with every hop cited. Use `--anchor` instead for a single operation or source range. `--metric` accepts `time`, `throughput` or `memory` and is optional. Use `--limit` for one to five findings. A structural lead can identify where to measure without proving the cost.

If a range crosses definitions, look for `narrow` links and choose the operation to inspect. Weave leaves that range unresolved. A [comparison of two callers](docs/architecture.md#processing-order-and-request-order) can reveal why the order a reader needs differs from the order its caller requested. Try a later key, an earlier one and the later key again.

**An empty finding list can still include one experiment.** For example, a new export needs to preserve the difference between a missing value and a blank label. The [runnable example](tools/check_discovery.py) starts with a plain `weave scan`.

```text
Experiment · outcome  display passes the result of caption to decorate. Which inputs could become indistinguishable?
  Verify card.py:3 caption · card.py:1 caption · card.py:3 decorate · card.py:2 decorate
  Check   Vary one detail that matters. Compare values before caption and at decorate. If the distinction is lost, test branching earlier and preserve required effects.
```

The example tries both inputs. Exporting the label loses the distinction. Changing the shared conversion breaks the existing display. Exporting the original value preserves both results. Skip a suggested experiment if it cannot change your decision or verification. The agent chooses the outcome and checks the result independently.

**Check who else depends on the work.** In the same script, one caller reads a count and another exports the rows. Removing the rows passes the count test and breaks export. For the same immutable input, producing both results once halves the number of conversions in the example. A shortcut that skips conversion altogether misses invalid input.

**Look for an earlier result.** The example also compares a preview showing `size` and a sender that reserves `octets`. Both use the same calculation. Can the sender supply the preview count before building the text? Try a multibyte character and an invalid byte. Two matching answers can still use the wrong units or hide a decoding error. A [source comparison](docs/architecture.md#comparing-representations) can also point to a read before a conversion or a later copy that gets more expensive after reusing storage.

**Check who needs the data later.** A reader may save an offset and copy bytes so another operation can check them or return an owned value. Can those callers use ranges in the original input? Repeat the check after refilling the input buffer. Measure how long the input must stay alive, including the case where the caller keeps only a few bytes.

Weave uses local syntax trees and bounded comparisons. No language server is required. If a test, trace or profiler already shows what ran, pipe one [workload observation](docs/architecture.md#following-a-workload) to `weave scan --stateless --observe`. A miss can point to another caller or method. A hit can lead to a test of the work a shortcut would discard. Use the same input with `weave what-if --scan --stateless --observe --replace file --with proposal` to check whether a path remains. Measure the changed program independently.

Continue with `weave scan --anchor "file#symbol"` using a relevant caller, callee, test or recorded constraint. An `alternative` points to an existing implementation. A `continue` link shows two calls leading to another entry. Shared helpers, loop calls and verification examples may appear as navigation even when no change is suggested.

Inspect the strongest objection before writing a patch. For example, a map that keeps the last duplicate cannot safely replace a search returning the first. Compare proposals with `weave what-if --scan` on the same scope. A changed evidence ID can mean the code simply moved. The proposal review carries the earlier check and any linked obligations. If an experiment disappears or changes, the optional `replay_experiment` reminder points back to the original check, even with zero findings. Run the relevant checks independently. See `weave guide checks` for [worked examples and optional commands](docs/decisions.md).

Partial coverage describes the checkout. An intact entry can still be usable inside a partially parsed file. The short report identifies a next check when a route stops. For exact locations, `coverage.scope.stops` records unresolved calls and `coverage.scope.gaps` records missing syntax coverage. `coverage.excluded` gives counts by reason without naming rejected inputs. An empty answer never establishes that the work is optimal.

The optional `ask` compatibility command supports text search, diagnostic matching, exact record IDs and branch comparisons. Its word matching can miss a request. Use `scan` for a structured investigation. Agent skills can work without the optional prompt hook.

Use the short answer during the first investigation. It includes the finding ID, locations and any objection and check. Use `--json` for full evidence, fingerprints and recorded relationships.

Use repository-relative paths. Accepted references include `file#symbol`, `file:symbol`, `file#Owner::method`, `file:line`, `file:line-line`, `file#Lstart-Lend` and `file:line:column`. A column selects its line. A missing qualified name cannot redirect the investigation to another operation. Weave can follow a failing assertion or trace a candidate up to two calls past an entry point. Check the inferred bindings before relying on them.

## Language packs

Run `weave languages` to see the extensions and limits of the six packs built into this executable. Use `weave languages --json` for a machine-readable list. They work offline without setup. A scan reports file counts by pack in `coverage.packs` for the checkout and `coverage.scope.packs` for the selection.

- **Rust** and **Python** each have a pack for declarations, calls, tests and local modules. A direct `self.method()` can lead to a method on a known owner.
- **Lua** supports `.lua` files, local functions, table functions, colon methods and literal `require` calls. Try `weave scan --stateless --anchor "rank.lua#M::pick"` or select a line in a script. [Lua examples and limits](docs/architecture.md#lua-modules-and-scripts) cover module paths, returned values and dynamic dispatch.
- **JavaScript and TypeScript** share a pack, including JSX and TSX. A TSX caller can reach a TS helper. A named import can follow explicit re-exports and aliases, including a named function exported as the default. Use a range to select a top-level callback. Check the cited import chain against the project's loader.
- **C#** supports type and method anchors such as `weave scan --stateless --anchor "Price.cs#Shop::Price::Quote"`. Weave can follow simple same-owner calls and explicit static calls in the same namespace. Check assembly references, conditional compilation and runtime dispatch separately.
- **C++** has a separate syntax index for definitions, call expressions and supporting declarations, including code in tests. A targeted scan can follow a typed receiver, identify a visible header and cite nearby checks. [Inspect data and directives](docs/architecture.md#inspect-a-c-data-dependency) to trace constants, tables, wrappers and guarded macros. Optional compiler reports are experimental and unverified. Check the build, dispatch and actual execution independently.
- Other eligible UTF-8 files, including unfamiliar extensions, participate through file paths, labels, exact occurrences and explicit records. A diagnostic in a test-like path establishes an occurrence only.

See [how language packs supply evidence](docs/architecture.md#language-packs) for supported bindings and the checks needed when adding a language.

## Continuing an investigation

- A question with no direct solution can surface a loop, materialization, guard or timing boundary worth measuring. A missing baseline stays outside the findings. An empty answer never blocks the task.
- Prepared projects can compare relevant local Git branch tips. Force this in a one-shot query with `--branches` or disable it with `--no-branches`. Weave neither fetches nor changes the checkout.

For repeated checks after setup, run `weave ask 'Simplify book_shipping' --root examples/parcels --serve` and reload the printed URL after each edit. A prepared view can keep one source snapshot in memory. Every reload still checks the live files, local exclusions and applicable branch evidence. A new process automatically reconciles the checkout. See [freshness and recovery](docs/architecture.md#freshness-and-recovery) for when reuse is safe.

## When a good objection depends on another design

Suppose a one-pass reader lost data. A second consumer needed the same input. Can validation and publication work together so they no longer need two passes? Which results must remain invisible until success? A scan can cite both readers, even across a supported intermediate call, or preserve a local improvement alongside a caller that takes a different route.

Use `weave what-if --design -` when prerequisites or competing options are difficult to track. This works before writing any code. The investigator supplies the choices. Weave follows their dependencies, points out cycles and conflicts, and finds other affected users and checks in the selected sources. [Run the example and follow a branch](docs/decisions.md#what-would-have-to-change-for-a-rejected-idea-to-work).

Already have a map from AEL or another tool? Supply it with `--from FILE`. Start at an operation or at a dependency that changed. Weave can trace a reported rejection in either direction and prioritize the associated readers and tests. Without a map, name known files directly with repeated `--path`. Confirm what the scan actually reached. The primary scan admits up to 100,000 candidates and 512 MiB by default. Use `--max-files 150000` for a wider file selection, or `--max-files 10000 --max-mib 128` on `scan` or `what-if` to reduce work. Widening a scan cannot identify the user's workload on its own.

A nested checkout stays separate. To test a proposed change that also requires a library change, name the authorized checkout with `--also library=../library` on a design comparison. The library's notebook stays private. Weave checks both selections for changes. For linked `--observe` counts, include the measured `design.snapshots` as `snapshots` alongside the main `snapshot`. [Scope, limits and comparison identity](docs/architecture.md#proposed-designs).


## See a decision that crosses tasks

A request for a delivery preview can expose a pricing bug. Suppose pricing, restocking and the new preview use one quantity function. It replaces both zero and a missing reading with one. Pricing needs zero to survive. Restocking needs the missing-value default.

Weave traces those paths before an edit. On a fresh project, `setup` and `status` can show up to two live questions under `opportunities`. A scan of the relevant operation can bring the question back. If earlier investigations were explicitly saved, their separate checks, constraints, objections and retry conditions can travel with the finding. Nobody has to assign a common label to those tasks. The connection remains a question about code until someone tests the behavior.

Run `python -B tools/check_discovery.py PATH_TO_WEAVE` for a disposable example. Two proposed edits remove the source pattern. Removing the default breaks restocking. Applying it only to missing counts also preserves a deliberate zero. The script checks the earlier cases and the new previews.

Use `weave impact` to review reported links and live decisions reached by separate recorded goals. A shared call does not prove the same change is right for every caller. Keep scope local, verify each goal independently, and raise any larger product decision separately. Only explicit record commands write investigation history.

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

## What survives a restart

A prepared checkout keeps a rebuildable source index in `.weave/graph.v1`. Explicitly retained investigation reports are separate in `.weave/records.v1.json`. A new scan joins the current locations to the most recent applicable evidence for each intent. A changed source, premise or test can require a recheck without changing independent guarantees. Select a linked goal in the offline Workbench to see its intent, architecture, behavior, reasoning and checks. Select the live investigation to trace back.

**Memory is off by default.** Ask your agent to enable memory in the current checkout. Review the scope it shows and reply “approve” in chat. Choose `alternatives` for blocked ideas or `reports` for broader evidence and rechecks. The agent can apply the decision for your OS account without an administrator prompt. Ask it to turn memory off to revoke access and keep history.

Check `weave memory status`. Weave trusts the agent to relay your decision and cannot authenticate the chat itself. An administrator restriction takes precedence. Each deletion or explicit export still needs separate owner confirmation. See [owner review and trust limits](docs/decisions.md#a-private-trial-for-one-checkout).

Setup alone cannot know why a decision was made. An authorized agent can retain it with `remember`. Ordinary queries never automatically record a prompt, turn a suggestion into a decision or certify a test. Stateless operation bypasses all project storage.

## Keep a finding and revisit it

The optional write examples below require the owner to authorize the reports scope for the prepared example checkout. These records are reports. Each requires an independent check.

```powershell
$sample = 'examples/parcels'
& $weave setup --root $sample
& $weave remember 'share booking and quotation' --root $sample --at checkout.py:book_shipping --test test_checkout.py:test_denied_before_weighing --blocker 'booking rejects unverified accounts first' --alternative 'share only the rate calculation' --caveat 'priority pricing differs' --revisit 'booking policy moves' --check 'try an unverified zero-weight booking'
& $weave ask 'Review the booking boundary' --root $sample --anchor checkout.py
& $weave memories --root $sample --json
& $weave impact --root $sample
```

Use `--at path`, `--at path:12-17`, `--at path:@unique_text` or `--at path:symbol`. Repeat `--at` and `--test` for up to eight total anchors. A changed input reopens the check. A missing or ambiguous anchor withholds the conclusion. `impact` follows explicit links between goals and a shared premise, even if the reasons are worded differently. An unlinked exact report match is labeled separately. `forget ID` removes one record.

For a retained serial observation, use `remember` with `--split-ms` or `--serial-ms`, one timed `--at` and at least one `--test` workload reference. Cite the build and workload inputs and supply the pre-measurement `--snapshot HASH` to reject a stale submission. Changing a cited input withdraws the calculation. Ordinary retrieval uses the newest observation for a given goal, source, measure and workload. Older observations remain available by record ID.

When a check depends on a producer and its next reader, inspect the actual calls. With permission, `remember --watch-handoff file#caller` plus a goal, `--at` and `--test` can track their resolved definitions through import changes. Include separate sources for controlling settings and indirect dependencies. A reminder means the check needs to run again. Use the same independent check on a combined proposal, including each caller's next read or retry. [How to choose the check](docs/decisions.md#carry-evidence-forward)

## Close a recheck

Use `weave impact` to identify the affected goals. Read their individual IDs with `weave memories` and take the snapshot from `weave status` before running the checks. Test each goal separately. With permission, save the actual result for that goal. For example, after checking a retry against a clean rebuild, substitute the record ID, snapshot and test reference below.

```powershell
weave recheck RECORD_ID --snapshot HASH --passed "The retry matched a clean rebuild" --test tests.py:test_retry
```

Use `--failed "what failed"` for a failure. Weave records the observation without running commands. A pass can close its own reminder while the cited inputs match. An independent failure on the same decision and implementation can leave the earlier pass marked `historical`. Forgetting the failure erases its results and keeps the older observation scoped to its check. Recheck the complete outcome before relying on it. Live findings remain visible.

Use `--at` and `--test` to watch additional dependencies. Later attempts retain these references unless you explicitly use `--replace-support`. Original references always stay in scope. Inspect the history with `weave memories` or the latest result with `weave ask --anchor RECORD_ID`.

## Trace an opportunity across goals

A goal can be as small as one outcome and one `--at` location. Supply only what you can support. Weave keeps four kinds of knowledge separate.

| Foundation | What to supply |
| --- | --- |
| Intent | The outcome, a stable `--intent-id`, a guarantee with `--must-hold` and optionally its source with `--intent-at`. Name the objective with `--may-improve` and the quantity to observe with `--measure`. |
| Architecture | The component, boundary, interface or state described by `--architecture` and the primary `--at` inputs. |
| Behavior | What a path actually does, including a failure case, with `--behavior` and `--behavior-at`. Link checks separately with `--test`. |
| Reasoning | A decision and its rationale with `--decision` and `--because`. Add an assumption ID with `--premise`, its source with `--premise-at`, and objections or alternatives when useful. |

These two hypotheses about the parcel fixture depend on the same rate calculation. Run them after the example setup above.

```powershell
& $weave remember 'Offer a priority quote' --root $sample --intent-id priority-quote --at checkout.py --architecture 'Quote and booking share the rate helper' --must-hold 'Standard estimates keep their price' --intent-at test_checkout.py:test_estimate_is_standard --may-improve 'Quote coverage' --measure 'Price difference in cents' --behavior 'Estimates choose the standard rate' --behavior-at checkout.py:estimate_shipping --premise rate-selection --premise-at rates.py:carrier_rate --because 'The caller currently fixes the shipping class' --test test_checkout.py:test_estimate_is_standard --check 'Compare both rates at 500 and 501 grams'
& $weave remember 'Explain booking charges' --root $sample --intent-id explain-booking --at checkout.py --architecture 'The booking path delegates pricing' --must-hold 'Reject unverified bookings first' --intent-at checkout.py:1 --behavior 'A verified booking selects priority' --behavior-at checkout.py:book_shipping --premise rate-selection --premise-at rates.py:carrier_rate --because 'The surcharge is inside the calculator' --test test_checkout.py:test_denied_before_weighing --check 'Verify the denial and the priority surcharge'
& $weave ask 'Review pricing' --root $sample --anchor rate-selection --json
& $weave impact --root $sample --serve
```

A proposal that changes just `rates.py:carrier_rate` reopens the two questions while leaving the separate operation and test inputs intact. An unchanged assertion is still only a reference until someone runs the check. See [how the typed links work](docs/architecture.md#four-foundations).

## Compare and inspect

```powershell
& $weave scan --root examples/parcels --serve
```

Open the printed loopback URL. In this example, select the guard in `book_shipping` and follow the call to `carrier_rate`. The second caller passes a different priority and has no matching local guard. Select **Check** to see how to test the proposed reuse. The cited assertions are starting points. Weave has not run them.

- **Graph** shows relationships. Select a connection for its meaning and supporting locations. **Trace** highlights connected evidence without rearranging the graph. A dashed name match still needs a binding check.
- **Outline** lists the same locations. Text matches and single locations open here. The inspector shows the selected symbol, location and evidence type. The information button beside a location opens the full fingerprint and revision.
- Press **Ctrl+K** or **⌘K** to find a file, symbol or finding. Use **J** and **K** to move between findings, **N** and **P** for sources, and **?** for shortcuts. Back and Forward retrace selections. The copy button gives you a local `--anchor` value, or a location with the branch and revision for another checkout.

Reload an ordinary task view to query the current checkout again. The page flags a changed snapshot or a missing linked finding. Press **Ctrl+C** to stop. `--once` stops after the first successful page request. A busy `--port` falls back to an available port.

`what-if` reads one complete replacement from stdin or `--with FILE`. Repeat `--replace PATH --with FILE` for several eligible sources. Weave evaluates all replacements together in memory, leaving source, index and records untouched. The comparison cannot predict runtime behavior. Switch between **Current checkout** and **Proposed replacement** to follow the same saved decision. Select its premise to see why it was made. A changed premise can reopen the question even while the evidence for a guarantee remains unchanged.

```powershell
& $weave what-if --scan --anchor 'checkout.py#book_shipping' --root examples/parcels --replace checkout.py --with .\proposal.py --serve
& $weave scan --root examples/parcels --html | Set-Content -Encoding utf8 .\shipping-review.html
```

Replace `.\proposal.py` with your candidate file. `--html` writes a single offline document to stdout. Reports and exports may contain private paths and explicit observations. Keep them local.

## Development and limits

See [the evidence model and command contract](docs/architecture.md) and [verification and measurements](docs/verification.md). Run `cargo test --locked`, `cargo fmt --check`, and `cargo clippy --locked --all-targets -- -D warnings`. Run the example checks with `python -B -m unittest discover -s examples/parcels`.

This build has no performance or productivity guarantee. It does not execute suggested experiments, infer missing business requirements, inspect unrelated repositories or accept a change on anyone's behalf.
