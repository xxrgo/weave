//! Only temporary repositories get commits. Never modify the developer checkout.
use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::{TempDir, tempdir};

fn command(root: &Path, bin: &str, args: &[&str]) -> Output {
    let out = Command::new(bin)
        .current_dir(root)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
        .env("GIT_AUTHOR_NAME", "Local Test")
        .env("GIT_AUTHOR_EMAIL", "weave@example.invalid")
        .env("GIT_COMMITTER_NAME", "Local Test")
        .env("GIT_COMMITTER_EMAIL", "weave@example.invalid")
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}

fn git(root: &Path, args: &[&str]) -> String {
    String::from_utf8(command(root, "git", args).stdout)
        .unwrap()
        .trim()
        .to_owned()
}

fn weave(root: &Path, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    serde_json::from_slice(&command(root, env!("CARGO_BIN_EXE_weave"), &args).stdout).unwrap()
}

fn commit(root: &Path, label: &str) -> String {
    git(root, &["add", "--all"]);
    git(root, &["commit", "-qm", label]);
    git(root, &["rev-parse", "HEAD"])
}

const OLD: &str = "def restore_snapshot(item):\n    return item.temp_key\n";
const NEW: &str = "def restore_snapshot(item):\n    return item.stable_key\n";
const TASK: &str = "fix restore_snapshot after reopening";

#[test]
fn a_qualified_reference_selects_only_that_operation_on_another_tip() {
    let temp = repo();
    let p = temp.path();
    git(p, &["switch", "-qc", "sibling"]);
    fs::write(
        p.join("state.py"),
        format!("{OLD}\ndef sibling(): return 0\n"),
    )
    .unwrap();
    fs::write(p.join("other.py"), NEW).unwrap();
    commit(p, "unrelated");
    git(p, &["switch", "-q", "main"]);
    weave(p, &["setup"]);
    let ask = || weave(p, &["ask", "--anchor", "state.py#restore_snapshot"]);
    assert!(alternatives(&ask()).is_empty());
    git(p, &["switch", "-qc", "actual"]);
    fs::write(p.join("state.py"), NEW).unwrap();
    let latest = commit(p, "actual");
    git(p, &["switch", "-q", "main"]);
    let answer = ask();
    let matches = alternatives(&answer);
    assert_eq!(matches.len(), 1);
    let e = &matches[0]["evidence"][0];
    assert_eq!(e["revision"], latest);
    assert_eq!(e["path"], "state.py");
    assert_eq!(git(p, &["branch", "--show-current"]), "main");
}
fn repo() -> TempDir {
    let d = tempdir().unwrap();
    let root = d.path();
    git(root, &["init", "--quiet", "--initial-branch=main"]);
    fs::write(root.join("state.py"), OLD).unwrap();
    fs::write(root.join(".gitignore"), "private/\n").unwrap();
    commit(root, "initial");
    d
}

fn alternatives(v: &Value) -> Vec<&Value> {
    v["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["kind"] == "branch")
        .collect()
}

#[test]
fn a_tip_with_unknown_syntax_only_claims_changed_text() {
    let d = repo();
    let r = d.path();
    fs::write(r.join("status.fluxx"), "send SAVE_CONFLICT here\n").unwrap();
    commit(r, "initial text");
    git(r, &["switch", "-qc", "portable"]);
    fs::write(r.join("status.fluxx"), "send SAVE_CONFLICT elsewhere\n").unwrap();
    let rev = commit(r, "different text");
    git(r, &["switch", "-q", "main"]);
    let ask = || {
        weave(
            r,
            &[
                "ask",
                "Find SAVE_CONFLICT",
                "--branches",
                "--anchor",
                "SAVE_CONFLICT",
            ],
        )
    };
    let out = ask();
    let found = alternatives(&out);
    assert_eq!(found.len(), 1, "{out}");
    let ev = &found[0]["evidence"][0];
    assert_eq!(ev["revision"], rev);
    assert_eq!(ev["basis"], "text");
    assert_eq!(ev["role"], "branch_occurrence");
    assert!(!out.to_string().contains("elsewhere"));
    fs::write(
        r.join("status.fluxx"),
        "# unrelated\nsend SAVE_CONFLICT elsewhere\n",
    )
    .unwrap();
    assert!(alternatives(&ask()).is_empty());
}

#[test]
fn branch_candidates_follow_content_and_never_switch_the_checkout() {
    let d = repo();
    let root = d.path();
    git(root, &["switch", "-qc", "persistent-keys"]);
    fs::write(root.join("state.py"), NEW).unwrap();
    let rev = commit(root, "durable key");
    git(root, &["switch", "-q", "main"]);
    let initial = git(root, &["rev-parse", "HEAD"]);
    let first = weave(root, &["ask", TASK, "--stateless", "--branches"]);
    let branch = alternatives(&first);
    assert_eq!(branch.len(), 1, "{first}");
    let ev = &branch[0]["evidence"];
    assert!(
        ev.as_array()
            .unwrap()
            .iter()
            .any(|e| e["branch"] == "persistent-keys"
                && e["revision"] == rev
                && e["path"] == "state.py")
    );
    assert!(
        ev.as_array()
            .unwrap()
            .iter()
            .any(|e| e["revision"].is_null() && e["path"] == "state.py")
    );
    assert_eq!(git(root, &["rev-parse", "HEAD"]), initial);
    assert_eq!(git(root, &["status", "--porcelain"]), "");
    assert!(!root.join(".weave").exists());
    weave(root, &["setup"]);
    assert_eq!(alternatives(&weave(root, &["ask", TASK])).len(), 1);
    assert!(alternatives(&weave(root, &["ask", TASK, "--no-branches"])).is_empty());
    assert!(alternatives(&weave(root, &["ask", "fix unrelated invoice"])).is_empty());
    // Equivalent live work, then a real cherry-pick and revert.
    fs::write(root.join("state.py"), NEW).unwrap();
    assert!(alternatives(&weave(root, &["ask", TASK])).is_empty());
    fs::write(root.join("state.py"), OLD).unwrap();
    git(root, &["cherry-pick", &rev]);
    assert!(alternatives(&weave(root, &["ask", TASK])).is_empty());
    git(root, &["revert", "--no-edit", "HEAD"]);
    assert_eq!(alternatives(&weave(root, &["ask", TASK])).len(), 1);
    git(root, &["branch", "-f", "persistent-keys", "main"]);
    assert!(alternatives(&weave(root, &["ask", TASK])).is_empty());
    git(root, &["branch", "-f", "persistent-keys", &rev]);
    git(root, &["branch", "duplicate", &rev]);
    assert_eq!(alternatives(&weave(root, &["ask", TASK])).len(), 1);
    git(root, &["branch", "-D", "persistent-keys", "duplicate"]);
    assert!(alternatives(&weave(root, &["ask", TASK])).is_empty());
    assert_eq!(git(root, &["status", "--porcelain"]), "");
}

#[test]
fn linked_worktrees_keep_uncommitted_edits_local() {
    let d = repo();
    let temp = tempdir().unwrap();
    let sibling = temp.path().join("linked");
    let root = d.path();
    git(
        root,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "alt",
            sibling.to_str().unwrap(),
        ],
    );
    fs::write(sibling.join("other.py"), "def secret_rename(): pass\n").unwrap();
    weave(root, &["setup"]);
    weave(&sibling, &["setup"]);
    let answer = weave(root, &["ask", "find secret_rename"]);
    assert!(
        answer["findings"].as_array().unwrap().is_empty(),
        "{answer}"
    );
    let local = weave(&sibling, &["ask", "find secret_rename"]);
    assert_eq!(local["findings"][0]["evidence"][0]["path"], "other.py");
    assert_ne!(
        fs::read(root.join(".weave/project")).unwrap(),
        fs::read(sibling.join(".weave/project")).unwrap()
    );
    fs::write(sibling.join("state.py"), NEW).unwrap();
    let new = commit(&sibling, "add new route");
    let answer = weave(root, &["ask", TASK]);
    assert!(
        alternatives(&answer)
            .iter()
            .any(|f| f.to_string().contains(&new))
    );
    assert_eq!(fs::read_to_string(root.join("state.py")).unwrap(), OLD);
    assert_eq!(git(root, &["branch", "--show-current"]), "main");
}

#[test]
fn ignore_unrelated_edits_in_the_same_file_and_tracked_private_paths() {
    let d = repo();
    let root = d.path();
    git(root, &["switch", "-qc", "experimental"]);
    fs::write(
        root.join("state.py"),
        format!("{OLD}\ndef print_report(): pass\n"),
    )
    .unwrap();
    fs::create_dir(root.join("private")).unwrap();
    fs::write(
        root.join("private/test.py"),
        "def restore_snapshot_secret(): pass\n",
    )
    .unwrap();
    git(root, &["add", "--force", "private/test.py"]);
    commit(root, "separate work");
    git(root, &["switch", "-q", "main"]);
    let answer = weave(root, &["ask", TASK, "--branches", "--stateless"]);
    assert!(alternatives(&answer).is_empty(), "{answer}");
    assert!(!answer.to_string().contains("private"));
    assert!(
        alternatives(&weave(
            root,
            &["ask", "restore_snapshot_secret", "--branches"]
        ))
        .is_empty()
    );
}
