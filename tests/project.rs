//! These tests require process restart, atomic file replacement and real checkout paths.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str]) -> Value {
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

const MAIN: &str = "def normalize(data, strict): return data\ndef import_plan(data):\n    return normalize(data, True)\n";
const PEER: &str =
    "from main import normalize\ndef review_plan(data):\n    return normalize(data, False)\n";
const TASK: &str = "improve import_plan secret_nonce_97ccb";

fn parity(root: &Path) -> Value {
    let mut live = run(root, &["ask", TASK]);
    let mut fresh = run(root, &["ask", TASK, "--stateless"]);
    assert_eq!(live["mode"], "project");
    assert_eq!(fresh["mode"], "stateless");
    live.as_object_mut().unwrap().remove("mode");
    fresh.as_object_mut().unwrap().remove("mode");
    assert_eq!(fresh, live);
    live
}

#[test]
fn automatic_refresh_survives_restart_new_sources_deletion_and_corruption() {
    let d = tempdir().unwrap();
    let root = d.path();
    fs::write(root.join("main.py"), MAIN).unwrap();
    let initial = run(root, &["setup"]);
    assert_eq!(initial["status"], "ready");
    assert_eq!(initial["reused"], 0);
    assert_eq!(run(root, &["setup"])["reused"], 1);
    assert_eq!(parity(root)["findings"][0]["kind"], "lookup");
    fs::write(root.join("peer.py"), PEER).unwrap();
    let added = parity(root);
    assert_eq!(added["findings"][0]["kind"], "reuse");
    assert!(
        added["findings"][0]["objection"]
            .as_str()
            .unwrap()
            .contains("False")
    );
    let bytes = fs::read(root.join(".weave/graph.v1")).unwrap();
    assert!(!String::from_utf8_lossy(&bytes).contains("secret_nonce"));
    fs::write(root.join(".weave/graph.v1"), b"torn").unwrap();
    assert_eq!(parity(root), added);
    assert_eq!(fs::read(root.join(".weave/graph.v1")).unwrap(), bytes);
    fs::write(root.join("peer.py"), PEER.replace("False", "other")).unwrap();
    let edited = parity(root);
    assert_ne!(edited["snapshot"], added["snapshot"]);
    assert!(!edited.to_string().contains("False"));
    fs::rename(root.join("peer.py"), root.join("other.py")).unwrap();
    let moved = parity(root);
    assert!(moved.to_string().contains("other.py") && !moved.to_string().contains("peer.py"));
    fs::write(root.join(".weaveignore"), "other.py\n").unwrap();
    assert_eq!(parity(root)["findings"][0]["kind"], "lookup");
    fs::remove_file(root.join(".weaveignore")).unwrap();
    assert_eq!(parity(root), moved);
    fs::remove_file(root.join("other.py")).unwrap();
    assert_eq!(parity(root)["findings"][0]["kind"], "lookup");
}

#[test]
fn an_unknown_generation_is_preserved_and_query_degrades_explicitly() {
    let d = tempdir().unwrap();
    let root = d.path();
    fs::write(root.join("main.py"), MAIN).unwrap();
    run(root, &["setup"]);
    let path = root.join(".weave/graph.v1");
    let mut bytes = fs::read(&path).unwrap();
    bytes[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    fs::write(&path, &bytes).unwrap();
    let answer = run(root, &["ask", TASK]);
    assert_eq!(answer["status"], "partial");
    assert_eq!(answer["findings"][0]["kind"], "lookup");
    assert_eq!(fs::read(&path).unwrap(), bytes);
    assert_eq!(run(root, &["ask", TASK, "--stateless"])["status"], "found");
}

#[test]
fn project_state_is_bound_to_the_checkout_and_never_cross_read() {
    let a = tempdir().unwrap();
    let b = tempdir().unwrap();
    fs::write(a.path().join("main.py"), MAIN).unwrap();
    fs::write(a.path().join("peer.py"), PEER).unwrap();
    fs::write(b.path().join("main.py"), MAIN).unwrap();
    run(a.path(), &["setup"]);
    fs::create_dir(b.path().join(".weave")).unwrap();
    for file in ["project", ".gitignore", "writer.lock", "graph.v1"] {
        let path = Path::new(".weave").join(file);
        fs::copy(a.path().join(&path), b.path().join(&path)).unwrap();
    }
    let output = run(b.path(), &["ask", TASK]);
    assert_eq!(output["status"], "partial");
    assert!(!output.to_string().contains("peer.py"));
    assert_eq!(output["findings"][0]["kind"], "lookup");
    assert_eq!(parity(a.path())["findings"][0]["kind"], "reuse");
}

#[test]
fn prepared_index_does_not_rewrite_on_warm_or_bypassed_reads() {
    let d = tempdir().unwrap();
    fs::write(d.path().join("main.py"), MAIN).unwrap();
    run(d.path(), &["setup"]);
    let index = d.path().join(".weave/graph.v1");
    let mtime = fs::metadata(&index).unwrap().modified().unwrap();
    parity(d.path());
    assert_eq!(run(d.path(), &["ask", "thanks"])["mode"], "bypass");
    assert_eq!(fs::metadata(index).unwrap().modified().unwrap(), mtime);
}
