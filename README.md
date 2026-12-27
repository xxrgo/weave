<h1 align="center">
  <a href="https://tryweave.dev/"><img src="docs/assets/weave.svg" alt="Weave" width="360"></a>
</h1>

<p align="center">
  <strong>What else could this change break?</strong><br>
  Seven skills for your coding agent and a local CLI to trace the code.
</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-MIT-blue.svg" alt="License: MIT"></a>
</p>

<p align="center">
  <strong><a href="https://tryweave.dev/">tryweave.dev</a></strong> ·
  <a href="https://tryweave.dev/docs/">Docs</a> ·
  <a href="https://tryweave.dev/docs/agents/">For agents</a> ·
  <a href="#install-with-your-agent">Agent setup</a> ·
  <a href="#the-seven-skills">Skills</a> ·
  <a href="#get-the-cli">CLI</a> ·
  <a href="#guides">Guides</a>
</p>

> [!WARNING]
> **Weave is in early development.** This public repository may lag behind ongoing work. Commands, skills and file formats may change between releases. Check the [release notes](https://github.com/xxrgo/weave/releases) before upgrading.

## Start with a small change

Say you’re building a one-page site with your coding agent.

> Keep my contact form draft if I refresh the page.

Saving every keystroke handles the refresh. It can also bring back a message you already sent. Weave’s [Systems skill](skills/weave-systems/SKILL.md) prompts your agent to check what happens after you hit Send. **Keep the draft on failure. On success, clear only the version you sent.**

Choose **Edit mid-send** in the [interactive draft example](https://tryweave.dev/#skills). The first message goes through and your newer text stays in the form.

[Use one skill on its own](docs/setup.md#bring-just-the-skills) or [install all seven](#install-with-your-agent). Ask for changes in your own words. Your agent edits the code and runs the checks.

## Quick start

[Get the CLI](#get-the-cli) and run this from a project root. Weave reads the code locally without running it. The scan needs no account, model or project setup.

```sh
weave scan --stateless --serve
```

Open the printed URL to explore the Workbench. Reload to see edits. Press **Ctrl+C** to stop, or leave off `--serve` for terminal output.

### One helper, two callers

In Weave’s own code, [`refresh`](src/workspace.rs#L615) and [`consistent`](src/workspace.rs#L622) both call [`check_selection`](src/workspace.rs#L585). Could we skip the second check?

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/assets/graph-dark.png">
  <source media="(max-width: 600px)" srcset="docs/assets/graph-light.png">
  <source media="(prefers-color-scheme: dark)" srcset="docs/assets/workbench-dark.png">
  <img src="docs/assets/workbench-light.png" alt="The Weave Workbench shows refresh and consistent calling check_selection. The Inspector highlights the call at line 622, where consistent passes false for retry.">
</picture>

The first caller allows a retry. The second checks whether the files changed again **during** that retry. Skip the last check and the agent can get an answer about code that’s already out of date.

[Replay the test across 151 files](https://tryweave.dev/#replay) · [Explore the sample Workbench](https://tryweave.dev/workbench/)

To follow the example, run this in a [source checkout](#build-from-source) with the current build.

```sh
weave scan --stateless --anchor "src/workspace.rs#check_selection" --serve --include-source
```

Select either caller and press **T** to trace its path. A dashed line marks a name match. Check the source and [run the test](src/refresh_tests.rs#L151) before trusting the proposed shortcut.

```sh
cargo test --locked --bin weave editing_scope_during_query
```

`--include-source` embeds nearby lines in the page. Only use it for code you can include in the report. [How the Workbench handles source](docs/guide.md#compare-and-inspect) · [Try a smaller Python example](docs/decisions.md#what-can-the-next-reader-accept)

## The seven skills

Each skill is a short guide that works with or without the CLI. With the CLI, your agent can follow callers, compare a proposed edit and cite exact files and lines.

Use the skills with your preferred tools under the [MIT license](LICENSE).

| Skill | When it helps |
| --- | --- |
| [Task](skills/weave-task/SKILL.md) | Start with an ordinary request and choose what would count as a working result. |
| [Reframe](skills/weave-reframe/SKILL.md) | “Undo import” could also erase later edits. Decide which changes to keep. |
| [Systems](skills/weave-systems/SKILL.md) | Follow a change across callers, retries or saved state. |
| [Unblock](skills/weave-unblock/SKILL.md) | When two explanations fit a bug, find a check that separates them. |
| [Invent](skills/weave-invent/SKILL.md) | When every proposed fix still copies the same data, look for a way to avoid the copy. |
| [Further](skills/weave-further/SKILL.md) | Keep the working fix and compare it with a different approach to the remaining problem. |
| [Init](skills/weave-init/SKILL.md) | Set up a project and verify what a fresh agent session can see. |

## Install with your agent

Open **your project** in your coding agent. Choose one prompt and paste it into a chat that can run commands. Already using Weave? [Upgrade your installation](#upgrade-a-prepared-project).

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
to confirm that "guide project --json" reports 52-r5 and extractor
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

1. Download the [52-r5 Windows ZIP](https://github.com/xxrgo/weave/releases/tag/52-r5). The bundle is unsigned.
2. Compare the ZIP’s SHA-256 with a trusted copy of the [release record](https://github.com/xxrgo/weave/blob/main/releases/52-r5.md) before extracting it. Check `weave.exe` against the same record before running it. Stop on any mismatch.
3. Open PowerShell in the extracted folder. Use `.\weave.exe` in place of `weave` in the examples.

The Windows bundle includes the Workbench shown above. For another platform, [build from source](#build-from-source).

### Build from source

Clone [xxrgo/weave](https://github.com/xxrgo/weave) and verify its origin and commit against `main`. You’ll need Rust with 2024 edition support, a native C compiler (MSVC on Windows), Node.js 22.14 or newer, and npm. Run these commands at the source root.

```sh
npm ci --ignore-scripts
npm run check
cargo build --release --locked
```

Run `./target/release/weave` on Unix or `.\target\release\weave.exe` on Windows. Cargo bundles the [Workbench and its dependencies](docs/third-party.md) into the executable. Node.js is only needed at build time.

### Upgrade a prepared project

**Upgrading from 52-r4?** Use the new executable to refresh the seven skills and their license files at your existing installation scope. Review any local edits first.

**Upgrading from 52-r3 or earlier?** Replace the old executable and [refresh your skills](docs/setup.md#upgrading-from-52-r3-or-earlier). The installer now targets `.agents/skills` and leaves existing host-specific installations alone.

Use the [update prompt](docs/migrations/52-r5/update.md) in your project chat. For a replacement executable, older index, or shared installation, use the [migration prompt](docs/migrations/52-r5/migrate.md). Back up local state and coordinate all readers before refreshing a shared index. See [upgrade checks](docs/setup.md#upgrade-a-prepared-project) and [prompt history](docs/migrations/README.md).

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

## License

Weave is available under the [MIT License](LICENSE). [Third-party components](docs/third-party.md) retain their own licenses.
