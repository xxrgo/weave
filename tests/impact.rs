use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str], data: &str) -> Value {
    let mut p = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .arg("--json")
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(data.as_bytes()).unwrap();
    let out = p.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn ordinary_question_and_overlay_reveal_the_same_shared_reported_premise() {
    let d = tempdir().unwrap();
    let root = d.path();
    fs::write(root.join("keys.birch"), "use TEMP_ID\npersist signature\n").unwrap();
    fs::write(root.join("probe.birch"), "rename and reopen\n").unwrap();
    run(root, &["setup"], "");
    for (goal, at, blocker) in [
        ("recover drafts", "keys.birch:1", "uses a transient key"),
        ("sync workspaces", "keys.birch:1", "uses a transient key"),
        ("import templates", "keys.birch:2", "uses a transient key"),
        (
            "cross-device reviews",
            "keys.birch:1",
            "uses a transient key in reports",
        ),
    ] {
        run(
            root,
            &[
                "remember",
                goal,
                "--at",
                at,
                "--blocker",
                blocker,
                "--test",
                "probe.birch",
                "--check",
                "compare sessions",
            ],
            "",
        );
    }
    let first = run(
        root,
        &["ask", "recover drafts after restart", "--limit", "1"],
        "",
    );
    let shared = &first["findings"][0]["shared"];
    assert_eq!(shared["goal_count"], 2);
    assert_eq!(shared["changed"], false);
    assert!(shared.to_string().contains("sync workspaces"));
    assert!(!shared.to_string().contains("templates") && !shared.to_string().contains("reviews"));
    let map = run(root, &["impact"], "");
    assert_eq!(map["findings"].as_array().unwrap().len(), 1);
    assert_eq!(&map["findings"][0]["shared"], shared);
    let overlay = run(
        root,
        &["what-if", "recover drafts", "--replace", "keys.birch"],
        "use DURABLE_ID\npersist signature\n",
    );
    assert_eq!(overlay["after"]["findings"][0]["shared"]["changed"], true);
    assert_eq!(overlay["after"]["findings"][0]["standing"], "recheck");
    assert_eq!(run(root, &["impact"], ""), map);
    fs::write(root.join("probe.birch"), "use a different replay\n").unwrap();
    let check_changed = run(root, &["ask", "recover drafts after restart"], "");
    assert_eq!(check_changed["findings"][0]["kind"], "reopen");
    assert_eq!(check_changed["findings"][0]["shared"]["changed"], false);
    fs::write(
        root.join("keys.birch"),
        "use DURABLE_ID\npersist signature\n",
    )
    .unwrap();
    let changed = run(root, &["impact"], "");
    assert_eq!(changed["findings"][0]["shared"]["changed"], true);
    assert_eq!(changed["findings"][0]["standing"], "recheck");
    assert!(
        run(root, &["ask", "unrelated viewport", "--limit", "1"], "")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}
