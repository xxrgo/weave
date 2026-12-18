//! Join current observations and durable project knowledge at precise operations.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(p: &Path, args: &[&str], body: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(args)
        .arg("--json")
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
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

const SERVICE: &str = "def rank_rows(rows):\n    return sorted(rows)\n\ndef preview(data):\n    return rank_rows(data)[:5]\n\ndef export_all(data):\n    return rank_rows(data)\n\ndef unrelated(x): return x\n";
fn prepare(p: &Path) {
    fs::write(p.join("reports.py"), SERVICE).unwrap();
    fs::write(
        p.join("rules.txt"),
        "ties are stable\npreview contract\nproducer materializes all rows\n",
    )
    .unwrap();
    fs::write(p.join("test_reports.py"),"def test_preview(): assert preview([3,1])==[1,3]\ndef test_full(): assert export_all([4,3])==[3,4]\n").unwrap();
    run(p, &["setup"], "");
    for (goal, site, guard, line, test) in [
        (
            "first page quickly",
            "preview",
            "stable first five",
            "2",
            "test_preview",
        ),
        (
            "deliver every row",
            "export_all",
            "retain full order",
            "1",
            "test_full",
        ),
    ] {
        let at = format!("reports.py:{site}");
        run(
            p,
            &[
                "remember",
                goal,
                "--at",
                &at,
                "--intent-at",
                &format!("rules.txt:{line}"),
                "--must-hold",
                guard,
                "--architecture",
                "one ranking provider",
                "--behavior-at",
                &at,
                "--behavior",
                "read ranked data",
                "--decision",
                "use one path",
                "--because",
                "callers used to consume everything",
                "--premise",
                "full-read",
                "--premise-at",
                "rules.txt:3",
                "--blocker",
                "full order",
                "--test",
                &format!("test_reports.py:{test}"),
                "--check",
                "compare equal keys",
                "--revisit",
                "when a consumer takes fewer rows",
            ],
            "",
        );
    }
    run(
        p,
        &[
            "remember",
            "different concern",
            "--at",
            "reports.py:unrelated",
            "--test",
            "test_reports.py:test_preview",
            "--blocker",
            "full order",
            "--check",
            "compare equal keys",
        ],
        "",
    );
}
fn connected(r: &Value) -> &Value {
    let f = &r["findings"][0];
    assert_eq!(f["kind"], "demand", "{r}");
    let links = f["connections"].as_array().unwrap_or_else(|| panic!("{f}"));
    assert_eq!(links.len(), 2, "{f}");
    for link in links {
        let facts = &link["foundations"];
        assert_eq!(facts["origin"], "reported");
        assert_eq!(facts["architecture"]["structure"], "one ranking provider");
        assert_eq!(facts["behavior"]["operation"], "read ranked data");
        assert_eq!(facts["reasoning"]["decision"], "use one path");
        assert_eq!(facts["reasoning"]["premise"]["id"], "full-read");
        assert!(!link["links"].as_array().unwrap().is_empty());
        for edge in link["links"].as_array().unwrap() {
            let live = &f["evidence"][edge["live"].as_u64().unwrap() as usize];
            let recorded = &link["evidence"][edge["recorded"].as_u64().unwrap() as usize];
            assert_eq!(live["path"], recorded["path"]);
            assert_eq!(live["digest"], recorded["digest"]);
            assert!(live["line"].as_u64().unwrap() >= recorded["line"].as_u64().unwrap());
            assert!(live["line"].as_u64().unwrap() <= recorded["end_line"].as_u64().unwrap());
        }
    }
    assert!(!f.to_string().contains("different concern"));
    f
}
#[test]
fn stored_goals_follow_live_callers_across_fresh_processes_and_graph_rebuild() {
    let t = tempdir().unwrap();
    let p = t.path();
    prepare(p);
    let records = p.join(".weave/records.v1.json");
    let prior = fs::read(&records).unwrap();
    let first = run(p, &["scan", "--limit", "1"], "");
    let f = connected(&first);
    let r = run(
        p,
        &["scan", "--anchor", "reports.py#rank_rows", "--limit", "1"],
        "",
    );
    assert_eq!(connected(&r), f);
    assert!(
        f.to_string().contains("retain full order") && f.to_string().contains("stable first five")
    );
    let cli = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(["scan", "--limit", "1"])
        .output()
        .unwrap();
    let text = String::from_utf8(cli.stdout).unwrap();
    assert!(
        text.contains("retain full order")
            && text.contains("stable first five")
            && text.contains("compare equal keys"),
        "{text}"
    );
    fs::write(p.join(".weave/graph.v1"), b"torn").unwrap();
    let repaired = run(p, &["scan", "--limit", "1"], "");
    assert_eq!(connected(&repaired), f);
    let isolated = run(p, &["scan", "--stateless"], "");
    assert!(isolated["findings"][0].get("connections").is_none());
    assert_eq!(isolated["findings"][0]["evidence"], f["evidence"]);
    assert_eq!(fs::read(&records).unwrap(), prior);
}
#[test]
fn an_overlay_can_reopen_one_premise_without_rewriting_the_other_facets() {
    let t = tempdir().unwrap();
    let p = t.path();
    prepare(p);
    let overlay = run(
        p,
        &["what-if", "--scan", "--replace", "rules.txt"],
        "ties are stable\npreview contract\nproducer streams rows\n",
    );
    let before = connected(&overlay["before"]);
    let after = connected(&overlay["after"]);
    assert_ne!(before["id"], after["id"]);
    for link in after["connections"].as_array().unwrap() {
        let graph = &link["foundations"];
        assert_eq!(link["standing"], "recheck");
        assert_eq!(graph["reasoning"]["premise"]["state"], "changed");
        assert_eq!(graph["behavior"]["check_state"], "unchanged");
        assert_eq!(graph["intent"]["state"], "unchanged");
    }
    assert_eq!(connected(&run(p, &["scan"], "")), before);
    let changed = run(
        p,
        &["what-if", "--scan", "--replace", "test_reports.py"],
        "def test_preview(): assert False\ndef test_full(): assert export_all([4,3])==[3,4]\n",
    );
    for link in connected(&changed["after"])["connections"]
        .as_array()
        .unwrap()
    {
        let facts = &link["foundations"];
        let preview = facts["intent"]["outcome"] == "first page quickly";
        assert_eq!(
            facts["behavior"]["check_state"],
            if preview { "changed" } else { "unchanged" }
        );
        assert_eq!(facts["reasoning"]["premise"]["state"], "unchanged");
    }
}
#[test]
fn reports_cannot_follow_a_missing_path_or_an_unrelated_file_scope() {
    let t = tempdir().unwrap();
    let p = t.path();
    prepare(p);
    let changed = SERVICE.replace(
        "def export_all(data):\n    return rank_rows(data)",
        "def export_all(data):\n    return data",
    );
    fs::write(p.join("reports.py"), changed).unwrap();
    let r = run(p, &["scan", "--anchor", "reports.py#preview"], "");
    let connections = r["findings"][0]["connections"].as_array().unwrap();
    assert_eq!(connections.len(), 1);
    assert_eq!(
        connections[0]["foundations"]["intent"]["outcome"],
        "first page quickly"
    );
    assert!(
        run(p, &["scan", "--path", "absent"], "")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    fs::remove_file(p.join("rules.txt")).unwrap();
    let r = run(p, &["scan", "--anchor", "reports.py#preview"], "");
    assert!(r["findings"][0].get("connections").is_none());
}

#[test]
fn a_selected_entry_can_reach_a_decision_through_a_nonreturning_operation() {
    let t = tempdir().unwrap();
    let p = t.path();
    prepare(p);
    let caller = "from reports import preview\n\ndef draw(items):\n    rows = preview(items)\n    display(rows)\n";
    let main = "from display import draw\n\ndef step(payload):\n    draw(payload)\n    cleanup()\n";
    fs::write(p.join("display.py"), caller).unwrap();
    fs::write(p.join("loop.py"), main).unwrap();
    for args in [
        vec!["scan", "--path", "display.py"],
        vec!["scan", "--anchor", "display.py#draw"],
        vec!["scan", "--anchor", "display.py:4"],
    ] {
        let r = run(p, &args, "");
        let f = connected(&r);
        assert!(
            f["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["role"] == "via_call" && e["path"] == "display.py" && e["line"] == 4)
        );
    }
    let outside = run(p, &["scan", "--anchor", "display.py:5"], "");
    assert_ne!(outside["findings"][0]["kind"], "demand");
    for wrong in [
        caller.replace("from reports", "from third_party"),
        caller.replace("rows = preview", "rows = foreign.preview"),
        caller.replace("rows = preview", "preview = stub\n    rows = preview"),
        caller.replace(
            "rows = preview(items)",
            "rows = later(lambda: preview(items))",
        ),
        caller.replace("preview(items)", "preview(items, 7)"),
    ] {
        fs::write(p.join("display.py"), wrong).unwrap();
        let r = run(p, &["scan", "--path", "display.py"], "");
        assert!(!r["findings"].to_string().contains("rank_rows"), "{r}");
    }
}

#[test]
fn new_route_keeps_every_edge_and_respects_the_work_budget() {
    let t = tempdir().unwrap();
    let p = t.path();
    let src = "def arrange(items): return sorted(items)[0]\ndef update(data):\n    current = arrange(data)\n    send(current)\ndef frame(x):\n    warm()\n    update(x)\n    emit()\ndef run(y):\n    frame(y)\n    next_step()\n";
    fs::write(p.join("stage.py"), src).unwrap();
    let r = run(p, &["scan", "--anchor", "stage.py#frame"], "");
    let f = &r["findings"][0];
    assert_eq!(f["kind"], "demand", "{r}");
    let calls = f["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["role"] == "via_call")
        .map(|e| e["symbol"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(calls, ["frame", "update"]);
    assert_ne!(
        run(p, &["scan", "--anchor", "stage.py#run"], "")["findings"][0]["kind"],
        "demand"
    );
}

#[test]
fn earlier_decisions_remain_discoverable_without_a_static_detector() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::create_dir(p.join("checkout")).unwrap();
    fs::write(
        p.join("checkout/events.py"),
        "def reopen(version): return version\n",
    )
    .unwrap();
    fs::write(p.join("journal.txt"), "does not store history\n").unwrap();
    run(p, &["setup"], "");
    run(
        p,
        &[
            "remember",
            "support branching",
            "--at",
            "checkout/events.py:reopen",
            "--premise",
            "snapshot-only",
            "--premise-at",
            "journal.txt:1",
            "--architecture",
            "version store",
            "--blocker",
            "no event log",
            "--revisit",
            "a durable log is introduced",
            "--check",
            "replay diverging edits",
        ],
        "",
    );
    for args in [vec!["scan"], vec!["scan", "--path", "checkout"]] {
        let r = run(p, &args, "");
        assert_eq!(r["findings"][0]["kind"], "record", "{r}");
        assert_eq!(
            r["findings"][0]["foundations"]["reasoning"]["premise"]["state"],
            "unchanged"
        );
    }
    let proposal = run(
        p,
        &[
            "what-if",
            "--scan",
            "--path",
            "checkout",
            "--replace",
            "journal.txt",
        ],
        "now stores every edit\n",
    );
    assert_eq!(proposal["after"]["findings"][0]["kind"], "reopen");
    assert!(
        run(p, &["scan", "--stateless"], "")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        run(p, &["scan", "--path", "check"], "")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_shared_filename_or_check_never_supplies_an_unrelated_reason() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("ops.py"), SERVICE).unwrap();
    run(p, &["setup"], "");
    run(
        p,
        &[
            "remember",
            "separate issue",
            "--at",
            "ops.py:unrelated",
            "--test",
            "ops.py:preview",
            "--blocker",
            "different requirement",
            "--check",
            "unrelated replay",
        ],
        "",
    );
    let broad = run(p, &["scan"], "");
    assert!(broad["findings"][0].get("connections").is_none());
    let scoped = run(p, &["scan", "--anchor", "ops.py#preview"], "");
    assert!(!scoped.to_string().contains("different requirement"));
}
