//! No personal settings or host process are required to check the portable setup.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn command(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap()
}
fn cli(root: &Path, args: &[&str]) -> Value {
    let result = command(root, args);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn project_install_only_targets_agents_and_keeps_hooks_optional() {
    let d = tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("item.py"), "def render(): pass").unwrap();
    let base = cli(r, &["setup"]);
    assert!(!r.join(".agents").exists() && !r.join(".claude").exists());
    let skills = cli(r, &["setup", "--skills"]);
    assert_eq!(skills["project_skills"], "installed");
    for kind in ["task", "init"] {
        let path = r.join(format!(".agents/skills/weave-{kind}/SKILL.md"));
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            cli(r, &["guide", kind])["guide"]
        );
    }
    assert!(!r.join(".claude").exists());
    assert!(!r.join("AGENTS.md").exists() && !r.join("CLAUDE.md").exists());
    let setup = cli(r, &["setup", "--instructions"]);
    assert_eq!(base["snapshot"], setup["snapshot"]);
    let guide = cli(r, &["guide", "project"]);
    let agents = fs::read_to_string(r.join("AGENTS.md")).unwrap();
    assert!(
        agents.contains("weave-task")
            && agents.contains("weave-init")
            && agents.contains("--anchor")
    );
    assert!(agents.contains(guide["guide"].as_str().unwrap().trim()));
    assert!(!r.join("CLAUDE.md").exists());
    assert!(!r.join(".codex").exists() && !r.join(".claude").exists());
    assert_eq!(cli(r, &["status"])["snapshot"], base["snapshot"]);
    cli(r, &["setup", "--instructions"]);
    assert_eq!(fs::read_to_string(r.join("AGENTS.md")).unwrap(), agents);
    assert!(!r.join("CLAUDE.md").exists() && !r.join(".claude").exists());
}

#[test]
fn explicit_steering_preserves_authored_bytes_and_never_replaces_edited_blocks() {
    let d = tempdir().unwrap();
    let r = d.path();
    let rules = b"\xef\xbb\xbf# Local\r\nKeep custom policy";
    for name in ["AGENTS.md", "CLAUDE.md"] {
        fs::write(r.join(name), rules).unwrap()
    }
    cli(r, &["setup", "--skills"]);
    for name in ["AGENTS.md", "CLAUDE.md"] {
        assert_eq!(fs::read(r.join(name)).unwrap(), rules)
    }
    cli(r, &["setup", "--instructions"]);
    let before = fs::read(r.join("AGENTS.md")).unwrap();
    assert_eq!(fs::read(r.join("CLAUDE.md")).unwrap(), rules);
    assert!(before.starts_with(rules));
    let text = std::str::from_utf8(&before).unwrap();
    assert!(text.contains("weave-task") && !text.contains("@AGENTS.md"));
    assert!(!text.replace("\r\n", "").contains('\n'));
    let edited = String::from_utf8(before)
        .unwrap()
        .replace("weave-task", "my-own-skill");
    fs::write(r.join("AGENTS.md"), &edited).unwrap();
    assert!(!command(r, &["setup", "--instructions"]).status.success());
    assert_eq!(fs::read_to_string(r.join("AGENTS.md")).unwrap(), edited);
}

#[test]
fn equivalent_findings_are_quiet_across_turns_but_changes_and_new_sessions_deliver() {
    let d = tempdir().unwrap();
    let r = d.path();
    let code = "def operation(data): return data\ndef prepare_batch(key):\n    existing = operation(key)\n    return operation(key)\n";
    fs::write(r.join("entry.py"), code).unwrap();
    cli(r, &["setup", "--codex"]);
    let config: Value =
        serde_json::from_slice(&fs::read(r.join(".codex/hooks.json")).unwrap()).unwrap();
    let key = config["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .last()
        .unwrap();
    let submit = |session: &str, turn: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(r)
            .args(["hook", "--project", key])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let payload = json!({"cwd":r,"hook_event_name":"UserPromptSubmit","session_id":session,"turn_id":turn,"prompt":"Improve prepare_batch"});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(payload.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap().stdout
    };
    assert!(!submit("a", "1").is_empty());
    assert!(submit("a", "2").is_empty());
    fs::write(r.join("unrelated.py"), "def random_extra(): pass").unwrap();
    assert!(submit("a", "3").is_empty());
    assert!(!submit("b", "1").is_empty());
    fs::write(r.join("entry.py"), format!("# moved\n{code}")).unwrap();
    assert!(!submit("a", "4").is_empty());
}

#[test]
fn guide_access_and_project_setup_do_not_depend_on_the_calling_agent() {
    let d = tempdir().unwrap();
    let root = d.path();
    for args in [
        &["guide", "task"][..],
        &["teach"],
        &["setup", "--skills"],
        &["setup", "--instructions"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(root)
            .env("CLAUDECODE", "1")
            .env("CLAUDE_CODE_SESSION_ID", "example")
            .args(args)
            .arg("--json")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let result: Value = serde_json::from_slice(&out.stdout).unwrap();
        if args[0] == "guide" {
            assert_eq!(
                result["guide"],
                include_str!("../skills/weave-task/SKILL.md")
            );
        } else {
            assert_eq!(result["project_skills"], "installed");
        }
        assert!(!root.join(".claude").exists() && !root.join("CLAUDE.md").exists());
    }
}
