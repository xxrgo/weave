# Set up Weave with your agent

[Weave](../README.md) · [Installation](#install-with-your-agent) · [Skills](#bring-just-the-skills) · [Worktrees](#linked-git-worktrees) · [Upgrades](#upgrade-a-prepared-project)

The [install prompts](../README.md#install-with-your-agent) keep a private copy of the executable so future chats can use it without a global installation. If Weave is already on your path, `weave setup --instructions` installs the skills and project instructions and prepares the index without copying the executable. For guidance alone, `weave teach` installs the same project instructions and skills without preparing an index or configuring a hook. Memory requires a separate owner decision.

## Install with your agent

Open **the project you want to work on** in your coding agent. Choose the [first-install prompt](../README.md#install-with-your-agent) for your source. If you already use Weave here, [check the upgrade instructions](#upgrade-a-prepared-project) first.

Weave uses [MITNC-1.0](../LICENSE). Section 2(c) preserves independent developers’ choice of tools.

Setup adds a local index, a project copy of Weave if requested, skills and a short note in your project instructions. [Memory](memory.md) is optional and off by default. You can skip it and still use Weave. Start a fresh chat in the same project and ask your next coding question as usual.

## On the next ordinary request

Ask in your own words. An explanation might turn on the one condition that changes the answer. A review might find a sequence that breaks two individually correct features. A working fix can reveal a much simpler design. A typo still needs just a correction.

The [task skill](../skills/weave-task/SKILL.md) asks the agent to open the skill that could change a decision. For an open-ended improvement, it also reserves a second look once there is a working result. The agent compares that result against a way around the remaining limit, even when a scan offers no lead.

For example, a fix for a failed retry can make reopening reliable while every ordinary launch still feels slow. Keep the fix. Check how soon someone can use the app, including the first action where deferred work might cause a stall.

| When this happens | Try this question | Skill |
| --- | --- | --- |
| Can I undo this import? | Should later edits survive? | [Reframe](../skills/weave-reframe/SKILL.md) |
| Every design copies the same data | Could a different representation make copying unnecessary? | [Invent](../skills/weave-invent/SKILL.md) |
| Each part works in isolation | What happens on a retry after a partial success? | [Systems](../skills/weave-systems/SKILL.md) |
| An experiment failed | What did it actually rule out? | [Unblock](../skills/weave-unblock/SKILL.md) |
| The fix works | With what we know now, would we build it this way? | [Further](../skills/weave-further/SKILL.md) |

## Bring just the skills

Each directory under `skills/` has a standalone `SKILL.md`. Copy the directories you want into `.agents/skills/` or your compatible agent’s project skill directory. Put a copy of [LICENSE](../LICENSE) beside each `SKILL.md`. Keep the frontmatter and preserve local edits. If your agent does not discover skills, point it to the guide directly. The guides work without a parser, model service, AEL or the Weave executable. With the executable, `weave guide systems` prints the same skill.

A manual copy makes skills discoverable. For the automatic reminder, use the authorized installer or include the following note once in project instructions. Keep local policies intact.

> Read weave-task for project questions and decisions. Open the skill that fits the choice. Reuse evidence or run a trusted weave scan (--anchor for known code). Continue if unavailable.
> For open-ended improvements, plan a second look at the original goal. After a good result, read and apply weave-further. Test a way around the remaining limit before settling. Keep routine fixes simple. Use weave-init for setup.

Check what reaches a fresh session in the working directory. If the project has no source yet, start from one interaction, constraint or example. Use scans when there is something to investigate.

## Setup details

In PowerShell, set `$weave` to the full path of the executable you [verified or built](../README.md#get-the-cli). Run these commands from the project you want to prepare.

```powershell
& $weave setup
& $weave guide init
& $weave guide task
& $weave status
```

1. **Prepare the index.** Setup builds a private `.weave/` directory for this checkout. Repeating setup reuses matching facts. A normal query automatically reconciles changed, renamed, deleted and untracked inputs. No refresh command is required.
2. **Investigate the project.** The [initialization workflow](../skills/weave-init/SKILL.md) guides the existing agent through entry points, a failure path, assumptions, earlier attempts and objections. The agent may record that work with `finish-init --snapshot HASH --path source --path check`. This is a caller report, never a trust grant. No opportunity quota applies.
3. **Check delivery separately.** The [ordinary task workflow](../skills/weave-task/SKILL.md) uses the question at hand and follows a relevant source reference when available. `setup --skills` installs all seven skills with their licenses in `.agents/skills`. `status` reports installed skills and project instructions separately. Only a real task can confirm that the host used them.

Preview the short project instruction with `weave guide project`. Where project instruction edits are authorized, `weave setup --instructions` adds a marked block to `AGENTS.md` and any existing `AGENTS.override.md`. It can update an intact earlier block. It preserves surrounding text and refuses edited blocks. Weave leaves other hosts’ files alone. Review project changes before sharing them. No global configuration or trust settings are changed.

If the next session has no `weave` on its path, you can explicitly install a private copy of the trusted executable. From the intended project root in PowerShell, with permission for both changes, run

```powershell
& $weave setup --instructions --local-cli
.\.weave\weave.exe scan --stateless
```

Use `./.weave/weave` on Unix. The copy is optional and uses one executable's worth of disk space. A different existing file stops installation. Review it before an upgrade. Moving the original bundle leaves the copy usable. Moving a checkout does **not** transfer its notebook identity. Use a stateless read there. A file's presence never establishes trust. Check a fresh ordinary task to see whether your agent actually used the workflow.

An explicit `setup --codex` adds a project-only Codex `UserPromptSubmit` handler. It passes a bounded data summary, never a blocking decision. Review the executable path and project configuration first. The host separately requires hook trust. A configured command alone cannot prove live delivery. `weave unhook` removes the matching unedited entry. See [delivery and privacy](architecture.md#delivery-and-privacy) and the [Codex hooks reference](https://developers.openai.com/codex/hooks/).

## Linked Git worktrees

A new worktree may contain the project note while lacking installed skills or a private index. Run `weave guide init` with the verified executable from that worktree, even when your agent cannot see the setup skill. Check the active root and installation scope there. Keep each checkout's private state and permissions separate. A read-only `weave scan --stateless` works before setup.

## Upgrade a prepared project

Copy the [update prompt](migrations/52-r4/update.md) into your project's chat. For an older index, replacement CLI or shared installation, use the [migration prompt](migrations/52-r4/migrate.md). Both work in any project. Print them from the trusted target executable with `weave guide update` and `weave guide migrate`. The [prompt history](migrations/README.md) tracks revisions separately from installations.

This build uses extractor generation **52**. Check the executable's hash and `weave guide project --json` before replacing a client. Back up local state and instructions. Update all clients of an index together, including any editor integration. An old client can refuse a newer graph. Use `scan --no-refresh` to inspect existing project evidence without publishing a graph, or `--stateless` to skip all project state.

Use `setup --instructions` to rebuild the index and refresh recognized skills and managed instructions. Plain `setup` only prepares the index. Use `teach` for guidance alone. An edited managed guide stops installation. A different local executable needs a separate, verified replacement. Saved reports remain on disk and require [owner permission](decisions.md#a-private-trial-for-one-checkout) to read or update.

### Upgrading from 52-r3 or earlier

Back up local guidance and repeat the install at its original scope. The seven guides now include license metadata. An explicit skill install refreshes recognized copies in `.agents/skills` and places the license beside each guide.

Weave no longer installs skills in `.claude/skills` or manages `CLAUDE.md`. Existing copies, instructions and imports stay as they are. You can keep using the tools you choose. For a manual installation, copy the guides and [license](../LICENSE) to your agent’s skill directory.

Check `status --json` on a prepared project. `project_skills` describes the set in `.agents/skills`. The `skill_review.additional_entries` list names other Weave entries there. Preserve local changes and check discovery in a fresh session.

Explicit workflow installation checks for existing skill and instruction conflicts before preparing the index. If someone edits a file during setup or a later write fails, inspect the reported error and the current project state before retrying.
