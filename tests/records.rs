//! Durable findings and hypothetical changes must survive process boundaries correctly.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

const LIVE: &str = "def identity(item):\n    return id(item)\n\ndef other(): return 1\n";
const FIX: &str = "def identity(item):\n    return item.durable_key\n\ndef other(): return 1\n";
const SAVE: &[&str] = &[
    "remember",
    "recover open drafts",
    "--at",
    "app.py:identity",
    "--blocker",
    "transient IDs failed on reopen",
    "--check",
    "rename and replay a draft",
];
const GOAL: &str = "recover open drafts after restart";

fn execute(root: &Path, args: &[&str], data: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(data.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
fn run(root: &Path, args: &[&str]) -> Value {
    let output = execute(root, args, "");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn image(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    fs::read_dir(root.join(".weave"))
        .unwrap()
        .map(|e| {
            let p = e.unwrap().path();
            (
                p.file_name().unwrap().to_str().unwrap().to_owned(),
                fs::read(p).unwrap(),
            )
        })
        .collect()
}

#[test]
fn only_a_changed_blocker_reopens_a_record_and_reverts_restore_it() {
    let d = tempdir().unwrap();
    let root = d.path();
    fs::write(root.join("app.py"), LIVE).unwrap();
    assert!(!execute(root, SAVE, "").status.success());
    run(root, &["setup"]);
    let saved = run(root, SAVE);
    assert_eq!(run(root, SAVE)["id"], saved["id"]);
    assert_eq!(
        run(root, &["memories"])["records"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let normal = run(root, &["ask", GOAL]);
    assert_eq!(normal["findings"][0]["kind"], "record");
    assert!(
        normal["findings"][0]["check"]
            .as_str()
            .unwrap()
            .contains("rename and replay")
    );
    assert!(
        !run(root, &["ask", "improve syntax highlighting"])
            .to_string()
            .contains("transient IDs")
    );
    assert!(
        !run(root, &["ask", GOAL, "--stateless"])
            .to_string()
            .contains("transient IDs")
    );
    fs::write(root.join("auxiliary.py"), "def alpha(): pass\n").unwrap();
    fs::write(root.join("app.py"), LIVE.replace("return 1", "return 2")).unwrap();
    assert_eq!(run(root, &["ask", GOAL])["findings"][0]["kind"], "record");
    fs::write(root.join("app.py"), FIX).unwrap();
    let reopened = run(root, &["ask", GOAL]);
    assert_eq!(reopened["findings"][0]["kind"], "reopen");
    assert_eq!(reopened["findings"][0]["standing"], "recheck");
    assert_eq!(
        reopened["findings"][0]["evidence"][0]["role"],
        "changed_premise"
    );
    fs::write(root.join(".weave/graph.v1"), "corrupt").unwrap();
    assert_eq!(run(root, &["ask", GOAL])["findings"][0]["kind"], "reopen");
    fs::write(root.join("app.py"), LIVE).unwrap();
    assert_eq!(run(root, &["ask", GOAL])["findings"][0]["kind"], "record");
    fs::remove_file(root.join("app.py")).unwrap();
    let unresolved = run(root, &["ask", GOAL]);
    assert_eq!(unresolved["status"], "partial");
    assert!(unresolved["findings"].as_array().unwrap().is_empty());
    assert_eq!(
        run(root, &["memories"])["records"][0]["state"],
        "unresolved"
    );
    run(root, &["forget", saved["id"].as_str().unwrap()]);
    assert!(
        run(root, &["memories"])["records"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn overlay_reopens_a_question_without_touching_disk_or_claiming_success() {
    let d = tempdir().unwrap();
    let root = d.path();
    fs::write(root.join("app.py"), LIVE).unwrap();
    run(root, &["setup"]);
    run(root, SAVE);
    let before = image(root);
    let output = execute(root, &["what-if", GOAL, "--replace", "app.py"], FIX);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["before"]["findings"][0]["kind"], "record");
    assert_eq!(v["after"]["findings"][0]["kind"], "reopen");
    assert_eq!(v["after"]["mode"], "hypothetical");
    assert_ne!(v["before"]["snapshot"], v["after"]["snapshot"]);
    assert_eq!(v["after"]["findings"][0]["standing"], "recheck");
    assert_eq!(fs::read_to_string(root.join("app.py")).unwrap(), LIVE);
    assert_eq!(before, image(root));
    assert_eq!(run(root, &["ask", GOAL])["findings"][0]["kind"], "record");
}

#[test]
fn parser_free_bindings_retrieve_distinct_goals_and_link_the_check_by_path() {
    let temp = tempdir().unwrap();
    let r = temp.path();
    fs::write(
        r.join("routes.unknown"),
        "BEGIN WRITE\nsend ERR_SAVE\nend\n",
    )
    .unwrap();
    fs::write(r.join("checks.unknown"), "expect ERR_SAVE\n").unwrap();
    run(r, &["setup"]);
    for (goal, at) in [
        ("durable exports", "routes.unknown:2-3"),
        ("retry cancellation", "routes.unknown:@ERR_SAVE"),
    ] {
        run(
            r,
            &[
                "remember",
                goal,
                "--at",
                at,
                "--test",
                "checks.unknown:1",
                "--blocker",
                "failed once",
                "--check",
                "retry twice",
            ],
        );
    }
    let ask = || run(r, &["ask", "trace this file", "--anchor", "routes.unknown"]);
    let report = ask();
    let hits = report["findings"].as_array().unwrap();
    assert_eq!(hits.len(), 2, "{report}");
    for f in hits {
        assert_eq!(f["kind"], "record");
        assert_eq!(f["standing"], "reported");
        assert!(f["record_id"].as_str().is_some());
        let ev = f["evidence"].as_array().unwrap();
        assert!(
            ev.iter()
                .any(|e| e["basis"] == "text" && e["path"] == "routes.unknown" && e["line"] == 2)
        );
        assert!(
            ev.iter()
                .any(|e| e["path"] == "checks.unknown" && e["role"] == "recorded_check")
        );
    }
    assert!(
        report.to_string().contains("durable exports")
            && report.to_string().contains("retry cancellation")
    );
    assert_eq!(
        run(r, &["ask", "explain checks.unknown"])["findings"][0]["kind"],
        "record"
    );
    fs::write(
        r.join("routes.unknown"),
        "BEGIN WRITE\nsend ERR_SAVE when busy\nend\n",
    )
    .unwrap();
    let changed = ask();
    assert!(
        changed["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["kind"] == "reopen")
    );
    fs::write(
        r.join("routes.unknown"),
        "BEGIN WRITE\nERR_SAVE\nERR_SAVE\n",
    )
    .unwrap();
    let notes = run(r, &["memories"]);
    assert!(
        notes["records"]
            .as_array()
            .unwrap()
            .iter()
            .any(|n| n["state"] == "unresolved")
    );
    let fail = execute(
        r,
        &[
            "remember",
            "ambiguous",
            "--at",
            "routes.unknown:@ERR_SAVE",
            "--blocker",
            "bad",
            "--check",
            "observe",
        ],
        "",
    );
    assert!(!fail.status.success());
    assert_eq!(
        run(r, &["memories"])["records"].as_array().unwrap().len(),
        2
    );
}

#[test]
fn hypothetical_input_is_local_bounded_and_uses_the_same_rules() {
    let d = tempdir().unwrap();
    let r = d.path();
    fs::write(
        r.join("worker.py"),
        "def assemble(k): return k\ndef build_graph(k): return assemble(k)\n",
    )
    .unwrap();
    let replacement = "def assemble(k): return k\ndef build_graph(k):\n    a=assemble(k)\n    return assemble(k)\n";
    let out = execute(
        r,
        &[
            "what-if",
            "speed up build_graph",
            "--replace",
            "worker.py",
            "--stateless",
        ],
        replacement,
    );
    assert!(out.status.success());
    let value: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(value["before"]["findings"][0]["kind"], "lookup");
    assert_eq!(value["after"]["findings"][0]["kind"], "repeat");
    for name in [
        "../outside.py",
        "missing.py",
        ".weave/cache.py",
        "build/gen.py",
    ] {
        assert!(
            !execute(
                r,
                &["what-if", "build_graph", "--replace", name],
                replacement
            )
            .status
            .success()
        );
    }
    assert!(!r.join(".weave").exists());
}
