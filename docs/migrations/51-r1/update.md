Update Weave in the active project to 51-r1, extractor 51. Preserve the installation scope, project instructions and permissions. Follow the project's rules.

1. Identify the checkout, normal chat directory and clients that use this index. Before refreshing it, inventory the executable paths and hashes, index generation, skills in both hosts, instruction blocks, overrides, settings and hooks.
2. Verify the target against a trusted distribution record or a verified source revision and locked build. Check that `weave guide project --json` reports 51-r1 and extractor 51 and that `weave languages --json` lists Lua.
3. For a binary replacement, shared index or older generation, follow this build's `weave guide migrate`. Extractor 50 could crash on Lua loops or save an incorrect comparison. Any older prepared index needs rebuilding, even in projects without Lua.
4. Otherwise back up affected files outside the checkout and verify the copies. Preserve edited and unrelated files. Use `teach` for guidance alone, `setup` for the index alone, `setup --skills` for indexed skills or `setup --instructions` for a full installation. No bundled skill changed or retired since 50-r1.
5. Compare the inventories, check effective guidance in a fresh session and verify a representative stateless scan against source. Repeat setup at the same scope to check stability. If verification fails, restore this update's changes from the backup and recheck the prior installation.

Report versions, checks, conflicts and recovery location. Preserve notebook identity and history. Do not change memory permissions, trust or hooks, edit application code, commit or push.
