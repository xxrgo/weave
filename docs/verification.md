# Verification notes

The source checkout includes the tests and verification tools. After building Weave, you can run the checks locally without a hosted service or an architecture workspace. The optional Windows packaging step bundles the executable, license, documentation, seven portable skills, a runnable example and an integrity manifest.

## Repeat the functional checks

Use native Windows PowerShell at the source root with Rust, an MSVC C compiler, Node.js 22.14 or later and npm. The Python example and packaging tool use the standard library. The optional browser check needs Playwright for Python and its Chromium browser. The build bundles all UI assets locally. Keep the locked npm dependencies installed for offline Cargo runs.

```powershell
npm ci --ignore-scripts
npm run check
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
python -B -m unittest discover -s examples/parcels
cargo build --release --locked
python -B tools/check_discovery.py target/release/weave.exe --batches
python -B tools/check_view.py target/release/weave.exe
python -B tools/check_discovery.py target/release/weave.exe
$fixture = cargo test --locked --offline --no-run --test notebook_fixture --message-format=json | ForEach-Object { ConvertFrom-Json $_ } | Where-Object { $_.target.name -eq 'notebook_fixture' -and $_.executable }
python -B tools/check_discovery.py $fixture.executable
python -B tools/package_windows.py --portable --browser
```

The regular CLI verifies denial on a fresh checkout. For positive notebook scenarios the source tests use a separate Cargo test executable with a simulated owner and incompatible project marker. Never install the fixture. The browser check builds it offline and uses it for the retained scenarios. Run `cargo test --locked --test chat_approval --test authorization` for account isolation, stale and concurrent requests, revocation and administrator limits. These checks make no real permission changes. They cannot verify a person's identity in a chat.

The browser check defaults to Chromium. Append `--engine firefox` or `--engine webkit` to the `tools/check_view.py` command to run the same checks with those Playwright browsers installed.

The packaging tool compares every selected skill with the executable's embedded guide before assembling the archive. It then verifies archive membership, bytes and checksums, extracts into a disposable directory and exercises the CLI. The optional browser flag uses the extracted binary for live and stateless views and the source test fixture for notebook scenarios. The tool prints the path and SHA-256 of the unsigned ZIP in `dist/Builds/Windows/YYYY-MM-DD/`, using the local build date.

For a bundle intended for other people, `--portable` rebuilds offline with path mapping for Rust and the native parser. This needs cached dependencies and MSVC support for `/experimental:deterministic` and `/pathmap`. Packaging stops if a checked checkout, Cargo home or home directory path remains in the executable. Review the files separately before distribution. Without `--portable`, the tool packages the existing local release and warns about detected build paths.

## Evidence from this build

The 52-r4 verification environment uses Windows x86-64, Rust 1.100.1, Node.js 22.24.0 and Python 3.12.3. Run the full locked suite and seven separate example checks for the current revision. The browser tests support headless Chromium, WebKit and Firefox. Tests cover the following journeys.

| Journey | What was checked |
| --- | --- |
| Skill migrations | All seven guides match their installed copies and ship with the license. Explicit upgrades preserve local edits and leave other hosts’ files alone. |
| C++ data and build reports | Follow tables through quoted includes, preserve selected locations at the display limit, distinguish truncated references from invalid syntax and keep contradictory external claims separate from source resolution. |
| Owner permission | Deny notebook access after setup, check checkout identity, preserve records on revocation and require a fresh confirmation for each deletion or export. Positive cases use a simulated owner. |
| Conditional outputs | Start at a producer, a caller or a source range. Check separate first uses, renamed imports, discarded and shadowed values, unrelated diagnostics, changed helpers and loss of resolution. Compare the JSON positions and both paths in the offline view. |
| Repeated evidence | Seven similar readers share one comparison. Check that a different caller remains visible, exact lookups still work, and exhausting the branch budget preserves unrelated operations. |
| Measured replacements | Change the next reader with the same proposed replacement. Require the cited reader to match the measured call. Withhold the link on a different call, ambiguous binding or reassignment. |
| Source handoff | Project-relative symbols, owners, diagnostic positions and ranges from existing tools. No prompt or external program is required. Missing names stay scoped. Exact text remains available without a parser. |
| Ranges crossing declarations | Keep the entry unresolved and offer bounded, reusable anchors. Exclude missing names, ambiguous definitions and invalid windows. |
| Request order | Compare two inputs to a shared loop, check the later keyed write and try misleading bindings. Exercise measurements through a nested range, exact source coordinates, edits, reversions and prepared queries. |
| Composed operations | Check which unpacked result goes to the next operation. Exercise independent callers, imported suppliers, conflicting bindings and changes that leave a call in place. The offline discovery script independently checks all 1,365 generated customer orders. |
| A larger intervention | Start at either end of a call. Recognize a possible batch calculation or an early exit. Withhold misleading proposals for changing arguments, deferred work and dependent conditions. |
| State shared by different operations | Check two possible suppliers and a decision that still depends on one of them. Exercise a second effect and a separate reader through direct calls or one helper. Check conflicting writers, different receivers, source ranges, identical line numbers, changed proposals, restored evidence and prepared answers. |
| Calculation before an action | Follow an unpacked result into a return and separate receiver assignments. Check position changes, explicit arguments, strict missing-value branches, Rust variants, altered method bindings, measured calls and proposal replay. |
| Test evidence | Separate flag examples, an in-memory combined case and negative controls for dynamic inputs, aliases, mocks, ambiguous calls and foreign packages |
| Measurement limits | Exact arithmetic on reported observations, rejected invalid input, independent workloads and withdrawal after a source or fixture change |
| First ordinary request | Fresh checkout, direct JSON and terminal queries, same prompt after an edit, ordinary and exaggerated wording, diagnostic and path anchors, and evidence against apparent duplicate work |
| Experiment with zero findings | Returned fields, collection construction, direct callers, aliases, condition and loop controls, comment-only edits, changed imports, withheld inputs and offline views with and without a selected definition |
| Workload observations | Caller-specific counts, stale snapshots, invalid fields, excluded sources, missed methods, Python overrides, proposal replay and agreement between prepared and stateless runs |
| Serial bounds | Zero and full contributions, exact limits, absent and supplied targets, named observation fields, stale workloads, failed measurements and baseline-only proposal comparisons |
| Earlier decisions | A replacement can pass the first check while losing a reader's input. Tests cover consecutive calls, keyword-only signatures, redirected bindings, unrelated changes, reversion and unresolved evidence. |
| Conditional paths and bounded reads | Compare a working case and a failing case on the original path. Exercise two different input limits, unrelated slices, stale decisions and a current comparison alongside a reopened check. |
| Project executable | Explicit installation, empty search path, relocation, paths with spaces, preservation of different files and edited routing text |
| Other callers | A second field from a shared producer, opposite flags, nested conditions, control and reassignment cases in Python, Rust and TypeScript, plus a shared edit that leaves the question in place |
| Comparing representations | Distinct field names, bound calculations and decoys, first-use order, storage reuse and later copies, reading before conversion, normalization, selection, and changes to a cited alternative |
| Retained state | Saved offsets, distinct suffix readers, changed storage and bounds, method replacement and uncertain dispatch after an instance dictionary changes |
| Call identity | Calls sharing a line, destructured local names and their scopes, Rust result propagation, keyword slots, masked imports and changed selection guards |
| Named calculations | Direct initializers, object shorthand, aliases, edited fields, intervening work and changed line endings with byte-sensitive measurement snapshots |
| Reported paths | Receiver assignment and type-checking imports, omitted defaults, ambiguous Rust calls, instrumented conversions and stale observations |
| Upgrade conflicts | Edited skills and routing instructions block an explicit workflow installation before setup creates or replaces the index. An already detected conflict leaves the previous index readable. |
| No direct solution | A single observed dependency, a later exit and a per-item call yield different questions. The hook retains the decisive reference. A simple lookup and unrelated request stay quiet. |
| Continued investigation | Bidirectional call links across independent queries, shared boundaries with no static fix, precise C++ entries, rejected overloads, changed keys, scoped recovery and redacted exclusions |
| Narrow entries | Same-owner methods in 90 Rust modules, named exports, nested Rust modules, selected callback bodies, direct header declarations and the 110th call in a function |
| False positives | Unrelated same-name tests, shadowed imports, per-item collections, example drivers next to production functions, unknown receivers and unchanged helper policies, unrelated payloads, direct read comparisons, stored observations and reassignment controls |
| Credential filtering | Typed fields, empty initializers, quoted keys, inline secrets, same-file counterexamples, cache removal and proposal rejection |
| Everyday use | Short output preserves the decision, sources and saved checks. The binary supplies optional worked examples. Status distinguishes skills, project rules and hook delivery. |
| Challenges | Line movement, lost coverage and disappearance from a result set can all change evidence IDs. The original check and connected obligations remain inspectable. A changed or lost experiment can prompt a replay with no change to finding counts. |
| Report grouping | Only candidates with a common exact source, digest and premise or matching blocker need full graph construction in the grouping step |
| Project map | Fresh topology without tools, structured declarations, AEL export projection, 48 areas, batched and legacy review, stale edits, cross-area calls, test-to-operation retrieval, isolated proposals, budget fairness, failed writes and hostile labels |
| Structured entry | Prompt-free project, path, symbol and range scans in an empty process environment, exact scope and metric selection, no AEL or live hook |
| Live graph | Source-to-report links, separate caller requirements, selective rechecks after a proposal, independent index recovery and scoped traversal |
| Rechecks | One result per goal, retained failures and checks, explicit replacement, stale snapshots, missing inputs, damaged history, busy writers, unchanged original bytes, independent live questions and a retry compared with a clean rebuild |
| Alternative implementations | Equal bodies with distinct parameters, matching typed traversal surfaces, single and batch access, counterexamples |
| Work and demand | Full ordering versus a prefix, independent searches, repeated construction, queues, growing ranges, per-item waits, subset eligibility, downstream calls and missing evidence |
| Cross-task discovery | A fresh project without history, independent reports, newly requested third path, comparison with an earlier rejection, live withdrawal, inactive imported and ambiguous routes, protected delivery and checked alternatives |
| Value flow | A producer before a default, explicit zero compared with absence, a public forwarding layer with a direct peer, rejection of transformed and decorated alternatives |
| Scaling questions | Growing membership, independent joins, competing calls, return and per-item routes, explicit timing, changed-source withdrawal, ordered output and memory objections |
| Unfamiliar language | Focused C++ range loops, an unseen extension and a mixed tree. Unparsed source and test spellings remain text occurrences. The same bytes moved between a parsed, unparsed and ignored path change coverage and references appropriately. |
| Project lifecycle | First setup, repeated setup, interrupted cache, unknown future generation, same-length edits, deletions, changed ignore rules, concurrent writers and warm versus stateless parity |
| Git alternatives | Two isolated worktrees, a moved tip, duplicate tips, a cherry-pick, a revert and a deleted branch. The active branch never changes during investigation. |
| Typed relationships | Two differently worded goals share an explicit grounded premise. The changed premise reopens their questions while an independent guarantee, operation and checks survive. Similar wording and distinct evidence do not join. |
| Retention | A pre-existing v1 record round-trips unchanged. Repeated setup and identical inputs do not duplicate reports. A missing or ambiguous reference withholds current advice and leaves other observed states inspectable. |
| Browser | Loopback URL and host checks, port collision, offline reports, changed source before the first page request, injected markup treated as data and widths from 320 to 1440 pixels |
| Workbench | Stable graph positions while tracing, phone selection and inspector expansion, keyboard search, browser history, source anchors passed back to the CLI, calls inside loops, text-only evidence, goal-specific checks and retained selection when a premise changes |
| Agent onboarding | Project-only skills, consistent guide access across environments, no changes to existing Claude files, optional instruction routing, existing edits and trust files preserved, direct hook input and output, cross-turn deduplication, changed inputs and independent sessions |

The raw request “The gallery takes too long to open” returned no match on an isolated example. Following the reviewed source mapping to `open_catalog` with `--anchor` revealed two calls with one input. After the second argument changed, the same query withdrew the suggested repetition. The CLI test exercises the second lookup explicitly. This distinction matters because Weave does not run a semantic model or infer a user interface's internal vocabulary.

Codex CLI 0.178.0 listed the generated project hook as untrusted in a temporary trusted project layer. The actual configured executable was also driven directly with a local event. No hook trust was granted and no live model turn was used to establish delivery. Testing file placement and an event handler cannot establish behavior in every installed client. No project or global hook is required for the standalone examples.

With a relevant assertion and a local import, the same ordinary description identified the operation and the two scan sites. Conflicting targets, a shadowed name and misleading imports withheld that route. A separate case reached the same operation from a selected failing assertion through two thin callers. These are functional checks of the CLI and optional delivery protocol. They do not establish general natural language understanding or an improvement in agent outcomes.

## Reproduce work removal

For a short first run, add `--batches` to the discovery command. It enumerates every route of zero through five parcels over three addresses in both storage modes. The independent reference groups consecutive stops. Two shortcuts keep every label list correct and each breaks 348 of 728 manifests. Bypassing encoding for the manifest preserves both outputs. With the test fixture the same script records a pass in a temporary project, changes just the producer and checks whether the original evidence needs review. This tests input tracking and the separate behavioral check.

The same [executable checks](../tools/check_discovery.py) include a shared producer with two callers. A count-only test passed when the proposed producer dropped its rows. Export then failed. For the same immutable input, sharing the validated result reduced six conversions to three and preserved both results. Reading only the input length would have skipped rejection of a bad row. The script exercises a zero-finding scan and a [proposal with a baseline observation](architecture.md#following-a-workload).

Run `python -B tools/check_discovery.py PATH_TO_WEAVE`. The script uses its own fixed implementations in an isolated temporary project with an empty executable search path. It checks the CLI evidence, validates an in-memory proposal, compares outputs and counts calls. For a constant style, the empty case made zero calls in both versions, a single row made one call in both, and 4,096 rows made 4,096 calls versus one. A changing style produced different output, so the same optimization was rejected. This is a controlled example of one decision. It does not measure elapsed time, agent behavior or token savings.

The same command checks a second temporary project. The list search used 32,640 and 130,816 equality calls for 256 and 512 distinct values. With identical values it used 255 and 511. A temporary set needed zero equality calls on the distinct keys in this example and 255 and 511 on identical keys. Hashing and allocation are outside these counts. The check compares ordered object identity, includes pre-existing duplicates and rejects the set for unhashable list values. The proposed indexed implementation withdraws the discovery without changing the live source.

The third example starts with three entry points sharing one default. It saves independent checks for the first two without a common premise ID. The third task retrieves both. Two in-memory replacements each withdraw the finding. The fixed replay runs the example functions and verifies the order of results for a zero quantity, a missing count and two previews. The original returns `[1, 1, 1, 5]`. Dropping the default gives `[0, None, 0, 5]` and breaks the second case. A missing-only default returns `[0, 1, 0, 5]`. The script runs its own example code only. Weave does not execute project code.

The fourth example starts at a caller and finds an existing index by code alongside a misleading index by zone. The caller needs the first matching object. Both a direct substitution and a version that reverses the input to the index remove the repeated search question. A separate oracle checks ordering and object identity across all 1,093 sequences of length zero through six over three codes. Direct substitution fails 1,077 cases. Reversing the plain list preserves first-match order on every case. When the index changes to omit inactive ports, 1,092 cases fail. The rescan removes that alternative and keeps the caller's recorded requirement. The experiment assumes reversible lists and hashable string keys.

The fifth example starts at a recovery screen and follows three imports into a journal. A same-named function in another subsystem is an intentional distraction. A prepared scan recovers a retained decision about pending writes. Redirecting an import drops that decision. Changing the journal reopens it. The check compares the public operation against an independent expectation on all 1,093 sequences of up to six events drawn from two committed values and one pending value. Returning the final row fails 364 times. Walking backward succeeds on all tuples, fails all the one-shot iterators and overlooks a malformed earlier row. A forward pass with one retained value accepts both representations and preserves the tested errors.

The sixth example loads a mode-dependent scheduling rule as temporary input, then saves it on an isolated checkout. A same-named unrelated function never receives the rule. A proposed edit to the test changes its reference only in the proposal. Applying the delay to all requests breaks three manual requests. Preserving the difference between automatic and manual requests passes all twelve cases.

The seventh example starts from zero findings. A display label collapses null and blank into one value. The harness checks the JSON round trip and the existing display separately across six cases. Exporting the label fails the first requirement. Changing the shared conversion fails the second. Exporting before the conversion preserves both. A same-named function in another module never supports the comparison. The CLI tests in `tests/experiment.rs` cover source selection and abstention. The browser check compares the question, test and cited locations with JSON, including after a proposed change.

`cargo test --locked --test map_import --test map_resolution --test eligibility` exercises both AEL projections, missing ownership fields, inherited restrictions, wildcard membership, overlap, configuration conditions, numeric units, file and component bindings, legacy migration, counterexamples to counter detection and disambiguated Rust references. The Workbench tests include a long area list, a second page of contracts, conditional rules, purposes, restricted dependencies and errors.

## Large project maps

Run `cargo test --locked --test graph_scale --test atlas` and `cargo test --locked --bin weave both_exhaustion`. The map tests compare every endpoint in a known 8,500-link inventory before and after setup. Separate tests force exhaustion of candidate and link budgets and verify that later areas retain a turn. The storage tests count the header in the byte limit and reject a changed payload between checksum validation and decode.

The browser suite follows a Python import past a same-named alternative, then changes the import and checks the new target. It also runs that small disposable example independently. The selected source changes with the result, from 8 to 9. A second case traces a callee originally outside the first page of neighbors, reloads, then expands to the other calls. Turning the call layer off and on keeps the same card positions after zooming.

For a larger manual comparison, run both builds on separate disposable copies of the same revision. Record `setup --json`, `status --json`, graph size, process peak memory and `map --json` separately. Generate `map --html` outside the project. Find the final file in a large area and follow a specific edge through to its source line. Check `coverage.excluded`, `skipped_calls` and unresolved bindings even when all admitted files were reused. Large generated source trees can consume several GiB of memory before the saved graph reaches 512 MiB.

## Testing a complete design

`tools/check_discovery.py` runs eight combinations of a producer, validator and publisher, including every partial change. An independent oracle checks the answer, failure, visible output and a retry on the same sink. Among 728 inputs per combination, an iterator alone failed all 728 including the retry. Adding incremental validation still left 665 errors. Delaying publication fixed those errors. Rejecting the first bad reading immediately would hide 301 later input failures. The script also measures peak traced Python allocations on 100,000 readings for the original, both changed readers, and the full change. The workload uses integer totals and an in-memory sink. This demonstrates a conditional rejection in a controlled example. It cannot establish how often an agent finds a better design.

`cargo test --locked --test conditional_design --test future_design --test decision_routes --test rechecks` covers joint proposals, independently selected roots, scope, ambiguity, reported decisions, changed bindings, saved checks and erasure. The tests follow one declaration across 13 steps in both directions, check a secondary reader and test, and exercise a main project with 64 small linked roots and edits. They reject stale observations after a linked edit and check restoration. The unit tests compare routes and follow-up combinations with exhaustive enumeration on small inputs, a 128-change cycle and deliberately incomplete wide searches.

The same suite checks Python, Rust and TypeScript callers that compute an input the next operation never mentions again. Reassignment, dynamic reads, ambiguous targets, changed arguments and zero observed calls are counterexamples. A hit is a reason to vary the input and inspect the next reader. It cannot establish that the calculation is disposable.

## Work per investigation

Run `cargo test --locked --bin weave refresh_tests` for deterministic checks on a disposable 16-file, 543-byte Python checkout. The query asks to improve a quote calculation. Its two callers initially suggest reuse. Changing the peer removes that lead. A proposed edit that calls the calculator twice produces a repeated-work finding. Tests compare reports with fresh stateless scans, normalizing only the mode.

| Operation | Source reads | Source bytes read | Source files classified and hashed | Files compared byte for byte |
| --- | ---: | ---: | ---: | ---: |
| Previous prepared query or comparison | 32 | 1,086 | 32 | 0 |
| Prepared query in a fresh process | 32 | 1,086 | 16 | 16 |
| Unchanged prepared task reload | 16 | 543 | 0 | 16 |
| Reload after one same-size edit | 32 | 1,086 | 1 | 32 |
| Comparison with one proposed replacement | 32 | 1,086 | 16 | 16 |

The previous implementation validated the second pass by reconstructing inputs and comparing digests. On this fixture it built 16 line indexes per ordinary query and 32 per comparison. The current query needs line offsets in one 72-byte source. A reload reuses those offsets and skips decoding the unchanged index. The same-size edit reclassifies and hashes the changed 65-byte file and shares the other 15 documents. A comparison keeps the same live selection for both answers and checks the baseline after both.

Counts cover successful live source reads at the file adapter. They exclude the supplied proposal, directory and ignore metadata, project files such as the index and notebook, and Git operations. The index itself is still read and checksummed on reload. The checks measure work on this fixture and establish no wall-time improvement.

## Earlier process-cost sample

These are observations from the development build immediately after bounded concurrent input reads were added. Later changes to parsing, records, the Workbench and project onboarding were functionally tested. The table is not a timing of those later revisions.

The optional `tools/bench.py` harness creates new disposable, non-Git Python projects, invokes the compiled release executable as a fresh process for every command, and checks that a warm query and a same-length edit agree with clean stateless answers. An unmeasured warm-up trial precedes the recorded trials. Fixture generation, compilation and any agent or host are excluded. No OS cache was flushed. Setup follows the first stateless query on each new tree, so it can benefit from OS caches. Short samples and synthetic inputs limit generalization.

| Median wall time including process startup | 121 files, 134,726 bytes, 5 trials | 1,001 files, 1,127,366 bytes, 3 trials |
| --- | ---: | ---: |
| First stateless task | 42.94 ms | 350.38 ms |
| Setup after the task | 25.66 ms | 127.09 ms |
| Prepared task | 16.95 ms | 83.38 ms |
| One edited source | 19.01 ms | 96.78 ms |
| Unrelated substantive lookup | 16.76 ms | 84.47 ms |
| Acknowledgment bypass | 5.22 ms | 5.37 ms |
| Direct quiet hook invocation | 6.81 ms | 6.63 ms |
| Direct evidence hook invocation | 17.56 ms | 86.67 ms |

The machine used an Intel Core i9-14900KF. The quiet hook wrote zero bytes. A matched direct hook wrote 667 bytes in that fixture. Workload, antivirus scanning, storage, project size, active branches and host startup all affect cost. No comparison of agent productivity, token savings or accepted outcomes is implied.

## Optional inputs

The Git history checks create their own temporary repositories. The architecture import tests use fixtures. If you work on a project that maintains its own architecture declarations, see [how to supply a map](decisions.md#map-a-decision-to-a-subsystem).
