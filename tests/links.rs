//! Explicit identity never implies verification. Each goal keeps independent evidence.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn command(root: &Path, args: &[&str], input: &str) -> Output {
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
        .write_all(input.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
fn value(out: Output) -> Value {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn run(root: &Path, args: &[&str]) -> Value {
    value(command(root, args, ""))
}

#[test]
fn explicit_id_keeps_different_intents_reasons_and_checks_on_one_exact_input() {
    let d = tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("identity.maple"), "key ephemeral\nother stable\n").unwrap();
    fs::write(r.join("recovery.maple"), "open session\n").unwrap();
    fs::write(r.join("sync.maple"), "sync queue\n").unwrap();
    fs::write(r.join("probe.maple"), "test rename\ntest transfer\n").unwrap();
    run(r, &["setup"]);
    let remember = |goal: &str,
                    local: &str,
                    why: &str,
                    check: &str,
                    test: &str,
                    reference: &str,
                    link: &str| {
        run(
            r,
            &[
                "remember",
                goal,
                "--at",
                local,
                "--premise",
                link,
                "--premise-at",
                "identity.maple:1",
                "--blocker",
                why,
                "--check",
                check,
                "--test",
                test,
                "--decision-ref",
                reference,
            ],
        )
    };
    let a = remember(
        "recover drafts",
        "recovery.maple",
        "handles expire after closing",
        "reopen after rename",
        "probe.maple:1",
        "ADR-2@abc",
        "key-lifetime",
    );
    let b = remember(
        "sync tables",
        "sync.maple",
        "destination cannot bind foreign IDs",
        "transfer between machines",
        "probe.maple:2",
        "transport@def",
        "key-lifetime",
    );
    remember(
        "nearby search",
        "sync.maple",
        "destination cannot bind foreign IDs",
        "different invariant",
        "probe.maple:2",
        "transport@def",
        "key-namespace",
    );
    let impact = run(r, &["impact"]);
    let group = &impact["findings"][0]["shared"];
    assert_eq!(group["premise_id"], "key-lifetime");
    assert_eq!(group["link"], "explicit");
    assert_eq!(group["goal_count"], 2);
    let goals = group["goals"].as_array().unwrap();
    assert_eq!(goals[0]["record_id"], a["id"]);
    assert_eq!(goals[1]["record_id"], b["id"]);
    assert_eq!(goals[0]["reason"], "handles expire after closing");
    assert_eq!(goals[1]["reason"], "destination cannot bind foreign IDs");
    assert_eq!(goals[0]["decision_ref"], "ADR-2@abc");
    assert_eq!(goals[1]["checks"][0]["line"], 2);
    assert_eq!(goals[1]["checks"][0]["path"], "probe.maple");
    assert!(
        goals
            .iter()
            .all(|goal| goal["recorded_snapshot"].as_str().unwrap().len() == 64)
    );
    assert_eq!(
        run(r, &["ask", "recover drafts"])["findings"][0]["shared"],
        *group
    );
    assert_eq!(
        run(r, &["ask", "trace why", "--anchor", "key-lifetime"])["findings"][0]["shared"]["goal_count"],
        2
    );
    let overlay = value(command(
        r,
        &["what-if", "recover drafts", "--replace", "identity.maple"],
        "key persistent\nother stable\n",
    ));
    assert_eq!(overlay["after"]["findings"][0]["shared"]["changed"], true);
    assert_eq!(run(r, &["impact"]), impact);
    fs::write(r.join("probe.maple"), "new rename case\ntest transfer\n").unwrap();
    let changed = run(r, &["impact"]);
    let linked = &changed["findings"][0]["shared"];
    assert_eq!(linked["changed"], false);
    assert_eq!(linked["goals"][0]["check_changed"], true);
    assert_eq!(linked["goals"][1]["check_changed"], false);
    assert_eq!(
        run(r, &["ask", "sync tables"])["findings"][0]["kind"],
        "record"
    );
    fs::write(r.join("sync.maple"), "different sync path\n").unwrap();
    let changed = run(r, &["impact"]);
    let linked = &changed["findings"][0]["shared"];
    assert_eq!(linked["goals"][0]["other_input_changed"], false);
    assert_eq!(linked["goals"][1]["other_input_changed"], true);
    assert_eq!(linked["changed"], false);
    fs::write(r.join("identity.maple"), "key durable\nother stable\n").unwrap();
    let changed = run(r, &["impact"]);
    assert_eq!(changed["findings"][0]["shared"]["changed"], true);
    let conflict = command(
        r,
        &[
            "remember",
            "third",
            "--at",
            "identity.maple:2",
            "--premise",
            "key-lifetime",
            "--blocker",
            "different",
            "--check",
            "other",
        ],
        "",
    );
    assert!(!conflict.status.success());
    assert_eq!(
        run(r, &["memories"])["records"].as_array().unwrap().len(),
        3
    );
    run(r, &["forget", a["id"].as_str().unwrap()]);
    assert!(
        run(r, &["impact"])["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
