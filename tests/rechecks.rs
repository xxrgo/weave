//! Explicit check results can retire a reminder. The original experiment
//! and its source fingerprints remain separately inspectable.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn invoke(root: &Path, args: &[&str], body: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
fn run(root: &Path, args: &[&str], body: &str) -> Value {
    let result = invoke(root, &[args, &["--json"]].concat(), body);
    assert!(
        result.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}
fn get(root: &Path, args: &[&str]) -> Value {
    run(root, args, "")
}
fn snapshot(root: &Path) -> String {
    get(root, &["status"])["snapshot"].as_str().unwrap().into()
}
fn raw(p: &Path, name: &str) -> Vec<u8> {
    fs::read(p.join(".weave").join(name)).unwrap()
}
fn checks(p: &Path) -> Vec<u8> {
    raw(p, "rechecks.v1.json")
}
fn first(r: &Value) -> &Value {
    &r["findings"][0]
}
fn none(r: &Value) {
    assert_eq!(r["findings"], json!([]), "{r}")
}
fn record(p: &Path, who: &str) -> String {
    get(
        p,
        &[
            "remember",
            who,
            "--intent-id",
            who,
            "--at",
            &format!("jobs.py:{who}"),
            "--premise",
            "revision",
            "--premise-at",
            "rules.txt:1",
            "--test",
            &format!("test_jobs.py:test_{who}"),
            "--must-hold",
            &format!("retain {who} order"),
            "--blocker",
            "revision changes can invalidate the queue",
            "--because",
            "delivery identities must survive restarts",
            "--alternative",
            "keep a journal",
            "--check",
            &format!("restart during {who}"),
        ],
    )["id"]
        .as_str()
        .unwrap()
        .into()
}
fn mark(p: &Path, id: &str, reason: &str) -> Value {
    get(
        p,
        &[
            "recheck",
            id,
            "--snapshot",
            &snapshot(p),
            "--passed",
            reason,
        ],
    )
}
const APP: &str = "def send(x): return x\n\ndef drain(x): return x\n";
const CHECKS: &str = "def test_send(): assert True\n\ndef test_drain(): assert True\n";
fn prepare(p: &Path) -> (String, String) {
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    fs::write(p.join("rules.txt"), "positional\nunrelated\n").unwrap();
    none(&get(p, &["scan", "--stateless"]));
    assert!(!p.join(".weave").exists());
    get(p, &["setup"]);
    let a = record(p, "send");
    let b = record(p, "drain");
    fs::write(p.join("rules.txt"), "persistent\nunrelated\n").unwrap();
    (a, b)
}
#[test]
fn closing_a_shared_recheck_requires_independent_checks_and_keeps_the_original_reports() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let (a, b) = prepare(p);
    let notebook = raw(p, "records.v1.json");
    let initial = get(p, &["scan"]);
    assert_eq!(first(&initial)["kind"], "shared", "{initial}");
    let graph = raw(p, "graph.v1");
    let one = mark(p, &a, "send replay preserved order");
    assert_eq!(one["result"], "passed");
    assert_eq!(one["standing"], "reported");
    assert_eq!(one["record_id"], a);
    assert_eq!(graph, raw(p, "graph.v1"));
    let partial = get(p, &["scan"]);
    assert_eq!(
        partial["findings"].as_array().unwrap().len(),
        1,
        "{partial}"
    );
    assert_eq!(first(&partial)["record_id"], b);
    assert_eq!(first(&partial)["standing"], "recheck");
    assert_eq!(first(&get(p, &["impact"]))["record_id"], b);
    let first_check = checks(p);
    assert_eq!(mark(p, &a, "send replay preserved order")["id"], one["id"]);
    assert_eq!(checks(p), first_check);
    mark(p, &b, "drain recovered all outstanding jobs");
    none(&get(p, &["scan", "--limit", "5"]));
    none(&get(p, &["impact"]));
    none(&get(p, &["scan", "--stateless"]));
    assert_eq!(notebook, raw(p, "records.v1.json"));
    let info = get(p, &["status"]);
    assert_eq!(info["agent_initialization"]["changed_records"], 0);
    assert_eq!(info["agent_initialization"]["rechecked_records"], 2);
    let archive = get(p, &["memories"]);
    let saved = &archive["records"][0];
    assert_eq!(saved["record"]["id"], a);
    assert_eq!(saved["record"]["alternative"], "keep a journal");
    assert_eq!(saved["state"], "rechecked");
    assert_eq!(saved["original_state"], "changed");
    assert_eq!(
        saved["rechecks"][0]["observation"],
        "send replay preserved order"
    );
    let report = get(p, &["ask", "--anchor", &a]);
    assert_eq!(first(&report)["standing"], "reported");
    assert_eq!(first(&report)["recheck"]["state"], "current");
    assert_eq!(
        first(&report)["foundations"]["reasoning"]["premise"]["state"],
        "changed"
    );
    assert!(!report.to_string().contains("drain recovered"));
    let printed = invoke(p, &["ask", "--anchor", &a], "");
    assert!(
        String::from_utf8(printed.stdout)
            .unwrap()
            .contains("send replay preserved order")
    );
    let live = get(p, &["scan", "--anchor", "jobs.py#send"]);
    assert_eq!(first(&live)["connections"][0]["standing"], "reported");
    assert_eq!(first(&live)["connections"][0]["recheck"]["id"], one["id"]);
}
#[test]
fn independent_inputs_reopen_only_their_owner_even_in_a_proposal() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let (a, b) = prepare(p);
    mark(p, &a, "first check passed");
    mark(p, &b, "second check passed");
    fs::write(p.join("rules.txt"), "persistent\nother text\n").unwrap();
    fs::write(p.join("third.txt"), "extra\n").unwrap();
    none(&get(p, &["scan"]));
    let baseline = checks(p);
    let changed = CHECKS.replace("test_send(): assert True", "test_send(): assert 1");
    let proposed = run(
        p,
        &["what-if", "--scan", "--replace", "test_jobs.py"],
        &changed,
    );
    none(&proposed["before"]);
    let after = &proposed["after"];
    assert_eq!(after["findings"].as_array().unwrap().len(), 1, "{proposed}");
    assert_eq!(first(after)["record_id"], a);
    assert_eq!(first(after)["standing"], "recheck");
    assert!(first(after)["summary"].as_str().unwrap().contains("check"));
    assert_eq!(first(after)["recheck"]["state"], "changed");
    assert_eq!(checks(p), baseline);
    none(&get(p, &["scan"]));
    fs::write(
        p.join("jobs.py"),
        APP.replace("drain(x): return x", "drain(x): return 0"),
    )
    .unwrap();
    let live = get(p, &["scan"]);
    assert_eq!(first(&live)["record_id"], b, "{live}");
    assert_eq!(first(&live)["recheck"]["state"], "changed");
    fs::write(p.join("jobs.py"), APP).unwrap();
    none(&get(p, &["scan"]));
    fs::write(p.join("rules.txt"), "other\nother text\n").unwrap();
    let both = get(p, &["scan"]);
    assert_eq!(first(&both)["shared"]["goal_count"], 2, "{both}");
    assert_eq!(first(&both)["standing"], "recheck");
    fs::write(p.join("rules.txt"), "persistent\nother text\n").unwrap();
    none(&get(p, &["scan"]));
    fs::write(
        p.join("test_jobs.py"),
        CHECKS.replace("test_send", "test_gone"),
    )
    .unwrap();
    let missing = get(p, &["scan"]);
    assert_eq!(missing["status"], "partial");
    assert!(!missing.to_string().contains("first check passed"));
    assert_eq!(
        get(p, &["status"])["agent_initialization"]["unresolved_records"],
        1
    );
    assert_eq!(checks(p), baseline);
}

#[test]
fn an_old_snapshot_a_group_id_or_missing_evidence_cannot_close_a_report() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let (a, _) = prepare(p);
    let previous = snapshot(p);
    let broad = get(p, &["scan"]);
    let group = first(&broad)["id"].as_str().unwrap();
    fs::write(p.join("rules.txt"), "different\nunrelated\n").unwrap();
    let now = snapshot(p);
    let original = raw(p, "records.v1.json");
    for args in [
        vec![&a[..], "--snapshot", &previous, "--passed", "too late"],
        vec![group, "--snapshot", &now, "--passed", "both passed"],
        vec!["send", "--snapshot", &now, "--passed", "guess"],
        vec![
            &a,
            "--snapshot",
            &now,
            "--passed",
            "empty",
            "--test",
            "not-here.py:test",
        ],
        vec![&a, "--snapshot", &now, "--passed", " "],
        vec![&a, "--snapshot", &now, "--passed", "yes", "--failed", "no"],
        vec![&a, "--snapshot", &now],
        vec![&a, "--passed", "no snapshot"],
    ] {
        let out = invoke(p, &[&["recheck"][..], &args].concat(), "");
        assert!(!out.status.success(), "{args:?}");
        assert!(!p.join(".weave/rechecks.v1.json").exists());
    }
    fs::write(p.join("jobs.py"), format!("{APP}\ndef send(x): return x\n")).unwrap();
    let out = invoke(
        p,
        &[
            "recheck",
            &a,
            "--snapshot",
            &snapshot(p),
            "--passed",
            "ambiguous",
        ],
        "",
    );
    assert!(!out.status.success());
    assert!(!p.join(".weave/rechecks.v1.json").exists());
    assert_eq!(raw(p, "records.v1.json"), original);
}

#[test]
fn extra_sources_and_checks_are_watched_without_certifying_a_timing() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for (file, body) in [
        ("main.py", "def run(x): return x\n"),
        ("library.py", "def run(x): return x\n"),
        ("suite.txt", "workload A\nunchanged\n"),
        ("guard.txt", "stable\n"),
    ] {
        fs::write(p.join(file), body).unwrap();
    }
    get(p, &["setup"]);
    let saved = get(
        p,
        &[
            "remember",
            "batch time",
            "--at",
            "main.py:run",
            "--test",
            "suite.txt:1",
            "--serial-ms",
            "100,20,75",
            "--check",
            "measure one batch",
        ],
    );
    let id = saved["id"].as_str().unwrap();
    assert!(first(&get(p, &["ask", "--anchor", id]))["time_bound"].is_object());
    fs::write(p.join("suite.txt"), "workload B\nunchanged\n").unwrap();
    get(
        p,
        &[
            "recheck",
            id,
            "--snapshot",
            &snapshot(p),
            "--passed",
            "outputs still agree",
            "--test",
            "guard.txt:1",
            "--at",
            "library.py#run",
        ],
    );
    none(&get(p, &["scan"]));
    let r = get(p, &["ask", "--anchor", id]);
    assert_eq!(first(&r)["standing"], "reported");
    assert!(first(&r).get("time_bound").is_none());
    assert_eq!(
        first(&r)["recheck"]["evidence"].as_array().unwrap().len(),
        4
    );
    let r = get(p, &["scan", "--anchor", "main.py#run"]);
    assert!(first(&r)["connections"][0].get("time_bound").is_none());
    let old = checks(p);
    fs::write(p.join("library.py"), "def run(x): return 0\n").unwrap();
    assert_eq!(first(&get(p, &["scan"]))["standing"], "recheck");
    fs::write(p.join("library.py"), "def run(x): return x\n").unwrap();
    none(&get(p, &["scan"]));
    fs::write(p.join("guard.txt"), "stale\n").unwrap();
    let current = get(p, &["scan"]);
    assert_eq!(first(&current)["recheck"]["state"], "changed");
    let text = String::from_utf8(invoke(p, &["scan"], "").stdout).unwrap();
    assert!(
        text.contains("guard.txt:1") && text.contains("changed_check"),
        "{text}"
    );
    fs::remove_file(p.join("guard.txt")).unwrap();
    let current = get(p, &["scan"]);
    assert_eq!(current["status"], "partial");
    assert_eq!(first(&current)["standing"], "recheck");
    assert_eq!(first(&current)["recheck"]["state"], "unresolved");
    assert_eq!(checks(p), old);
}

#[test]
fn keep_failures_and_prior_passes_but_only_the_latest_attempt_is_active() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("queue.py"), "def peek(x): return x\n").unwrap();
    fs::write(p.join("check.txt"), "empty queue\n").unwrap();
    get(p, &["setup"]);
    let note = get(
        p,
        &[
            "remember",
            "peek",
            "--at",
            "queue.py:peek",
            "--blocker",
            "empty",
            "--check",
            "exercise empty input",
        ],
    );
    let id = note["id"].as_str().unwrap();
    let hash = snapshot(p);
    assert!(
        !invoke(
            p,
            &["recheck", id, "--snapshot", &hash, "--passed", "no anchor"],
            ""
        )
        .status
        .success()
    );
    let report = |flag: &str, result: &str| {
        get(
            p,
            &[
                "recheck",
                id,
                "--snapshot",
                &hash,
                flag,
                result,
                "--test",
                "check.txt:1",
            ],
        )
    };
    report("--passed", "empty is handled");
    none(&get(p, &["scan"]));
    report("--failed", "second run crashed");
    for r in [
        get(p, &["scan"]),
        get(p, &["impact"]),
        get(p, &["ask", "--anchor", id]),
    ] {
        assert_eq!(first(&r)["standing"], "recheck", "{r}");
        assert_eq!(first(&r)["recheck"]["result"], "failed");
        assert!(first(&r)["summary"].as_str().unwrap().contains("failed"));
    }
    report("--passed", "empty is handled");
    none(&get(p, &["scan"]));
    let mem = get(p, &["memories"]);
    let history = mem["records"][0]["rechecks"].as_array().unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[1]["result"], "failed");
    assert_ne!(
        history[0]["id"], history[2]["id"],
        "attempts separated by a failure need distinct IDs"
    );
    get(p, &["forget", id]);
    assert_eq!(get(p, &["memories"])["records"], json!([]));
    assert!(
        !String::from_utf8(checks(p))
            .unwrap()
            .contains("second run crashed")
    );
    let again = get(
        p,
        &[
            "remember",
            "peek",
            "--at",
            "queue.py:peek",
            "--blocker",
            "empty",
            "--check",
            "exercise empty input",
        ],
    );
    assert_eq!(again["id"], id);
    assert_eq!(get(p, &["memories"])["records"][0]["rechecks"], json!([]));
}
#[test]
fn a_corrupted_or_newer_history_never_silences_or_overwrites_a_reminder() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let (a, b) = prepare(p);
    mark(p, &a, "replay OK");
    mark(p, &b, "replay OK");
    let notebook = raw(p, "records.v1.json");
    let original = checks(p);
    let bad = String::from_utf8(original.clone())
        .unwrap()
        .replace("replay OK", "edited");
    for data in [
        bad.as_str(),
        "not json",
        r#"{"version":9,"entries":[],"checksum":"no"}"#,
    ] {
        fs::write(p.join(".weave/rechecks.v1.json"), data).unwrap();
        let r = get(p, &["scan"]);
        assert_eq!(r["status"], "partial", "{r}");
        assert_eq!(first(&r)["standing"], "recheck");
        assert!(!r.to_string().contains("edited"));
        assert!(
            !invoke(
                p,
                &[
                    "recheck",
                    &a,
                    "--snapshot",
                    &snapshot(p),
                    "--passed",
                    "attempt"
                ],
                ""
            )
            .status
            .success()
        );
        assert!(!invoke(p, &["forget", &a], "").status.success());
        assert_eq!(checks(p), data.as_bytes());
        assert_eq!(raw(p, "records.v1.json"), notebook);
        none(&get(p, &["scan", "--stateless"]));
    }
    fs::write(p.join(".weave/rechecks.v1.json"), original).unwrap();
    none(&get(p, &["scan"]));
}

#[test]
fn rechecking_a_prior_objection_does_not_suppress_a_live_question() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src = "def pick(xs): return sorted(xs)[0]\n";
    fs::write(p.join("core.py"), src).unwrap();
    fs::write(p.join("tests.txt"), "ties\n").unwrap();
    get(p, &["setup"]);
    let report = get(
        p,
        &[
            "remember",
            "ordering",
            "--at",
            "core.py:pick",
            "--test",
            "tests.txt:1",
            "--check",
            "replay ties",
            "--blocker",
            "order",
        ],
    );
    let id = report["id"].as_str().unwrap();
    fs::write(
        p.join("core.py"),
        src.replace("sorted(xs)", "sorted(xs, reverse=True)"),
    )
    .unwrap();
    let fresh = get(p, &["scan", "--stateless"]);
    let recheck = mark(p, id, "passed on ties");
    let live = get(p, &["scan"]);
    assert_eq!(first(&live)["kind"], "demand");
    assert_eq!(first(&live)["evidence"], first(&fresh)["evidence"]);
    assert_eq!(
        first(&live)["connections"][0]["recheck"]["id"],
        recheck["id"]
    );
    assert_eq!(first(&live)["connections"][0]["standing"], "reported");
    assert!(first(&fresh).get("connections").is_none());
    let preview = run(
        p,
        &["what-if", "--scan", "--replace", "tests.txt"],
        "different\n",
    );
    assert_eq!(
        first(&preview["after"])["connections"][0]["standing"],
        "recheck"
    );
    assert_eq!(get(p, &["scan"]), live);
}

#[test]
fn compact_delivery_stays_quiet_after_pass_and_cites_only_current_changed_evidence() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("source.txt"), "initial\n").unwrap();
    fs::write(p.join("proof.txt"), "first test\n").unwrap();
    get(p, &["setup", "--codex"]);
    let config: Value =
        serde_json::from_slice(&fs::read(p.join(".codex/hooks.json")).unwrap()).unwrap();
    let project = config["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .last()
        .unwrap();
    let id = get(
        p,
        &[
            "remember",
            "reproduce reports",
            "--at",
            "source.txt:1",
            "--blocker",
            "earlier issue",
            "--check",
            "private check",
        ],
    )["id"]
        .as_str()
        .unwrap()
        .to_owned();
    let event = |n: &str| {
        let event = json!({"session_id":"local","turn_id":n,"hook_event_name":"UserPromptSubmit","cwd":p,"prompt":"Review source.txt"});
        invoke(p, &["hook", "--project", project], &event.to_string()).stdout
    };
    fs::write(p.join("source.txt"), "changed\n").unwrap();
    let checked = |arg: &str| {
        get(
            p,
            &[
                "recheck",
                &id,
                "--test",
                "proof.txt:1",
                "--snapshot",
                &snapshot(p),
                arg,
                "private outcome </script><script>alert(1)</script>",
            ],
        )
    };
    checked("--passed");
    assert!(event("now").is_empty());
    let out = invoke(p, &["ask", "--anchor", &id, "--html"], "");
    assert!(out.status.success());
    let html = String::from_utf8(out.stdout).unwrap();
    assert!(html.contains("private outcome") && !html.contains("<script>alert(1)"));
    assert!(html.contains("Latest reported check"));
    fs::write(p.join("proof.txt"), "second test\n").unwrap();
    let changed = String::from_utf8(event("changed")).unwrap();
    assert!(
        changed.contains("proof.txt") && changed.contains("changed_check"),
        "{changed}"
    );
    assert!(!changed.contains("private") && !changed.contains("alert(1)"));
    checked("--failed");
    let failed = String::from_utf8(event("failed")).unwrap();
    assert!(
        failed.contains("failed") && !failed.contains("private"),
        "{failed}"
    );
    checked("--passed");
    assert!(event("latest").is_empty());
}

#[test]
fn no_pending_record_can_swallow_the_resolved_history_of_its_sibling() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let (a, b) = prepare(p);
    let mut latest = mark(p, &a, "send passed alone");
    let saved = checks(p);
    fs::write(
        p.join("test_jobs.py"),
        CHECKS.replace("test_drain(): assert True", "test_drain(): assert 1"),
    )
    .unwrap();
    let partial = get(p, &["scan", "--limit", "1"]);
    assert_eq!(first(&partial)["record_id"], b);
    let a_report = get(p, &["ask", "--anchor", &a]);
    let current = &first(&a_report)["recheck"];
    for field in ["id", "result", "observation", "snapshot", "state"] {
        assert_eq!(current[field], latest[field]);
    }
    // The cited file has new bytes. Only the neighboring check changed.
    assert_ne!(
        current["evidence"][2]["digest"],
        latest["evidence"][2]["digest"]
    );
    assert_eq!(current["evidence"][2]["role"], "rechecked_check");
    assert_eq!(checks(p), saved);
    mark(p, &b, "drain passed separately");
    none(&get(p, &["scan"]));
    // A return to the original recorded content still differs from the last tested one.
    fs::write(p.join("rules.txt"), "positional\nunrelated\n").unwrap();
    let reopened = get(p, &["scan"]);
    assert_eq!(first(&reopened)["shared"]["goal_count"], 2, "{reopened}");
    let shared = &first(&reopened)["shared"];
    assert!(shared["checked_digest"].is_string());
    assert_ne!(shared["checked_digest"], shared["recorded_digest"]);
    let printed = String::from_utf8(invoke(p, &["impact"], "").stdout).unwrap();
    assert!(
        printed.contains("weave recheck") && printed.contains(&snapshot(p)),
        "{printed}"
    );
    latest = mark(p, &a, "send passed at restored revision");
    assert_eq!(first(&get(p, &["scan"]))["record_id"], b);
    mark(p, &b, "drain passed at restored revision");
    none(&get(p, &["scan"]));
    assert_eq!(first(&get(p, &["ask", "--anchor", &a]))["recheck"], latest);
}

#[test]
fn failed_check_is_not_hidden_in_an_unchanged_shared_group() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let (a, b) = prepare(p);
    fs::write(p.join("rules.txt"), "positional\nunrelated\n").unwrap();
    let out = get(
        p,
        &[
            "recheck",
            &a,
            "--snapshot",
            &snapshot(p),
            "--failed",
            "restart lost a job",
        ],
    );
    assert_eq!(out["state"], "current");
    for cmd in ["impact", "scan"] {
        let r = get(p, &[cmd, "--limit", "1"]);
        assert_eq!(first(&r)["record_id"], a, "{r}");
        assert_eq!(first(&r)["standing"], "recheck");
        assert_ne!(first(&r)["record_id"], b);
    }
}

#[test]
fn a_busy_writer_or_lost_index_does_not_drop_a_passed_check() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let (a, b) = prepare(p);
    mark(p, &a, "send survived");
    mark(p, &b, "drain survived");
    let history = checks(p);
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(p.join(".weave/writer.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    let busy = invoke(
        p,
        &[
            "recheck",
            &a,
            "--snapshot",
            &snapshot(p),
            "--failed",
            "another writer",
        ],
        "",
    );
    assert!(!busy.status.success());
    assert_eq!(checks(p), history);
    drop(lock);
    fs::write(p.join(".weave/graph.v1"), b"torn").unwrap();
    none(&get(p, &["scan"]));
    assert_eq!(history, checks(p));
    let moved = APP.replace("def send", "\n\ndef send");
    fs::write(p.join("jobs.py"), moved).unwrap();
    none(&get(p, &["scan"]));
    assert_eq!(history, checks(p));
}

#[test]
fn follow_up_checks_keep_support_until_it_is_explicitly_replaced() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let (a, b) = prepare(p);
    mark(p, &b, "drain survived");
    fs::write(p.join("replay.txt"), "recovery\n").unwrap();
    get(
        p,
        &[
            "recheck",
            &a,
            "--snapshot",
            &snapshot(p),
            "--passed",
            "recovered once",
            "--test",
            "replay.txt:1",
        ],
    );
    let next = mark(p, &a, "recovered twice");
    assert_eq!(next["evidence"].as_array().unwrap().len(), 4);
    fs::remove_file(p.join("replay.txt")).unwrap();
    let history = checks(p);
    for args in [vec!["scan"], vec!["scan", "--anchor", "jobs.py#send"]] {
        let result = get(p, &args);
        assert_eq!(result["status"], "partial", "{result}");
        assert!(result.to_string().contains("replay.txt:1"), "{result}");
    }
    let again = invoke(
        p,
        &[
            "recheck",
            &a,
            "--snapshot",
            &snapshot(p),
            "--passed",
            "dropped check",
        ],
        "",
    );
    assert!(!again.status.success());
    assert_eq!(checks(p), history);
    let fixed = get(
        p,
        &[
            "recheck",
            &a,
            "--snapshot",
            &snapshot(p),
            "--replace-support",
            "--passed",
            "covered by the original test",
        ],
    );
    assert_eq!(fixed["evidence"].as_array().unwrap().len(), 3);
    none(&get(p, &["scan"]));
    assert_eq!(
        get(p, &["memories"])["records"][0]["rechecks"]
            .as_array()
            .unwrap()
            .len(),
        3
    );
    fs::write(p.join("replay.txt"), "superseded\n").unwrap();
    none(&get(p, &["scan"]));
    fs::write(p.join("rules.txt"), "new\nunrelated\n").unwrap();
    assert_eq!(first(&get(p, &["scan"]))["shared"]["goal_count"], 2);
}

#[test]
fn a_rechecked_goal_still_participates_in_a_live_cross_goal_decision() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let policy = "def size(x):\n    return x or 1\ndef package(x):\n    return size(x)\ndef restock(x):\n    return size(x)\n";
    fs::write(p.join("batch.py"), policy).unwrap();
    fs::write(p.join("cases.txt"), "zero items\nunknown stock\n").unwrap();
    get(p, &["setup"]);
    let mut ids = Vec::new();
    for (name, n, case) in [
        ("package", "1", "zero items"),
        ("restock", "2", "unknown stock"),
    ] {
        let id = get(
            p,
            &[
                "remember",
                name,
                "--at",
                &format!("batch.py:{name}"),
                "--test",
                &format!("cases.txt:{n}"),
                "--blocker",
                case,
                "--check",
                case,
            ],
        );
        ids.push(id["id"].as_str().unwrap().to_owned());
    }
    assert_eq!(first(&get(p, &["impact"]))["kind"], "opportunity");
    fs::write(
        p.join("cases.txt"),
        "zero items after refund\nunknown count\n",
    )
    .unwrap();
    mark(p, &ids[0], "zero was preserved");
    mark(p, &ids[1], "missing stock used one");
    let fresh = get(p, &["impact"]);
    assert_eq!(first(&fresh)["kind"], "opportunity", "{fresh}");
    assert_eq!(first(&fresh)["standing"], "question");
    assert_eq!(first(&fresh)["affected"].as_array().unwrap().len(), 2);
}

#[test]
fn erasing_a_failed_peer_does_not_turn_an_older_pass_into_current_assurance() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    let snap = get(p, &["setup"])["snapshot"].as_str().unwrap().to_owned();
    let remember = |check: &str, test: &str| {
        get(
            p,
            &[
                "remember",
                "keep the response",
                "--at",
                "jobs.py#send",
                "--test",
                test,
                "--check",
                check,
                "--alternative",
                "shorten the prefix",
            ],
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let a = remember("compare the key", "test_jobs.py#test_send");
    let one = mark(p, &a, "the key matched");
    let b = remember("include the label", "test_jobs.py#test_drain");
    let failed = get(
        p,
        &[
            "recheck",
            &b,
            "--snapshot",
            &snap,
            "--failed",
            "lost the label",
        ],
    );
    let before = get(p, &["scan", "--anchor", "jobs.py#send"]);
    assert_eq!(
        first(&before)["connections"][0]["recheck"]["id"],
        failed["id"]
    );
    get(p, &["forget", &b]);
    for h in [
        &first(&get(p, &["scan", "--anchor", "jobs.py#send"]))["connections"][0],
        first(&get(p, &["ask", "--anchor", &a])),
        first(&get(p, &["impact"])),
    ] {
        assert_eq!(h["standing"], "recheck", "{h}");
        assert_eq!(h["recheck"]["id"], one["id"]);
        assert_eq!(h["recheck"]["state"], "historical");
        assert_eq!(h["recheck"]["result"], "passed");
    }
    let saved = get(p, &["memories"]);
    let design = json!({"focus":"prefix","changes":[{"id":"prefix","at":"jobs.py#send","needs":["observer"]},
        {"id":"observer","at":"test_jobs.py#test_send"}]});
    let plan = run(p, &["what-if", "--design", "-"], &design.to_string());
    assert!(
        plan["design"]["changes"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["revisit"] == json!([&a]))
    );
    assert_eq!(
        first(&plan["before"])["connections"][0]["recheck"]["state"],
        "historical"
    );
    assert!(!plan.to_string().contains("lost the label"));
    assert_eq!(saved["records"][0]["original_state"], "unchanged");
    assert_eq!(
        saved["records"][0]["rechecks"][0]["observation"],
        "the key matched"
    );
    assert_eq!(
        get(p, &["status"])["agent_initialization"]["rechecked_records"],
        0
    );
    let text = String::from_utf8(invoke(p, &["ask", "--anchor", &a], "").stdout).unwrap();
    assert!(
        text.contains("historical") && !text.contains("failed"),
        "{text}"
    );
    for bytes in [checks(p), raw(p, "records.v1.json")] {
        let data = String::from_utf8(bytes).unwrap();
        for gone in [
            &b,
            failed["id"].as_str().unwrap(),
            "lost the label",
            "include the label",
        ] {
            assert!(!data.contains(gone));
        }
    }
    assert_eq!(remember("include the label", "test_jobs.py#test_drain"), b);
    assert_eq!(get(p, &["memories"])["records"][1]["rechecks"], json!([]));
    get(p, &["forget", &b]);
    fs::write(p.join("jobs.py"), APP.replace("return x", "return 1")).unwrap();
    assert_eq!(first(&get(p, &["impact"]))["recheck"]["state"], "changed");
    fs::write(p.join("jobs.py"), APP).unwrap();
    assert_eq!(
        first(&get(p, &["impact"]))["recheck"]["state"],
        "historical"
    );
    let repeat = mark(p, &a, "the key matched");
    assert_ne!(repeat["id"], one["id"]);
    assert_eq!(repeat, mark(p, &a, "the key matched"));
    assert_eq!(repeat["state"], "current");
    none(&get(p, &["impact"]));
    let compare = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "jobs.py#send",
            "--replace",
            "jobs.py",
        ],
        &APP.replace("drain(x): return x", "drain(x): return 0"),
    );
    assert_eq!(
        first(&compare["before"])["connections"][0]["recheck"]["state"],
        "current"
    );
    assert_eq!(
        first(&compare["after"])["connections"][0]["recheck"]["state"],
        "baseline"
    );
    assert_eq!(get(p, &["memories"])["records"][0]["state"], "rechecked");
    get(p, &["forget", &a]);
    assert_eq!(get(p, &["memories"])["records"], json!([]));
    assert_eq!(
        serde_json::from_slice::<Value>(&checks(p)).unwrap()["entries"],
        json!([])
    );
}

#[test]
fn proposed_prerequisites_can_reach_a_check_added_after_the_original_decision() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    fs::write(p.join("rule.txt"), "allow\nother\n").unwrap();
    let snap = get(p, &["setup"])["snapshot"].as_str().unwrap().to_string();
    let note = get(
        p,
        &[
            "remember",
            "delivery",
            "--at",
            "jobs.py#send",
            "--test",
            "test_jobs.py#test_send",
        ],
    );
    let id = note["id"].as_str().unwrap();
    get(
        p,
        &[
            "recheck",
            id,
            "--snapshot",
            &snap,
            "--passed",
            "tested in isolation",
            "--at",
            "rule.txt:1",
        ],
    );
    let plan=json!({"focus":"update","changes":[{"id":"update","needs":["rule"]},{"id":"rule","at":"rule.txt:1"},{"id":"other","at":"rule.txt:2"}]}).to_string();
    let run_plan = || run(p, &["what-if", "--design", "-"], &plan);
    let got = run_plan();
    assert_eq!(got["design"]["changes"][1]["revisit"], json!([id]));
    assert!(got["design"]["changes"][0].get("revisit").is_none());
    assert!(!got["design"].to_string().contains("tested in isolation"));
    get(
        p,
        &[
            "recheck",
            id,
            "--snapshot",
            &snap,
            "--passed",
            "different test",
            "--replace-support",
        ],
    );
    assert!(run_plan()["design"]["changes"][1].get("revisit").is_none());
}

#[test]
fn a_later_narrow_check_does_not_hide_an_outstanding_failure_on_the_same_choice() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    let snap = get(p, &["setup"])["snapshot"].as_str().unwrap().to_owned();
    let remember = |check: &str, option: &str| {
        get(
            p,
            &[
                "remember",
                "retain labels",
                "--at",
                "jobs.py#send",
                "--alternative",
                option,
                "--test",
                "test_jobs.py#test_send",
                "--check",
                check,
            ],
        )["id"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let fail = |id: &str| {
        get(
            p,
            &[
                "recheck",
                id,
                "--snapshot",
                &snap,
                "--failed",
                "lost a label",
            ],
        )
    };
    let unrelated = remember("complete", "other");
    fail(&unrelated);
    let a = remember("complete", "one");
    fail(&a);
    let b = remember("initial", "one");
    let insist = || {
        let view = get(p, &["scan", "--anchor", "jobs.py#send"]);
        let rows = first(&view)["connections"].as_array().unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0]["record_id"], a);
        assert_eq!(rows[0]["standing"], "recheck");
        assert_eq!(rows[0]["recheck"]["result"], "failed");
        assert_eq!(rows[1]["record_id"], b);
    };
    insist();
    mark(p, &b, "one output agreed");
    insist();
    mark(p, &a, "all outputs agreed");
    let view = get(p, &["scan", "--anchor", "jobs.py#send"]);
    assert_eq!(first(&view)["connections"].as_array().unwrap().len(), 1);
    assert_eq!(first(&view)["connections"][0]["record_id"], b);
    get(p, &["forget", &a]);
    let view = get(p, &["scan", "--anchor", "jobs.py#send"]);
    assert_eq!(
        first(&view)["connections"][0]["recheck"]["state"],
        "current"
    );
    assert!(!view.to_string().contains("lost a label"));
}

#[test]
fn restoring_a_source_in_a_preview_does_not_relabel_prior_evidence_as_the_baseline() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    get(p, &["setup"]);
    let r = get(
        p,
        &[
            "remember",
            "receipt",
            "--at",
            "jobs.py#send",
            "--test",
            "test_jobs.py#test_send",
        ],
    );
    let id = r["id"].as_str().unwrap();
    let receipt = mark(p, id, "both matched");
    fs::write(
        p.join("jobs.py"),
        APP.replace("send(x): return x", "send(x): return 0"),
    )
    .unwrap();
    let view = run(p, &["what-if", "--anchor", id, "--replace", "jobs.py"], APP);
    assert_ne!(receipt["snapshot"], view["before"]["snapshot"]);
    assert_eq!(receipt["snapshot"], view["after"]["snapshot"]);
    assert_eq!(first(&view["after"])["recheck"]["state"], "prior");
    assert!(
        !first(&view["after"])["summary"]
            .as_str()
            .unwrap()
            .contains("on the baseline")
    );
    assert_eq!(first(&get(p, &["impact"]))["record_id"], id);
}

#[test]
fn a_failure_repeated_after_a_peer_pass_counts_again_without_changing_its_wording() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    let snap = get(p, &["setup"])["snapshot"].as_str().unwrap().to_owned();
    let add = |check: &str| {
        get(
            p,
            &[
                "remember",
                "preserve receipt",
                "--at",
                "jobs.py#send",
                "--test",
                "test_jobs.py#test_send",
                "--check",
                check,
            ],
        )["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let a = add("key");
    let b = add("label");
    let fail = || {
        get(
            p,
            &["recheck", &b, "--snapshot", &snap, "--failed", "lost label"],
        )
    };
    let first = fail();
    assert_eq!(fail(), first);
    let pass = mark(p, &a, "key agreed");
    let again = fail();
    assert_ne!(again["id"], first["id"]);
    assert_eq!(fail(), again);
    let raw = String::from_utf8(checks(p)).unwrap();
    assert!(raw.contains("\"historical\":true"));
    get(p, &["forget", &b]);
    let item = &get(p, &["memories"])["records"][0]["rechecks"][0];
    assert_eq!(item["id"], pass["id"]);
    assert_eq!(item["state"], "historical");
    assert!(!String::from_utf8(checks(p)).unwrap().contains("lost label"));
}

#[test]
fn an_added_source_at_a_different_revision_prevents_a_spurious_contradiction() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    let rule = p.join("policy.txt");
    fs::write(&rule, "full").unwrap();
    get(p, &["setup"]);
    let observe = |check: &str, result: &str| {
        let id = get(
            p,
            &[
                "remember",
                "receipt",
                "--at",
                "jobs.py#send",
                "--test",
                "test_jobs.py#test_send",
                "--check",
                check,
            ],
        )["id"]
            .as_str()
            .unwrap()
            .to_owned();
        get(
            p,
            &[
                "recheck",
                &id,
                "--snapshot",
                &snapshot(p),
                result,
                check,
                "--at",
                "policy.txt:1",
            ],
        );
        id
    };
    let a = observe("label", "--passed");
    fs::write(&rule, "abbreviated").unwrap();
    let b = observe("detail", "--failed");
    get(p, &["forget", &b]);
    fs::write(&rule, "full").unwrap();
    assert_eq!(
        first(&get(p, &["ask", "--anchor", &a]))["recheck"]["state"],
        "current"
    );
}

#[test]
fn default_answers_keep_the_failure_ahead_of_its_historical_reminders() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    let snapshot = get(p, &["setup"])["snapshot"].as_str().unwrap().to_owned();
    let mut ids = (0..8)
        .map(|n| {
            get(
                p,
                &[
                    "remember",
                    "preserve receipt",
                    "--at",
                    "jobs.py#send",
                    "--test",
                    "test_jobs.py#test_send",
                    "--check",
                    &format!("case {n}"),
                ],
            )["id"]
                .as_str()
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();
    let failing = ids[..4].iter().max().unwrap().clone();
    ids.retain(|id| id != &failing);
    for id in ids {
        mark(p, &id, "matched");
    }
    get(
        p,
        &[
            "recheck",
            &failing,
            "--snapshot",
            &snapshot,
            "--failed",
            "lost label",
        ],
    );
    for answer in [
        get(p, &["impact", "--limit", "1"]),
        get(p, &["ask", "preserve receipt", "--limit", "1"]),
    ] {
        assert_eq!(first(&answer)["record_id"], failing);
    }
    assert_eq!(
        first(&get(p, &["scan", "--anchor", "jobs.py#send"]))["connections"][0]["record_id"],
        failing
    );
    let design = json!({"focus":"send","changes":[{"id":"send","at":"jobs.py#send"}]});
    let plan = run(p, &["what-if", "--design", "-"], &design.to_string());
    assert_eq!(plan["design"]["changes"][0]["revisit"][0], failing);
    assert_eq!(plan["design"]["limited"], true);
}

#[test]
fn peer_scope_uses_exact_decisions_revisions_and_attempt_order() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("jobs.py"), APP).unwrap();
    fs::write(p.join("test_jobs.py"), CHECKS).unwrap();
    get(p, &["setup"]);
    let add = |goal: &str, at: &str, test: &str, option: &str, site: Option<&str>| {
        let mut args = vec![
            "remember",
            goal,
            "--at",
            at,
            "--test",
            "test_jobs.py#test_send",
            "--check",
            test,
            "--alternative",
            option,
        ];
        if let Some(location) = site {
            args.extend(["--alternative-at", location]);
        }
        get(p, &args)["id"].as_str().unwrap().to_owned()
    };
    let remove_failure = |other: &str| {
        get(
            p,
            &[
                "recheck",
                other,
                "--snapshot",
                &snapshot(p),
                "--failed",
                "same words",
            ],
        );
        get(p, &["forget", other]);
    };
    let at = "jobs.py#send";
    let alt = "jobs.py#drain";
    let original = add("delivery", at, "short", "one", None);
    let passed = mark(p, &original, "same words");
    let insist = || {
        assert_eq!(
            first(&get(p, &["ask", "--anchor", &original]))["recheck"],
            passed
        )
    };
    for other in [
        add("collection", at, "full", "one", None),
        add("delivery", alt, "full", "one", None),
        add("delivery", at, "full", "two", None),
        add("delivery", at, "full", "one", Some(alt)),
    ] {
        remove_failure(&other);
        insist();
    }
    let next = add("delivery", at, "full", "one", None);
    fs::write(
        p.join("jobs.py"),
        APP.replace("send(x): return x", "send(x): return x+1"),
    )
    .unwrap();
    remove_failure(&next);
    fs::write(p.join("jobs.py"), APP).unwrap();
    insist();
    let other = add("delivery", at, "full", "one", None);
    get(
        p,
        &[
            "recheck",
            &other,
            "--snapshot",
            &snapshot(p),
            "--failed",
            "same words",
        ],
    );
    // A genuine repeat, even with identical text, must create a new observation.
    let actual = mark(p, &original, "same words");
    assert_ne!(actual["id"], passed["id"]);
    get(p, &["forget", &other]);
    assert_eq!(
        first(&get(p, &["ask", "--anchor", &original]))["recheck"],
        actual
    );
    let primary = add("send", at, "short", "route", Some(alt));
    let latest = mark(p, &primary, "checked route");
    let sibling = add("send", at, "full", "route", Some(at));
    remove_failure(&sibling);
    assert_eq!(
        first(&get(p, &["ask", "--anchor", &primary]))["recheck"],
        latest
    );
    let peer = add("send", at, "full", "route", Some(alt));
    fs::write(p.join("irrelevant.txt"), "no change to dispatch").unwrap();
    remove_failure(&peer);
    assert_eq!(
        first(&get(p, &["ask", "--anchor", &primary]))["recheck"]["state"],
        "historical"
    );
}
