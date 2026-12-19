---
name: weave-init
description: Set up Weave in a project, check what reaches the agent or refresh project knowledge when requested.
---

Use the intended project root and a trusted executable. Respect existing instructions, approvals and storage limits. Preview the project note with `weave guide project`.

For an existing installation, read the target release's `weave guide update`. Use `weave guide migrate` when replacing clients or changing index generations. Check both skill roots and the active instructions before and after. Preserve unrecognized entries. Never infer permission to delete a file from its name.

For ordinary ongoing work, with permission for local files and indexing, run `weave setup --instructions`. This prepares the private index, installs the skills for Codex and Claude Code and adds the note. Add `--local-cli` only for an approved private executable copy. Use it from the root as `.\.weave\weave.exe` on Windows or `./.weave/weave` elsewhere.

- Guidance alone with project instructions uses `weave teach`. It leaves the index and hooks alone.
- `weave setup --skills` prepares the index and installs skills without the note. Plain `weave setup` prepares only the index.
- Without the executable, the individual skill directories work in a compatible host. With no project writes, use `weave scan --stateless` if available.

Preserve local edits and stop on installation conflicts. Check both the skills and instructions from a fresh session in the directory people use. Overrides can hide the note. A listing shows availability. Only actual use shows which skill the agent chose. Report what you verified and stop for a setup request. No hook or trust change is required.

Setup leaves memory off unless the owner has already authorized this checkout. Check `weave memory status`. Only a person in a separate administrator console may approve, expand or revoke scope or confirm deletion or export. Never request elevation or approve on their behalf. With memory off or a read-only task use `--stateless`. See `weave guide checks` for a private trial.

## When asked to investigate the project

Start with an ordinary user action. Trace its entry, a failure and the next reader. Use `weave map --path file` or `weave map --gaps` for context. Follow existing AEL contracts where present. With project state allowed, inspect `weave memories --json` before retaining anything.

With permission, keep decisions worth reopening via `weave remember` with `--at`, a real check and the condition that would change the decision. Record only actual reviews via `weave finish-init --snapshot HASH --path file` using a current `weave status --json` snapshot. Verify later retrieval from a fresh process. See `weave guide checks` for architecture input, experiments and rechecks.
