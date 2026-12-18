//! Installing a private executable is separate from installing guidance.
use serde_json::Value;
use std::{
    env, fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn run(exe: &Path, root: &Path, args: &[&str]) -> Output {
    Command::new(exe)
        .current_dir(root)
        .env("PATH", "")
        .args(args)
        .arg("--json")
        .output()
        .unwrap()
}
fn json(exe: &Path, root: &Path, args: &[&str]) -> Value {
    let o = run(exe, root, args);
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    serde_json::from_slice(&o.stdout).unwrap()
}
fn local(root: &Path) -> std::path::PathBuf {
    root.join(".weave")
        .join(format!("weave{}", env::consts::EXE_SUFFIX))
}

#[test]
fn current_guides_with_windows_newlines_stay_installed_without_rewriting_edits() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let exe = Path::new(env!("CARGO_BIN_EXE_weave"));
    json(exe, p, &["setup", "--instructions"]);
    for name in ["weave-task", "weave-init"] {
        let path = p.join(".agents/skills").join(name).join("SKILL.md");
        let original = fs::read_to_string(&path).unwrap();
        let crlf = original.replace("\r\n", "\n").replace('\n', "\r\n");
        fs::write(&path, &crlf).unwrap();
        assert_eq!(json(exe, p, &["status"])["project_skills"], "installed");
        json(exe, p, &["setup", "--instructions"]);
        assert_eq!(fs::read_to_string(&path).unwrap(), crlf);
        for edit in [format!("{crlf}!"), crlf.replacen("\r\n", "\n", 1)] {
            fs::write(&path, &edit).unwrap();
            assert!(!run(exe, p, &["setup", "--instructions"]).status.success());
            assert_eq!(fs::read_to_string(&path).unwrap(), edit);
        }
        fs::write(&path, &crlf).unwrap();
    }
}
#[test]
fn local_copy_requires_opt_in_and_can_be_used_stateless_after_relocation() {
    let tmp = tempdir().unwrap();
    let dir = tmp.path().join("project with spaces");
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("show.py"), "def publish(row): return row\n").unwrap();
    let exe = Path::new(env!("CARGO_BIN_EXE_weave"));
    let base = json(exe, &dir, &["setup"]);
    assert!(!local(&dir).exists());
    let guided = json(exe, &dir, &["setup", "--instructions"]);
    assert_eq!(guided["snapshot"], base["snapshot"]);
    assert!(!local(&dir).exists());
    let installed = json(exe, &dir, &["setup", "--local-cli", "--instructions"]);
    assert_eq!(installed["delivery"]["verified"], false);
    assert_eq!(
        installed["local_cli"],
        format!(".weave/weave{}", env::consts::EXE_SUFFIX)
    );
    assert_eq!(fs::read(local(&dir)).unwrap(), fs::read(exe).unwrap());
    let guide = fs::read_to_string(dir.join(".agents/skills/weave-task/SKILL.md")).unwrap();
    assert!(guide.contains(".weave") && guide.contains("trusted") && guide.contains("unavailable"));
    assert!(!dir.join(".codex").exists());
    let args = ["scan", "--anchor", "show.py#publish"];
    let r = json(&local(&dir), &dir, &args);
    assert_eq!(r["snapshot"], base["snapshot"]);
    assert_eq!(r["mode"], "project");
    json(&local(&dir), &dir, &["setup", "--local-cli"]);
    let moved = tmp.path().join("renamed folder");
    fs::rename(&dir, &moved).unwrap();
    let graph = fs::read(moved.join(".weave/graph.v1")).unwrap();
    let one = json(
        &local(&moved),
        &moved,
        &["scan", "--stateless", "--anchor", "show.py#publish"],
    );
    assert_eq!(one["findings"], r["findings"]);
    assert!(
        !run(&local(&moved), &moved, &["setup", "--local-cli"])
            .status
            .success()
    );
    assert_eq!(fs::read(moved.join(".weave/graph.v1")).unwrap(), graph);
}
#[test]
fn a_conflicting_copy_or_edited_workflow_blocks_installation_before_refresh() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let exe = Path::new(env!("CARGO_BIN_EXE_weave"));
    let args = ["setup", "--instructions", "--local-cli"];
    json(exe, p, &["setup"]);
    let original = fs::read(p.join(".weave/graph.v1")).unwrap();
    fs::write(p.join("new.py"), "def new_code(): pass\n").unwrap();
    fs::write(local(p), b"unrelated file").unwrap();
    assert!(!run(exe, p, &args).status.success());
    assert_eq!(fs::read(local(p)).unwrap(), b"unrelated file");
    assert!(!p.join("AGENTS.md").exists());
    fs::remove_file(local(p)).unwrap();
    fs::write(
        p.join("AGENTS.md"),
        "<!-- weave:task -->\nCustom instructions\n",
    )
    .unwrap();
    assert!(!run(exe, p, &args).status.success());
    assert!(!local(p).exists());
    assert_eq!(fs::read(p.join(".weave/graph.v1")).unwrap(), original);
}
