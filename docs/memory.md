# Memory and rechecks

[Weave](../README.md) · [What persists](#what-survives-a-restart) · [Save a finding](#keep-a-finding-and-revisit-it) · [Recheck](#close-a-recheck) · [Related goals](#trace-an-opportunity-across-goals)

## What survives a restart

A prepared checkout keeps a rebuildable source index in `.weave/graph.v1`. Explicitly retained investigation reports are separate in `.weave/records.v1.json`. A new scan joins the current locations to the most recent applicable evidence for each intent. A changed source, premise or test can require a recheck without changing independent guarantees. Select a linked goal in the offline Workbench to see its intent, architecture, behavior, reasoning and checks. Select the live investigation to trace back.

**Memory is off by default.** Ask your agent to enable memory in the current checkout. Review the scope it shows and reply “approve” in chat. Choose `alternatives` for blocked ideas or `reports` for broader evidence and rechecks. The agent can apply the decision for your OS account without an administrator prompt. Ask it to turn memory off to revoke access and keep history.

Check `weave memory status`. Weave trusts the agent to relay your decision and cannot authenticate the chat itself. An administrator restriction takes precedence. Each deletion or explicit export still needs separate owner confirmation. See [owner review and trust limits](decisions.md#a-private-trial-for-one-checkout).

Setup alone cannot know why a decision was made. An authorized agent can retain it with `remember`. Ordinary queries never automatically record a prompt, turn a suggestion into a decision or certify a test. Stateless operation bypasses all project storage.

## Keep a finding and revisit it

Run these PowerShell examples from the source or bundle root. Set `$weave` to the [verified executable](../README.md#get-the-cli). The example checkout needs its own setup and explicit owner approval for the `reports` scope before you can save findings. Check the scope in that checkout. Each report needs an independent check.

```powershell
$sample = 'examples/parcels'
& $weave setup --root $sample
& $weave memory status --root $sample
```

Once the owner has authorized reports for this example checkout, record and inspect the finding.

```powershell
& $weave remember 'share booking and quotation' --root $sample --at checkout.py:book_shipping --test test_checkout.py:test_denied_before_weighing --blocker 'booking rejects unverified accounts first' --alternative 'share only the rate calculation' --caveat 'priority pricing differs' --revisit 'booking policy moves' --check 'try an unverified zero-weight booking'
& $weave ask 'Review the booking boundary' --root $sample --anchor checkout.py
& $weave memories --root $sample --json
& $weave impact --root $sample
```

Use `--at path`, `--at path:12-17`, `--at path:@unique_text` or `--at path:symbol`. Repeat `--at` and `--test` for up to eight total anchors. A changed input reopens the check. A missing or ambiguous anchor withholds the conclusion. `impact` follows explicit links between goals and a shared premise, even if the reasons are worded differently. An unlinked exact report match is labeled separately. `forget ID` removes one record.

For a retained serial observation, use `remember` with `--split-ms` or `--serial-ms`, one timed `--at` and at least one `--test` workload reference. Cite the build and workload inputs and supply the pre-measurement `--snapshot HASH` to reject a stale submission. Changing a cited input withdraws the calculation. Ordinary retrieval uses the newest observation for a given goal, source, measure and workload. Older observations remain available by record ID.

When a check depends on a producer and its next reader, inspect the actual calls. With permission, `remember --watch-handoff file#caller` plus a goal, `--at` and `--test` can track their resolved definitions through import changes. Include separate sources for controlling settings and indirect dependencies. A reminder means the check needs to run again. Use the same independent check on a combined proposal, including each caller's next read or retry. [How to choose the check](decisions.md#carry-evidence-forward)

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

A proposal that changes just `rates.py:carrier_rate` reopens the two questions while leaving the separate operation and test inputs intact. An unchanged assertion is still only a reference until someone runs the check. See [how the typed links work](architecture.md#four-foundations).
