//! Fresh CLI processes with no AEL, shared chat or installed harness.
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;
fn invoke(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap()
}
fn run(root: &Path, args: &[&str]) -> Value {
    let out = invoke(root, args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn an_agent_can_initialize_an_unfamiliar_project_and_a_cold_process_can_recover_its_reasoning() {
    let d = tempdir().unwrap();
    let r = d.path();
    fs::write(
        r.join("dispatch.wisp"),
        "handler open\nperform full_scan\non-error OPEN_FAILED\n",
    )
    .unwrap();
    fs::write(r.join("dispatch_next.wisp"), "handler unrelated\n").unwrap();
    fs::write(r.join("test_dispatch.wisp"), "expect OPEN_FAILED\n").unwrap();
    let guide = run(r, &["guide"]);
    let skill = guide["guide"].as_str().unwrap();
    assert!(
        skill.contains("weave remember")
            && skill.contains("weave finish-init")
            && skill.contains("--at")
    );
    assert!(!r.join(".weave").exists());
    let setup = run(r, &["setup"]);
    assert_eq!(setup["status"], "partial");
    assert_eq!(setup["agent_initialization"]["state"], "not_reported");
    assert_eq!(setup["delivery"]["status"], "not_configured");
    assert_eq!(setup["delivery"]["verified"], false);
    assert!(
        setup["review_targets"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["path"] == "dispatch.wisp")
    );
    let save = [
        "remember",
        "shorter startup",
        "--at",
        "dispatch.wisp:@full_scan",
        "--test",
        "test_dispatch.wisp:1",
        "--blocker",
        "caller assumes complete results",
        "--alternative",
        "load first page only",
        "--caveat",
        "errors may move later",
        "--revisit",
        "consumer accepts partial results",
        "--check",
        "compare failure timing",
    ];
    let saved = run(r, &save);
    assert_eq!(
        run(r, &["setup"])["agent_initialization"]["state"],
        "not_reported"
    );
    let args = [
        "finish-init",
        "--snapshot",
        setup["snapshot"].as_str().unwrap(),
        "--path",
        "dispatch.wisp",
        "--path",
        "test_dispatch.wisp",
    ];
    assert_eq!(run(r, &args)["state"], "reported");
    assert_eq!(
        run(r, &["setup"])["agent_initialization"]["state"],
        "reported"
    );
    assert_eq!(run(r, &save)["id"], saved["id"]);
    assert_eq!(
        run(r, &["memories"])["records"].as_array().unwrap().len(),
        1
    );
    let ask = [
        "ask",
        "inspect this boundary",
        "--anchor",
        "dispatch.wisp",
        "--limit",
        "1",
    ];
    let answer = run(r, &ask);
    let first = &answer["findings"][0];
    assert_eq!(first["standing"], "reported");
    for text in [
        "load first page only",
        "errors may move later",
        "consumer accepts partial results",
        "compare failure timing",
    ] {
        assert!(first.to_string().contains(text), "{first}");
    }
    assert!(
        !run(
            r,
            &[
                "ask",
                "inspect this boundary",
                "--anchor",
                "dispatch_next.wisp"
            ]
        )
        .to_string()
        .contains("shorter startup")
    );
    fs::write(
        r.join("dispatch.wisp"),
        "handler open\nperform full_scan lazy\n",
    )
    .unwrap();
    assert_eq!(
        run(r, &["status"])["agent_initialization"]["state"],
        "earlier_snapshot"
    );
    assert!(!invoke(r, &args).status.success());
    assert_eq!(run(r, &ask)["findings"][0]["kind"], "reopen");
    assert!(!r.join(".ael").exists() && !r.join(".codex").exists());
}

#[test]
fn investigation_report_requires_a_live_source_but_no_opportunity_quota() {
    let t = tempdir().unwrap();
    let r = t.path();
    fs::write(r.join("tiny.js"), "export function ping() {return true}").unwrap();
    let report = run(r, &["setup"]);
    let hash = report["snapshot"].as_str().unwrap();
    assert!(
        !invoke(
            r,
            &["finish-init", "--snapshot", hash, "--path", "absent.js"]
        )
        .status
        .success()
    );
    run(r, &["finish-init", "--snapshot", hash, "--path", "tiny.js"]);
    let current = run(r, &["status"]);
    assert_eq!(current["agent_initialization"]["state"], "reported");
    assert_eq!(current["agent_initialization"]["record_count"], 0);
    assert_eq!(current["delivery"]["verified"], false);
    assert!(
        run(r, &["impact"])["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
