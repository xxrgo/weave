//! A useful investigation when the source has no evidence of a direct solution.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn command(root: &Path, args: &[&str], payload: &[u8]) -> Vec<u8> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(payload).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

const TASK: &str = "Speed up open_catalog";
const SCAN: &str = "def read_rows(root):\n    return list(root)\n\ndef open_catalog(root):\n    return read_rows(root)\n";
const LATE: &str = "def read_rows(root): return root\ndef open_catalog(root, enabled):\n    rows = read_rows(root)\n    if not enabled:\n        return []\n    return rows\n";
const FANOUT: &str = "def fetch_one(key): return key * 2\ndef open_catalog(keys):\n    results = []\n    for key in keys:\n        results.append(fetch_one(key))\n    return results\n";
fn ask(r: &Path, q: &str) -> Value {
    serde_json::from_slice(&command(r, &["ask", q, "--json", "--limit", "1"], &[])).unwrap()
}

#[test]
fn one_ordinary_prompt_changes_the_question_as_the_source_changes() {
    let d = tempdir().unwrap();
    let root = d.path();
    let file = root.join("catalog.py");
    fs::write(&file, SCAN).unwrap();
    let first = ask(root, TASK);
    let lead = &first["findings"][0];
    assert_eq!(lead["kind"], "probe", "{first}");
    assert_eq!(lead["standing"], "question");
    assert!(lead["check"].as_str().unwrap().contains("read_rows"));
    assert!(
        lead["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "materialization" && e["line"] == 2)
    );
    assert!(!lead["summary"].as_str().unwrap().contains("bottleneck"));
    command(root, &["setup"], &[]);
    assert_eq!(ask(root, TASK)["findings"], first["findings"]);
    fs::write(&file, LATE).unwrap();
    let changed = ask(root, TASK);
    let lead = &changed["findings"][0];
    assert_eq!(lead["kind"], "probe");
    assert!(
        lead["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "later_guard" && e["line"] == 4)
    );
    assert!(lead["check"].as_str().unwrap().contains("read_rows"));
    fs::write(&file, FANOUT).unwrap();
    let fan = ask(root, TASK);
    let lead = &fan["findings"][0];
    assert_eq!(lead["kind"], "probe");
    assert!(
        lead["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "loop" && e["line"] == 4)
    );
    assert!(lead["check"].as_str().unwrap().contains("fetch_one"));
    assert_ne!(first["findings"], fan["findings"]);
    let nav = ask(root, "where is open_catalog?");
    assert_eq!(nav["findings"][0]["kind"], "lookup");
    assert!(nav.get("next_observation").is_none());
    fs::write(
        &file,
        "def open_catalog(keys):\n    # fetch_one(keys) in a loop\n    return 7\n",
    )
    .unwrap();
    let simple = ask(root, TASK);
    assert!(
        simple["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["kind"] != "probe")
    );
    assert!(!simple.to_string().contains("fetch_one"));
}

#[test]
fn hook_asks_for_the_same_source_check_and_does_not_expand_noise() {
    let d = tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("catalog.py"), FANOUT).unwrap();
    command(r, &["setup", "--codex"], &[]);
    let config: Value =
        serde_json::from_slice(&fs::read(r.join(".codex/hooks.json")).unwrap()).unwrap();
    let key = config["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .last()
        .unwrap();
    let hook = |prompt: &str, turn: &str| {
        let data = json!({"hook_event_name":"UserPromptSubmit","cwd":r,"prompt":prompt,"session_id":"probe","turn_id":turn});
        String::from_utf8(command(
            r,
            &["hook", "--project", key],
            data.to_string().as_bytes(),
        ))
        .unwrap()
    };
    let result = hook(TASK, "1");
    for label in ["probe", "fetch_one", "loop", "catalog.py"] {
        assert!(result.contains(label), "{result}");
    }
    assert!(!result.contains("5000"));
    for prompt in [
        "thanks",
        "where is open_catalog?",
        "Review unrelated docs",
        "Optimize the flight schedule",
    ] {
        assert!(hook(prompt, "2").is_empty(), "{prompt}");
    }
    let q = "Reduce latency of missing_boundary";
    let absent = ask(r, q);
    assert_eq!(absent["status"], "no_match");
    assert!(absent["findings"].as_array().unwrap().is_empty());
    assert_eq!(absent["next_observation"]["metric"], "elapsed_time");
    let request = hook(q, "3");
    assert!(request.contains("elapsed_time") && request.contains("--anchor"));
    assert!(!request.contains("missing_boundary") && !request.contains("reuse"));
}
