//! The short path is usable with the installed instructions alone.
mod support;
use serde_json::Value;
use std::{fs, path::Path};
use tempfile::tempdir;
fn run(p: &Path, args: &[&str]) -> String {
    let o = support::authorized()
        .current_dir(p)
        .env("PATH", "")
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}

#[test]
fn installed_task_has_a_small_default_and_optional_checks_in_the_binary() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(
        p.join("start.py"),
        "def choose(data): return sorted(data)[0]\n",
    )
    .unwrap();
    run(p, &["setup", "--instructions"]);
    let task = run(p, &["guide", "task"]);
    let checks = run(p, &["guide", "checks"]);
    let name = p.join(".agents/skills/weave-task/SKILL.md");
    assert_eq!(fs::read_to_string(name).unwrap(), task);
    assert!(!p.join(".claude").exists());
    for needed in [
        "weave scan",
        "--anchor",
        "--path",
        "plain text",
        "weave guide checks",
        "alternative",
        "independent",
        "--stateless",
        "weave impact",
        "weave what-if",
        "permission",
    ] {
        assert!(task.contains(needed), "{needed}");
    }
    assert!(task.len() < 2400);
    for needed in [
        "--serial-ms",
        "--premise",
        "revisit",
        "--revisit",
        "--check",
        "--must-hold",
        "Are you sure",
        "actually look",
    ] {
        assert!(checks.contains(needed), "{needed}");
    }
    assert!(!p.join(".codex").exists() && !p.join(".ael").exists());
}

#[test]
fn text_preserves_the_decision_counterexample_recheck_and_follow_references() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let store = "def pack(records): return {x.id:x for x in records}\ndef pick(records, key):\n    for r in records:\n        if r.id == key: return r\n    return None\n";
    fs::write(p.join("catalog.py"), store).unwrap();
    fs::write(
        p.join("entry.py"),
        "from catalog import pick\ndef display(records,key): return pick(records,key)\n",
    )
    .unwrap();
    run(p, &["setup", "--instructions"]);
    run(
        p,
        &[
            "remember",
            "preserve order",
            "--at",
            "catalog.py:pack",
            "--must-hold",
            "preserve duplicates",
            "--blocker",
            "last record wins",
            "--revisit",
            "all keys unique",
            "--check",
            "compare first and last",
        ],
    );
    for code in [store.to_string(), store.replace("return {", "return  {")] {
        fs::write(p.join("catalog.py"), &code).unwrap();
        let args = ["scan", "--anchor", "entry.py#display"];
        let text = run(p, &args);
        let full = run(p, &[&args[..], &["--json"]].concat());
        let parsed: Value = serde_json::from_str(&full).unwrap();
        let hit = &parsed["findings"][0];
        for k in ["summary", "alternative", "objection", "check", "id"] {
            assert!(text.contains(hit[k].as_str().unwrap()), "{text}");
        }
        for evidence in hit["evidence"].as_array().unwrap() {
            let loc = format!(
                "{}:{}",
                evidence["path"].as_str().unwrap(),
                evidence["line"]
            );
            assert!(
                text.contains(&loc) && text.contains(evidence["role"].as_str().unwrap()),
                "{text}"
            );
        }
        for link in parsed["follow"].as_array().unwrap() {
            assert!(text.contains(link["anchor"].as_str().unwrap()));
        }
        for fact in [
            "catalog.py#pack",
            "preserve duplicates",
            "last record wins",
            "all keys unique",
            "compare first and last",
            if code == store { "Reported" } else { "Recheck" },
        ] {
            assert!(text.contains(fact), "{fact} {text}");
        }
        assert!(text.len() < full.len());
    }
}

#[test]
fn a_review_or_feature_path_survives_an_unrelated_performance_question() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    let policy = "def save(doc, snapshot):\n    if snapshot:\n        return freeze(doc)\n    else:\n        return replay(doc)\ndef freeze(doc): return doc.bytes\ndef replay(doc): return doc.revisions\n";
    let state = "def finish(exiting, delayed):\n    if exiting:\n        close()\n    if delayed:\n        enqueue()\n    return True\n";
    let tests = "from state import finish\ndef test_finish(): assert finish(True,False)\ndef test_queued(): assert finish(False,True)\n";
    let ui = "from state import finish\nfrom history import save\ndef submit(close_now, pending):\n    finish(close_now,pending)\n    update()\ndef persist(doc, durable):\n    save(doc,durable)\n    display()\n";
    for (name, code) in [
        ("history.py", policy),
        ("state.py", state),
        ("test_state.py", tests),
        ("screen.py", ui),
        ("rank.py", "def choose(rows): return sorted(rows)[0]\n"),
    ] {
        fs::write(p.join(name), code).unwrap();
    }
    let broad = run(p, &["scan"]);
    for term in ["choose", "freeze", "replay", "exiting=true", "delayed=true"] {
        assert!(broad.contains(term), "{term} {broad}");
    }
    for (anchor, required, excluded) in [
        ("screen.py#submit", "delayed=true", "freeze"),
        ("screen.py:4", "exiting=true", "freeze"),
        ("screen.py#persist", "replay", "delayed=true"),
        ("screen.py:7", "freeze", "exiting=true"),
    ] {
        let text = run(p, &["scan", "--anchor", anchor]);
        assert!(
            text.contains(required) && !text.contains(excluded) && !text.contains("rank.py"),
            "{anchor} {text}"
        );
    }
    fs::write(
        p.join("test_state.py"),
        format!("{tests}def test_both(): assert finish(True,True)\n"),
    )
    .unwrap();
    assert!(!run(p, &["scan", "--anchor", "screen.py#submit"]).contains("delayed=true"));
}

#[test]
fn daily_setup_distinguishes_skills_project_cues_and_real_host_delivery() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let status = |args: &[&str]| serde_json::from_str::<Value>(&run(p, args)).unwrap();
    let base = status(&["setup", "--skills", "--json"]);
    assert_eq!(base["project_skills"], "installed");
    assert_eq!(base["project_instructions"]["codex"], "absent");
    assert!(!p.join("AGENTS.md").exists());
    let installed = status(&["setup", "--instructions", "--json"]);
    let route = &installed["project_instructions"];
    assert_eq!(route["codex"], "present");
    assert_eq!(installed["delivery"]["verified"], false);
    assert_eq!(
        status(&["status", "--json"])["project_instructions"],
        *route
    );
    fs::write(p.join("AGENTS.override.md"), "user policy\n").unwrap();
    let override_state = status(&["status", "--json"]);
    assert_eq!(override_state["project_instructions"]["codex"], "absent");
    let text = fs::read_to_string(p.join("AGENTS.md"))
        .unwrap()
        .replace("weave-task", "custom");
    fs::write(p.join("AGENTS.md"), &text).unwrap();
    fs::remove_file(p.join("AGENTS.override.md")).unwrap();
    let edited = status(&["status", "--json"]);
    assert_eq!(edited["project_instructions"]["codex"], "edited");
    assert_eq!(fs::read_to_string(p.join("AGENTS.md")).unwrap(), text);
    assert!(!p.join(".codex").exists());
}

#[test]
fn existing_claude_installations_and_imports_remain_untouched() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let dir = root.join(".claude/skills/weave-task");
    fs::create_dir_all(&dir).unwrap();
    let existing = [
        ("CLAUDE.md", "Local policy\r\n@AGENTS.md\r\n"),
        (
            ".claude/CLAUDE.md",
            "<!-- weave:task -->\nCustom route\n<!-- /weave:task -->\n",
        ),
        (".claude/settings.json", "{}\n"),
        (".claude/skills/weave-task/SKILL.md", "local changes\n"),
    ];
    for (file, text) in existing {
        fs::write(root.join(file), text).unwrap();
    }
    for args in [
        &["teach", "--json"][..],
        &["setup", "--instructions", "--json"],
        &["setup", "--skills", "--json"],
        &["status", "--json"],
    ] {
        let state: Value = serde_json::from_str(&run(root, args)).unwrap();
        assert!(state["project_instructions"].get("claude").is_none());
        assert_eq!(state["project_skills"], "installed");
        for (file, text) in existing {
            assert_eq!(fs::read_to_string(root.join(file)).unwrap(), text);
        }
        assert_eq!(
            fs::read_dir(root.join(".claude/skills")).unwrap().count(),
            1
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    }
}

#[test]
fn review_targets_prioritize_connected_code_and_provide_a_reusable_selector() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("__init__.py"), "").unwrap();
    fs::write(p.join("notes.txt"), "  \n\t\nstart here\n").unwrap();
    for name in ["zero.py", "alpha.py", "first.py"] {
        fs::write(
            p.join(name),
            "def main():\n    preflight()\n    launch()\n    render()\n    end()\n",
        )
        .unwrap();
    }
    let ui = "from core import lowest\nclass Widget:\n    def draw(self,data): return lowest(data)\nclass Banner:\n    def draw(self,data): return data\n";
    fs::write(p.join("front.py"), ui).unwrap();
    fs::write(
        p.join("core.py"),
        "def lowest(rows): return sorted(rows)[0]\n",
    )
    .unwrap();
    fs::write(
        p.join("engine.cpp"),
        "void Board::run(){paint();}\nvoid Board::paint(){}\n",
    )
    .unwrap();
    let data: Value = serde_json::from_str(&run(p, &["setup", "--json"])).unwrap();
    let targets = data["review_targets"].as_array().unwrap();
    assert_eq!(data["coverage"]["files"], 8);
    assert!(!targets.iter().any(|t| t["path"] == "__init__.py"));
    assert!(targets.iter().any(|t| t["anchor"] == "notes.txt:3"));
    assert_eq!(targets[0]["anchor"], "front.py#Widget::draw", "{targets:?}");
    assert!(
        targets
            .iter()
            .any(|v| v["anchor"] == "engine.cpp#Board::run")
    );
    for t in targets {
        let selector = t["anchor"].as_str().unwrap();
        let report: Value =
            serde_json::from_str(&run(p, &["scan", "--anchor", selector, "--json"])).unwrap();
        assert!(
            !report["findings"].as_array().unwrap().is_empty(),
            "{selector} {report}"
        );
    }
    let text = run(p, &["status"]);
    assert!(text.contains("front.py#Widget::draw"));
    fs::write(p.join("front.py"), ui.replace("from core", "from wrong")).unwrap();
    let changed: Value = serde_json::from_str(&run(p, &["status", "--json"])).unwrap();
    assert_ne!(
        changed["review_targets"][0]["anchor"],
        "front.py#Widget::draw"
    );
}
