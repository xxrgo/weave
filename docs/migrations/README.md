# Weave update and migration prompts

Open a chat in the project you want to update. Copy **one** prompt from the target release and tell the agent where to find the trusted build if it is not already available. These prompts work across projects, languages, editors and operating systems.

| Use | Copy this prompt | Print from the target CLI |
| --- | --- | --- |
| Refresh a working installation or check whether it needs a migration | [Update Weave](52-r5/update.md) | `weave guide update` |
| Replace an older executable, change index generations, coordinate several readers or recover a mixed installation | [Migrate Weave](52-r5/migrate.md) | `weave guide migrate` |

For a first installation use `weave guide init`. The update prompt switches to migration if the inventory requires it. The guides print text and make no project changes. Add `--json` for the prompt, its revision and the extractor generation. No plugin or notebook is necessary.

## Prompt history

| Revision | Target | Prompts | What to check |
| --- | --- | --- | --- |
| 52-r5 | Extractor 52 | [Update](52-r5/update.md) · [Migration](52-r5/migrate.md) | Refresh the seven skills and their MIT licenses together. Preserve local edits. Analysis and index format are unchanged from 52-r4. |
| 52-r4 | Extractor 52 | [Update](52-r4/update.md) · [Migration](52-r4/migrate.md) | Refresh all seven skills in `.agents/skills`. Existing Claude files stay untouched. The index format and analysis are unchanged from 52-r3. |
| 52-r3 | Extractor 52 | [Update](52-r3/update.md) · [Migration](52-r3/migrate.md) | Check the refreshed Workbench and optional source excerpts. The index format, limits and seven skills match 52-r2. |
| 52-r2 | Extractor 52 | [Update](52-r2/update.md) · [Migration](52-r2/migrate.md) | Update readers together for the larger selection and graph. Check the offline Workbench and a known source path. |
| 52-r1 | Extractor 52 | [Update](52-r1/update.md) and [Migration](52-r1/migrate.md) | Rebuild older indexes for caller reads after ordering and Lua resolution. Refresh weave-init for linked worktrees. |
| 51-r1 | Extractor 51 | [Update](51-r1/update.md) · [Migration](51-r1/migrate.md) | Lua loops in executable scripts. Rebuild older indexes to discard misplaced function comparisons. No skill changes. |
| 50-r1 | Extractor 50 | [Update](50-r1/update.md) · [Migration](50-r1/migrate.md) | Lua syntax and module bindings. Coordinate readers before rebuilding older indexes. No skill changes. |
| 49-r2 | Extractor 49 | [Update](49-r2/update.md) · [Migration](49-r2/migrate.md) | Account permission can be reviewed in chat. Update all clients and the init and task guides in both hosts. Preserve existing scope and history. No skill was retired. |
| 49-r1 | Extractor 49 | [Update](49-r1/update.md) · [Migration](49-r1/migrate.md) | Five language packs, C++ data navigation, seven skills, owner-controlled memory and a separate inventory of additional skill entries. No bundled skill was retired. |

The first number identifies the index generation. The revision distinguishes instructions issued for that generation. Earlier versions may share the same CLI version string. Compare the archive and executable SHA-256 values with a trusted release record before running a downloaded build. A source build can have a different digest. Verify its source revision and locked build separately.

This history records **issued instructions**. It cannot establish which projects migrated. Record the observed before and after state in the target project's own handoff. Keep local paths, private evidence and approvals out of these shared prompts.
