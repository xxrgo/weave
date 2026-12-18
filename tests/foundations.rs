//! Commitments, operation evidence, check sources and assumptions have independent lifetimes.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn cli(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn active_checks_and_guarantees_survive_an_unresolved_decision_in_the_notebook() {
    let d = tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("router.arc"), "submit\nsession context\n").unwrap();
    fs::write(r.join("policy.txt"), "keep order\n").unwrap();
    fs::write(r.join("handler.arc"), "commit before returning\n").unwrap();
    fs::write(r.join("test.arc"), "check order\n").unwrap();
    cli(r, &["setup"]);
    let record = cli(
        r,
        &[
            "remember",
            "ship work",
            "--intent-id",
            "ship-work",
            "--architecture",
            "queue",
            "--at",
            "router.arc:1",
            "--must-hold",
            "preserve message order",
            "--intent-at",
            "policy.txt",
            "--measure",
            "milliseconds to first response",
            "--behavior",
            "commit before returning",
            "--behavior-at",
            "handler.arc",
            "--test",
            "test.arc",
            "--premise",
            "session-identity",
            "--premise-at",
            "router.arc:@session",
            "--because",
            "previous session identity was transient",
        ],
    );
    let inspect = || cli(r, &["memories"])["records"][0].clone();
    let prior = inspect();
    assert_eq!(
        prior["foundations"]["intent"]["measure"],
        "milliseconds to first response"
    );
    assert_eq!(
        cli(
            r,
            &["ask", "review", "--anchor", record["id"].as_str().unwrap()]
        )["findings"][0]["record_id"],
        record["id"]
    );
    fs::write(
        r.join("router.arc"),
        "submit\nsession context\nsession output\n",
    )
    .unwrap();
    let now = inspect();
    assert_eq!(now["state"], "unresolved");
    let links = &now["foundations"];
    assert_eq!(links["intent"], prior["foundations"]["intent"]);
    assert_eq!(links["behavior"], prior["foundations"]["behavior"]);
    assert_eq!(links["reasoning"]["premise"]["state"], "unresolved");
    assert!(links["reasoning"]["premise"]["evidence"].is_null());
    let answer = cli(r, &["ask", "review", "--anchor", "ship-work"]);
    assert_eq!(answer["status"], "partial");
    assert!(
        answer["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["kind"] != "record")
    );
    fs::write(r.join("router.arc"), "submit\nsession context\n").unwrap();
    fs::write(r.join("handler.arc"), "ack before commit\n").unwrap();
    let updated = cli(r, &["ask", "review", "--anchor", "ship-work"]);
    let f = &updated["findings"][0];
    assert_eq!(f["kind"], "reopen");
    assert_eq!(f["foundations"]["behavior"]["state"], "changed");
    assert_eq!(f["foundations"]["behavior"]["check_state"], "unchanged");
    assert_eq!(
        f["foundations"]["reasoning"]["premise"]["state"],
        "unchanged"
    );
    assert!(f["summary"].as_str().unwrap().contains("behavior"));
}

#[test]
fn delivery_can_point_back_to_a_report_without_exporting_the_interpretation() {
    let d = tempdir().unwrap();
    let root = d.path();
    fs::write(root.join("pipeline.glint"), "project_anchor").unwrap();
    cli(root, &["setup", "--codex"]);
    let seen = cli(
        root,
        &[
            "remember",
            "restore by source",
            "--at",
            "pipeline.glint",
            "--intent-id",
            "restore",
            "--architecture",
            "internal note",
            "--because",
            "do not relay my prose",
            "--check",
            "operator action",
        ],
    );
    let config: Value =
        serde_json::from_slice(&fs::read(root.join(".codex/hooks.json")).unwrap()).unwrap();
    let cmd = config["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(["hook", "--project", cmd.split_whitespace().last().unwrap()])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let payload = json!({"cwd":root,"hook_event_name":"UserPromptSubmit","session_id":"sample","turn_id":"example","prompt":"Review pipeline.glint"});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(payload.to_string().as_bytes())
        .unwrap();
    let body = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
    assert!(body.contains(seen["id"].as_str().unwrap()));
    for phrase in [
        "operator action",
        "do not relay",
        "internal note",
        "restore by source",
    ] {
        assert!(!body.contains(phrase));
    }
}
