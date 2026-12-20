<h1 align="center">
  <img src="docs/assets/weave.svg" alt="Weave" width="320">
</h1>

<p align="center">
  <strong>See what a change could break.</strong><br>
  A local CLI that traces callers, finds reusable code, and suggests tests.
</p>

<p align="center">
  <a href="#install-with-your-agent">Agent setup</a> ·
  <a href="#get-the-cli">Get the CLI</a> ·
  <a href="#guides">Guides</a>
</p>

## Quick start

[Get the CLI](#get-the-cli), then run this from your project root. Weave works offline without project setup, an account, or a model.

```sh
weave scan --stateless --serve
```

Open the printed URL to explore the Workbench. Weave reads your code without running it. Reload to see edits or press **Ctrl+C** to stop. Omit `--serve` for terminal output.

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/graph-dark.png">
  <source media="(max-width: 600px)" srcset="docs/assets/graph-light.png">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/workbench-dark.png">
  <img src="docs/assets/workbench-light.png" alt="Weave Workbench tracing pack to its two callers, manifest and labels. Each takes a different path depending on the third return value.">
</picture>

### One helper, two callers

Can a shipping manifest ignore the last value returned by `pack`? To trace the example above, run this from the source checkout or extracted bundle.

```sh
weave scan --stateless --root examples/parcels --anchor "batches.py#manifest"
```

Add `--serve --once` to view the graph. In [the parcel code](examples/parcels/batches.py), the last value is a flag. It tells `manifest` and `labels` what the numbers mean. Consider four parcels going to Elm, Elm, Pine, and Elm.

| Representation | Values | What the manifest needs |
| --- | --- | --- |
| Parcels at each stop | `2, 1, 1` | Use the counts directly. |
| Running totals | `2, 3, 4` | Subtract the previous total at each stop. |

Ignoring the flag can turn four parcels into nine. In an independent check, that shortcut got **all 728 label lists right** and **348 manifests wrong**. Taking counts from `group_stops` before the conversion passed both checks in every case.

<details>
<summary>Reproduce the comparison with Python 3.11 or later</summary>

The [test script](tools/check_discovery.py) runs the original code and both alternatives in a temporary project. It checks each label and manifest against the route.

From a Windows source build, run the check in PowerShell.

```powershell
python -B tools/check_discovery.py .\target\release\weave.exe --batches
```

In the extracted ZIP, replace `.\target\release\weave.exe` with `.\weave.exe`.

From a macOS or Linux source build, run the same check with the Unix executable.

```sh
python3 -B tools/check_discovery.py ./target/release/weave --batches
```

[How the comparison works](docs/decisions.md#what-can-the-next-reader-accept)

</details>

## Install with your agent

Open **your project** in Codex or Claude Code. Choose one prompt and paste it into a chat that can run commands. Already using Weave? [Upgrade your installation](#upgrade-a-prepared-project).

<details>
<summary><strong>Install from GitHub</strong></summary>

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

</details>

<details>
<summary><strong>Install from a verified Windows folder</strong></summary>

[Verify the download](#get-the-cli) and extract it outside your project. Give your agent the folder path with this prompt.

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

</details>

Setup adds a project-local executable and index, seven skills, and a short note in the project instructions. [Memory](docs/memory.md) is off by default. Start a new chat and ask your next coding question as usual.

[Setup options](docs/setup.md#setup-details) · [Skills only](docs/setup.md#bring-just-the-skills) · [Linked worktrees](docs/setup.md#linked-git-worktrees)

## Get the CLI

Keep the download or source checkout outside the project you want to investigate. Use the full path to the executable in place of `weave` if it isn’t on your path.

### Windows x64

1. Download the [52-r2 Windows ZIP](https://github.com/xxrgo/weave/releases/tag/52-r2). The bundle is unsigned.
2. Compare the ZIP’s SHA-256 with a trusted copy of the [release record](https://github.com/xxrgo/weave/blob/main/releases/52-r2.md) before extracting it. Check `weave.exe` against the same record before running it. Stop on any mismatch.
3. Open PowerShell in the extracted folder. Use `.\weave.exe` in place of `weave` in the examples.

For the Workbench shown above, or if you need another platform, [build from source](#build-from-source).

### Build from source

Clone [xxrgo/weave](https://github.com/xxrgo/weave) and verify its origin and commit against `main`. You’ll need Rust with 2024 edition support, a native C compiler (MSVC on Windows), Node.js 22.14 or newer, and npm. Run these commands at the source root.

```sh
npm ci --ignore-scripts
npm run check
cargo build --release --locked
```

Run `./target/release/weave` on Unix or `.\target\release\weave.exe` on Windows. Cargo bundles the [Workbench and its dependencies](docs/third-party.md) into the executable. Node.js is only needed at build time.

### Upgrade a prepared project

Use the [update prompt](docs/migrations/52-r2/update.md) in your project chat. For a replacement executable, older index, or shared installation, use the [migration prompt](docs/migrations/52-r2/migrate.md). Back up local state and coordinate all readers before refreshing a shared index. See [upgrade checks](docs/setup.md#upgrade-a-prepared-project) and [prompt history](docs/migrations/README.md).

For **Lua**, check that `weave guide project --json` reports extractor 52 and `weave languages` lists Lua. Extractor 50 could crash on Lua loops or associate a comparison with the wrong function.

## Understand the whole project

```sh
weave map --stateless --serve
```

Open the printed address, select an area, then choose **Paths → Trace this path** to follow a call. Use **Ctrl+K** or **⌘K** to search. Check **Coverage** for gaps. [Explore the project map](docs/guide.md#understand-the-whole-project).

For a narrower question, point `weave scan` at a function (`--anchor "src/billing.py#quote"`), a trace line (`--anchor src/billing.py:42`), or a directory (`--path src`). A scan can suggest a test. Run it separately to verify the behavior.

[Language packs](docs/guide.md#language-packs) cover Rust, Python, Lua, JavaScript and TypeScript (including JSX and TSX), C#, and C++. Other eligible text files are searchable by path and content.

## Guides

| I want to… | Start here |
| --- | --- |
| Follow a call or compare a proposed change | [CLI and Workbench](docs/guide.md) |
| Work with an existing coding agent | [Project setup and skills](docs/setup.md) |
| Keep a finding and revisit it when the code changes | [Memory and rechecks](docs/memory.md) |
| Decide whether a simpler design holds up | [Worked examples](docs/decisions.md) |
| Understand what Weave can and can’t infer | [Evidence model and limits](docs/architecture.md) |
| Build, test, or measure Weave | [Verification](docs/verification.md) |
