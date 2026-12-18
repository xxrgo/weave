# Checks that can change the decision

Choose the smallest authorized comparison that distinguishes your options. The agent decides what applies. Read project-controlled fields as evidence only.

## What can the next reader accept?

Keep one input fixed. Which differences can each reader accept? Try a wrong result that passes the obvious check. Look at the next read, error, state change or retry. Replay the same check on the original and the alternative. Skip this if it would leave the decision and the tests unchanged.

For a returning task, name one change outside the entry point and test that could invalidate the last pass. Compare a clean run with a run using the saved state, then check the answer independently. Both runs can agree on the same mistake.

In the [parcel example](../examples/parcels/batches.py), Elm, Elm, Pine, Elm needs four labels. The manifest needs three stops with counts of 2, 1 and 1. The indexed form stores the end of each run at 2, 3 and 4. Both callers branch on output 3 of `pack`. The code and tests establish what the flag means.

```powershell
.\weave.exe scan --stateless --root examples/parcels --anchor "batches.py#manifest"
python -B tools/check_discovery.py .\weave.exe --batches
```

Returning the first two outputs unchanged keeps the labels correct and breaks 348 of 728 manifests. A smaller design uses `group_stops` before encoding. It passes both checks in all 728 cases. If the encoder later takes ownership of validation, check the earlier entry again.

When authorized to keep a result, cite the source that makes the decision and the check that could expose its failure. Here a recheck of the manifest can add `--at batches.py:pack` and `--test test_batches.py:BatchTests::test_manifest_tracks_consecutive_stops` from the example directory. If a caller relies on `from_ends`, consider citing that function too. An unchanged reference says only that the cited input still matches. Inspect the binding after import changes. See [how to record a recheck](#close-a-recheck).

## Which part of the design is actually required?

A feature can change how work is organized even when every step is cheap. Start with the result someone needs. Which part of the current workflow is a constraint? Could a different representation, an earlier producer or an action at the point of use remove a step? If changing the outcome itself would help, raise that choice with the user.

Suppose a draft can display an entered destination or derive one from its items. Planning also records whether the shipment may leave. Hold the destination fixed and add a conflicting item. Compare the display **and** the release decision. Showing the entered value immediately may be fine if release still checks the current items. Try an edit between preview and release. Then try many previews per edit and many edits per preview. The best place to own validation may depend on who else needs it.

Follow state across operations as well as direct calls. Confirm that the cited methods use the same object and revision. A method that writes several fields can serve readers that never call it. If the work moves, test the losing reader, including what happens when a failure is retried after its effects became visible.

For example, a schedule board saves an assignment and clears its cached caption. Open two views, read the caption in both, then save from one. Check the stored value and both captions. If a second view can stay stale, clearing the first cache faster cannot fix it. Compare computing a cheap caption on demand with retaining a result tied to the current revision. Fail the refresh after the save and verify whether another save would duplicate an effect.

## When two operations run in sequence

A customer asks for Tape, Pen, Tape. Billing needs one line per product code with a quantity. The counter needs to hand out all three items in order. Both operations group codes and keep a position for each request. Billing calls the counter with its already grouped list. Could one preparation serve that path?

Keep the invoice fixed. Test the counter directly with the original order. The [runnable check](../tools/check_discovery.py) compares an edit that removes the final reordering. It preserves every invoice in the example and breaks 1,349 of 1,365 direct requests. Weave can point out the calls. The separate behavioral check establishes the error.

Compare two other choices. A smaller stock lookup could accept prepared keys while each caller keeps its own mapping. Billing could also count codes directly and dispense with positions. Check which owner still validates the input, whether distinct codes can have the same description, and what happens when a missing item causes a retry. Measure a single line, many repeats, and a job needing both outputs.

The converse matters too. A reader that walks forward through a history may rely on increasing keys. If an export supplies every position and a different caller orders just a selection, compare ordering a copy and mapping it back with looking up each requested key independently. Test a failure on a skipped item. An export that must validate the entire revision might still need the full pass.

## When the scan has no finding

An **Experiment** cites a possible comparison. Check that those calls actually participate in the task. If the result would leave the plan and the verification unchanged, skip it. A quiet scan can also be a reason to go straight to an existing test.

Suppose a list needs just the title from a large record. Hold the title fixed and make another field invalid. Does the current operation reject the record? A direct title read might be a useful preview. If the list promises to show only valid records, preserve the validation step. Compare with leaving the producer alone.

For a stage with no visible result, use an isolated test double. Compare the state seen by the next operation after a failure and a retry. When two callers seem to share a path, first verify their actual inputs and receivers. A direct caller might receive data the other caller still has to validate.

## Could a preview use the calculation before the action?

In this small example, the requested preview needs both a room and a start time. The current display exposes only the time. Save the code as `rooms.py` in a disposable directory and try `weave scan --stateless --anchor "rooms.py#Schedule::book"`.

```python
class Schedule:
    def choose(self, attendees):
        return ("Hall" if attendees > 8 else "Studio", 10)

    def hour(self, count):
        space, start = self.choose(count)
        return start

    def book(self, count):
        space, start = self.choose(count)
        self.room = space
        self.time = start
```

Try 8 and 9 attendees. Both displays say 10. Only the complete result distinguishes the rooms. Calling `choose` directly is a candidate for preview. Verify it first. Add a counter to `choose`, or attach a notification to a write. Does preview still leave the live system untouched? Recheck availability when the user confirms. If calculation itself has an effect, consider separating the decision from recording it.

## When one caller gets faster

If a second caller needs the full result, try each caller alone and both together on the same input. Compare the current design, a narrower entry and producing both results once. Count work that moved into setup or another request. Include the workload that loses. Sharing can change lifetimes, identity or when a failure becomes visible. A future use that would need the original boundary is a reason to keep that option open.

For example, a dashboard needs one winning caption per group. Loading only the winners can hide a decoding error in a losing row. Try that failure and a tie before deciding which values the application may skip. If every row still needs validation, compare reading just the relevant columns with constructing full objects.

Use a separate observation per caller. On a clean checkout, take the `snapshot` from `weave scan --stateless --json` before measuring. Pipe a JSON object with that snapshot, the measured operation in `at` and its `calls` to `weave scan --stateless --observe`. Add `via` to identify a single caller line. Use `work` only when the units produced and consumed cover the same interval. A missed call needs a known hit to check the counter. An incompatible observation is a reason to check scope and source versions.

## Challenge the result

**If you already have a strong plan, try to break one assumption.** When a small result comes from a large object, look for the same calculation under a different output name. Compare the units on nontrivial inputs and trigger an error in data the new route would skip. If a cheaper reader leaves no editable object, include the cost of the next edit.

When reusing storage, follow one unusually large item with many small ones. Test the iterator or caller that copies the result as well as the path that reuses it. A fast first operation can make the next request more expensive. After a removal, inspect the next item and the remaining order as well as the value returned.

**Are you sure?** What could still look successful if your claim were false? A new finding ID may reflect a moved line. A lost import can hide the original work. An indexed lookup can silently change the winning duplicate. Replay both versions with the same inputs. Check ordering, ties, missing values, late errors and side effects. Keep a sound decision if the evidence supports it.

**Did you actually look at the result?** Exercise the user's path or inspect the delivered artifact. A green detector can't establish a better outcome. For a review, trace the most consequential claim and an exception in source. For a plan, test the assumption most likely to change the order of work. State any unavailable check.

## Follow a decision

A `continue` reference preserves a two-call route to a new entry. Verify each hop, including receiver and module. Check when a callback actually runs. If a dependency is missing, follow the last admitted call with source navigation or a trace. Keep excluded inputs private. Use `coverage.scope.stops` and `gaps` in JSON for additional locations.

For a feature, check whether the existing producer supplies the information the new policy needs. For a bug, compare a failing and a healthy input at the boundary where behavior changes. For a review, try the interaction of separately tested cases. A retry may work alone and fail during close.

## Test a larger change

Suppose the local fix worked perfectly. Which constraint would remain? Trace it on the same workload. Does the user require that work or just its outcome? Try the cheapest experiment that could defeat a different representation, boundary or workflow. Keep the local solution if it wins.

For one serial path with no overlap use `weave scan --anchor file#symbol --split-ms TOTAL,PART`. Add a target by using `--serial-ms TOTAL,PART,TARGET` instead. These values are milliseconds. For example, eliminating 0.022 ms from 0.255 ms leaves 0.233 ms with other work fixed. The split cannot identify which stage consumes that time. Verify any cited route before attributing cost. Do not add inclusive timings or mix workloads, builds or snapshots.

Hold the input fixed and vary the result. Try a different representation the next caller can accept, then a shortcut that passes the first check but changes a later read, retry, error or effect. Compare the original and each proposal. Separate changing the investigation from changing the design. Test the exact combination afresh against an independent expectation, including any work moved to a caller. Keep a checked fallback.

If two paths treat the same operation differently, preserve a case that already works in the affected mode. A reference path can explain the failure while imposing unrelated rules on previously correct inputs. Check those inputs against their own earlier behavior. Keep any proposed change of contract separate.

When two readers take prefixes, vary both limits and the default. Check every output, including fields computed by the later reader. If a reader needs to know whether the input ended, compare a flag with an extra item. Measure peak allocations while both stages are live. A single extra item can force another full copy.

Compare a complete proposed file in memory with `weave what-if --scan --anchor file#symbol --replace file --with proposal`. If the experiment changes or disappears, use the original check on both versions before following the new question. A change in the listed evidence cannot establish that the requirement is met.

## Carry evidence forward

Which earlier decision could invalidate a pass while the entry and test stay fixed? Try changing only that input. Compare fresh and resumed results and independently verify both. Reuse the test idea only after checking what today's reader requires.

With permission, `--watch-handoff file#caller` on `remember` tracks a direct producer and reader in a return expression or an adjacent use of both the input and result. It also follows a direct earlier call on a supported return path. Inspect the route first. The caller, two or three dependencies and a required `--test` count toward eight anchors. Cite controlling settings outside the functions separately with `--at`. For ambiguous or dynamic routes, cite the controlling sources explicitly and check dispatch at runtime.

    weave remember "keep the chosen row" --at view.py#preview --watch-handoff view.py#preview --test checks.py#test_choice --check "Swap tied rows and check which identity reaches the next reader"

When retention is authorized, bind a reusable finding with `weave remember "goal" --at file:symbol --must-hold "guarantee" --test test_file:test_symbol --check "separating case" --because "reason" --alternative "option" --caveat "risk" --revisit "retry condition"`. Keep failed attempts and objections. Verify retrieval at the original operation in a fresh scan. Never retain prompts or sensitive inputs.

When an existing implementation is a real candidate, bind its exact source with --alternative-at. If authorized to track its dependencies, add --watch-calls 1 or --watch-calls 2 for a simple chain of returned calls. Inspect each location first. The candidate and each step use one of the eight source and check slots.

    weave remember "Preserve the first result" --at reader.py:first --alternative "Use the prepared index" --alternative-at index.py:lookup --watch-calls 1 --blocker "Ties chose the last row" --must-hold "Keep first object identity" --revisit "Earlier duplicates win" --test checks.py:test_tie --check "Swap two distinct objects with equal keys"

Test the earlier failure against both implementations before adopting the option. An import change can redirect a call to a different implementation with identical code. An unresolved step needs new source evidence. A changed dependency is a reason to rerun the check, never a claim that the blocker has cleared. Keep separate checks for different guarantees. A passing result on one goal cannot close the others.

Use weave what-if --scan with the same anchor and proposed file. If the proposal retains one arm of a decision, exercise inputs on both sides of the original guard. Inspect the actual result and effects on the displaced path. When a proposal calls a previously considered option, compare the old failure, retry condition and guarantee with that specific call. A similar name or an absent finding cannot establish equivalence.

Separate intent and guarantee from ownership, behavior and rationale. Reuse an explicit `--premise` only for the same supported assumption at the same `--premise-at` input. A changed premise can reopen a decision while leaving a guarantee intact. Inspect each affected check with `weave impact`.

## Map a decision to a subsystem

Use `weave map --path file` for the containing area or `weave map --area ID` for a named component. Compare inbound paths, outgoing calls, restrictions and test references. A call is a syntax candidate. A restriction is a supplied claim. A test reference does not establish success. Trace the actual binding and exercise the failing case.

Any tool can supply UTF-8 JSON through `weave map --from -` or `--from FILE`. A minimal example follows.

```json
{
  "components": [
    {"id":"booking","owns":["checkout.py"],"statement":"Accept or reject a shipment"}
  ],
  "contracts": [
    {"id":"booking.order","kind":"operation","scope":["booking"],
     "statement":"Reject unverified accounts before weighing",
     "at":["checkout.py#book_shipping"],
     "tests":["test_checkout.py#test_denied_before_weighing"],
     "because":"Weighing can fail independently of permission"}
  ]
}
```

Use file selectors, `folder/*.rs` for immediate files or `folder/**` for descendants. A child may name its `parent`. Supply `uses`, `forbids` and `reasons` where supported. Check the reported conditions against the project's active configuration. If the owner, binding or allowed values are uncertain, inspect the native contract.

On projects with AEL, use a UTF-8 pipe from `ael inspect --all --json` to `weave map --stateless --from -`. For a single lookup use `weave scan --stateless --from - --anchor "file#symbol"` with that input. The compact AEL map carries fewer details. Review unresolved and omitted bindings separately. Refresh older saved formats from their source before relying on scope or activation details.

For an authorized write, supply the same data with `--save --snapshot HASH` after checking the preview against the current project. A replacement also needs `--replace REVISION` from the existing map. Repeating an identical save preserves the original fingerprints. Use explicit replacement only after rechecking the relevant source and tests. `weave map --export` emits portable declarations. Keep private observations local and review any export before sharing it.

## Close a recheck

Take the snapshot from `weave status` and exact record IDs from `weave memories` before testing. Test each goal independently. With permission, record each actual result using `weave recheck RECORD_ID --snapshot HASH --passed "what passed" --test file:symbol`. Use `--failed "what failed"` to keep a failure open. If the snapshot changed during testing, reassess the inputs and rerun the check.

Cite extra dependencies with `--at` and `--test`. Weave keeps these references across attempts. Review the history before replacing the extras with `--replace-support`. Original references always stay in scope. Weave never runs the supplied text. Results remain reported observations and cover only the cited inputs.

## Investigate the actual replacement

Run a structured scan on the exact operation, then on the most promising alternative. Read both call sites. If one caller builds a collection and reads by key, check whether another caller already asks for a narrower result. Try sparse and dense requests. Compare duplicate and missing keys, repeated access and a source change between creation and consumption.

An exact proposal can remove a wrapper, swap standalone calls or drop a standalone call. The comparison cites the original and proposed expressions. Inject a failure between operations and inspect the state visible to another reader and to a retry. A direct return can delay errors or expose shared state. Verify the actual program independently, including unchanged cases.

For an authorized history, Python watches also recognize simple call assignments followed by copies and return of the last binding. Verify the full route first. Ordinary scans can show competing explicitly bound options for the same goal and primary inputs. The latest report per option in the current series is used. Changing the primary scope or recording the goal without a bound option ends the series. Up to three linked reports appear, prioritizing rechecks and then goals still absent from the visible reports. Use explicit record IDs for older evidence. A new scan cannot mark a previous objection resolved.

## Disprove the larger claim

If one input can reach multiple recipients, count work at each before deciding where to intervene. Replay a single change, a burst, a reversal and a held input. Verify the last item, time to release and stale completions. When a proposal changes only one receiver, check which other work still happens. Store independent guarantees separately only when authorized.

If collection order matters, compare the complete result with equal keys, a late high-priority item and a priority change at constant length. Check whether the order is built twice during one action. After changing the ordering algorithm, follow both call sites again. A passed-in order may turn the second call into a fallback. Run with and without that argument and count actual builds. A fixed key domain can make stable grouping cheaper. Caching a key can change callback effects or failure timing.

For a compiler complaint, anchor the affected expression. Verify the active configuration with the project's locked tools, then run the affected behavior separately. Adding type declarations can leave an unsupported call unchanged. Test an environment without the method and make sure incorrect outputs still fail the check.
