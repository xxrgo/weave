//! A normal project route is useful even with no index or model.
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn weave(p: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(args)
        .env("PATH", "")
        .output()
        .unwrap()
}
fn ok(p: &Path, args: &[&str]) -> String {
    let o = weave(p, args);
    assert!(
        o.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&o.stderr)
    );
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn both_paths_install_standalone_skills_and_the_same_decision_point() {
    for args in [&["teach"][..], &["setup", "--instructions"]] {
        let d = tempdir().unwrap();
        let p = d.path();
        fs::write(p.join("app.py"), "def open_doc(): return 7\n").unwrap();
        let out = ok(p, &[args, &["--json"]].concat());
        let status: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(status["delivery"]["verified"], false);
        assert_eq!(status["project_instructions"]["codex"], "present");
        assert_eq!(p.join(".weave").exists(), args[0] == "setup");
        let route = ok(p, &["guide", "project"]);
        assert_eq!(fs::read_to_string(p.join("AGENTS.md")).unwrap(), route);
        for topic in [
            "task", "reframe", "invent", "systems", "unblock", "further", "init",
        ] {
            let skill = ok(p, &["guide", topic]);
            assert!(skill.starts_with(&format!("---\nname: weave-{topic}\ndescription: ")));
            let file = p.join(format!(".agents/skills/weave-{topic}/SKILL.md"));
            assert_eq!(fs::read_to_string(file).unwrap(), skill);
        }
        assert!(!p.join(".claude").exists() && !p.join("CLAUDE.md").exists());
        assert!(!p.join(".codex").exists());
        ok(p, args);
        assert_eq!(fs::read_to_string(p.join("AGENTS.md")).unwrap(), route);
    }
}

#[test]
fn an_edited_optional_skill_blocks_both_installers_before_writing() {
    let d = tempdir().unwrap();
    let p = d.path();
    let dir = p.join(".agents/skills/weave-further");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), "local").unwrap();
    for args in [&["teach"][..], &["setup", "--instructions"]] {
        assert!(!weave(p, args).status.success());
        for absent in [
            ".weave",
            ".agents/skills/weave-task",
            ".claude",
            "AGENTS.md",
            "CLAUDE.md",
        ] {
            assert!(!p.join(absent).exists());
        }
        assert_eq!(fs::read_to_string(dir.join("SKILL.md")).unwrap(), "local");
    }
}

#[test]
fn teach_updates_the_seven_skill_note_including_the_active_override() {
    let old = "<!-- weave:task -->\nUse weave-task for project questions and decisions. Reuse evidence or run a trusted weave scan (--anchor for a known location). Continue if unavailable.\nWhat could change the answer? Even after a good fix, ask which assumption you'd challenge for a dramatically better result. Pursue it within scope. Keep simple tasks simple. Use weave-init for setup.\n<!-- /weave:task -->\n";
    let d = tempdir().unwrap();
    let p = d.path();
    let base = p.join("AGENTS.md");
    let active = p.join("AGENTS.override.md");
    let imported = p.join("CLAUDE.md");
    let local = |s: &str| format!("Local\r\n{}Keep this rule.\r\n", s.replace('\n', "\r\n"));
    fs::write(&base, old).unwrap();
    fs::write(&active, local(old)).unwrap();
    fs::write(&imported, "@AGENTS.md\n").unwrap();
    let status: serde_json::Value = serde_json::from_str(&ok(p, &["setup", "--json"])).unwrap();
    let graph = p.join(".weave/graph.v1");
    let original = fs::read(&graph).unwrap();
    assert_eq!(status["project_instructions"]["codex"], "update_available");
    assert_eq!(fs::read_to_string(&active).unwrap(), local(old));
    let edited = local(old).replace("good fix", "local fix");
    fs::write(&active, &edited).unwrap();
    assert!(!weave(p, &["teach"]).status.success());
    assert_eq!(fs::read_to_string(&active).unwrap(), edited);
    assert_eq!(fs::read_to_string(&base).unwrap(), old);
    fs::write(&active, local(old)).unwrap();
    ok(p, &["teach"]);
    let current = ok(p, &["guide", "project"]);
    assert_eq!(fs::read_to_string(base).unwrap(), current);
    assert_eq!(fs::read_to_string(active).unwrap(), local(&current));
    assert_eq!(fs::read_to_string(imported).unwrap(), "@AGENTS.md\n");
    assert_eq!(fs::read(graph).unwrap(), original);
}

#[test]
fn only_an_intact_previous_route_can_be_upgraded() {
    let old = "<!-- weave:task -->\nFor ordinary project tasks, use the weave-task skill during the first investigation. Reuse relevant evidence already delivered. If a lookup is empty, check the actual project and retry with a verified --anchor when useful. Continue the task if Weave is unavailable. Use weave-init for setup.\n<!-- /weave:task -->\n";
    for nl in ["\n", "\r\n"] {
        let d = tempdir().unwrap();
        let p = d.path();
        let file = p.join("AGENTS.md");
        let surrounding = |s: &str| format!("\u{feff}Local\n{}Tail\r\n", s.replace('\n', nl));
        for other in [
            old.replace("ordinary", "special"),
            format!("{old}{old}"),
            format!("inline {old}"),
            old.replace("-->\nFor", "-->\r\nFor"),
        ] {
            let text = if other.contains("\r\n") {
                other
            } else {
                surrounding(&other)
            };
            fs::write(&file, &text).unwrap();
            assert!(!weave(p, &["teach"]).status.success());
            assert_eq!(fs::read_to_string(&file).unwrap(), text);
            assert!(!p.join(".agents").exists());
        }
        fs::write(&file, surrounding(old)).unwrap();
        ok(p, &["teach"]);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            surrounding(&ok(p, &["guide", "project"]))
        );
    }
}
