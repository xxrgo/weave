use serde_json::Value;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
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
fn run(root: &Path, args: &[&str]) -> Value {
    let out = command(root, args);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn raw_task_and_agent_selected_anchor_are_distinct_paths_to_evidence() {
    let d = tempdir().unwrap();
    let r = d.path();
    let task = "The gallery takes too long to open";
    let catalog = "def scan_tree(folder):\n    return list(folder)\n\ndef open_catalog(root, other):\n    entries = scan_tree(root)\n    return entries, scan_tree(root)\n";
    fs::write(r.join("catalog.py"), catalog).unwrap();
    let initial = run(r, &["setup", "--skills"]);
    assert_eq!(initial["task_guide"], "weave guide task");
    assert_eq!(initial["project_skills"], "installed");
    let guide = run(r, &["guide", "task"]);
    let text = guide["guide"].as_str().unwrap();
    assert!(text.contains("--anchor") && text.contains("review_targets") && text.contains("empty"));
    let raw = run(r, &["ask", task]);
    assert_eq!(raw["status"], "no_match");
    let map = run(r, &["status"]);
    let entry = &map["review_targets"][0];
    assert_eq!(entry["path"], "catalog.py");
    assert_eq!(entry["symbol"], "open_catalog");
    // In normal use the existing agent validates this mapping in the source.
    let anchor = entry["symbol"].as_str().unwrap();
    assert!(catalog.contains(&format!("def {anchor}(")));
    let answer = run(r, &["ask", task, "--anchor", anchor]);
    assert_eq!(answer["findings"][0]["kind"], "repeat");
    assert_eq!(answer["findings"][0]["evidence"][0]["line"], 5);
    fs::write(
        r.join("catalog.py"),
        catalog.replace("entries, scan_tree(root)", "entries, scan_tree(other)"),
    )
    .unwrap();
    let changed = run(r, &["ask", task, "--anchor", anchor]);
    assert!(
        changed["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["kind"] != "repeat")
    );
    assert_eq!(
        fs::read_to_string(r.join(".agents/skills/weave-task/SKILL.md")).unwrap(),
        text
    );
    assert!(r.join(".agents/skills/weave-init/SKILL.md").is_file());
    assert!(!r.join(".codex").exists());
}

#[test]
fn repeated_skill_setup_preserves_user_edits_and_other_workflows() {
    let d = tempdir().unwrap();
    let r = d.path();
    run(r, &["setup"]);
    assert!(!r.join(".agents").exists());
    let other = r.join(".agents/skills/other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("SKILL.md"), "local policy").unwrap();
    run(r, &["setup", "--skills"]);
    run(r, &["setup", "--skills"]);
    let custom = r.join(".agents/skills/weave-task/SKILL.md");
    fs::write(&custom, "customized").unwrap();
    assert!(!command(r, &["setup", "--skills"]).status.success());
    assert_eq!(fs::read_to_string(custom).unwrap(), "customized");
    assert_eq!(
        fs::read_to_string(other.join("SKILL.md")).unwrap(),
        "local policy"
    );
}

#[test]
fn an_agent_with_a_source_reference_needs_neither_a_prompt_nor_another_tool() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("list.py"),
        "def read_plan(key): return key\ndef price(items, plan):\n    for row in items:\n        rate=read_plan(plan)\n    return rate\n").unwrap();
    let direct = |args: &[&str]| {
        let o = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(root)
            .env("PATH", "")
            .args(args)
            .output()
            .unwrap();
        assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
        String::from_utf8(o.stdout).unwrap()
    };
    let first = direct(&["ask", "--anchor", "list.py#read_plan", "--stateless"]);
    assert!(!root.join(".weave").exists());
    direct(&["setup", "--instructions"]);
    for layer in [".agents", ".claude"] {
        let guide =
            fs::read_to_string(root.join(layer).join("skills/weave-task/SKILL.md")).unwrap();
        assert!(guide.contains("weave ask --anchor") && guide.contains("file#symbol"));
    }
    let normal = direct(&["ask", "--anchor", "list.py#read_plan"]);
    let json = direct(&["ask", "--anchor", "list.py#read_plan", "--json"]);
    let report: Value = serde_json::from_str(&json).unwrap();
    let hit = &report["findings"][0];
    assert_eq!(first, normal);
    for field in ["id", "summary", "alternative", "objection", "check"] {
        assert!(
            normal.contains(hit[field].as_str().unwrap()),
            "missing {field}"
        );
    }
    for e in hit["evidence"].as_array().unwrap() {
        assert!(normal.contains(&format!("list.py:{}", e["line"])));
    }
    assert!(normal.len() < json.len());
    for absent in [".ael", ".git", ".codex/hooks.json"] {
        assert!(!root.join(absent).exists());
    }
}
