//! A rejected workflow upgrade must not strand the earlier index reader.
use std::{fs, path::Path, process::Command};

fn setup(root: &Path, mode: &str, ok: bool) {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .env_clear()
        .env("PATH", "")
        .current_dir(root)
        .arg("--root")
        .arg(root)
        .args(["setup", mode])
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn an_edited_workflow_blocks_preparation_before_the_old_graph_is_replaced() {
    for (file, mode) in [
        (".agents/skills/weave-task/SKILL.md", "--skills"),
        (".agents/skills/weave-init/LICENSE", "--skills"),
        (".agents/skills/weave-init/SKILL.md", "--instructions"),
        ("AGENTS.md", "--instructions"),
    ] {
        let t = tempfile::tempdir().unwrap();
        let p = t.path();
        fs::write(p.join("app.py"), "def show():return 3\n").unwrap();
        setup(p, "--instructions", true);
        let index = p.join(".weave/graph.v1");
        let mut old = fs::read(&index).unwrap();
        old[..4].copy_from_slice(&28u32.to_le_bytes());
        fs::write(&index, &old).unwrap();
        let guide = p.join(file);
        let pristine = fs::read_to_string(&guide).unwrap();
        let custom = if file == "AGENTS.md" {
            pristine.replace("weave-task", "local-policy")
        } else {
            format!("{pristine} ")
        };
        fs::write(&guide, &custom).unwrap();
        setup(p, mode, false);
        assert_eq!(fs::read_to_string(&guide).unwrap(), custom);
        assert!(
            fs::read(&index).unwrap() == old,
            "changed index on conflict with {file}"
        );
        fs::write(&guide, pristine).unwrap();
        setup(p, mode, true);
        assert_ne!(&fs::read(&index).unwrap()[..4], &old[..4]);
    }
}

#[test]
fn conflicting_local_instructions_do_not_initialize_a_fresh_checkout() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let existing = "<!-- weave:task -->\nCustom instructions\n<!-- /weave:task -->\n";
    fs::write(root.join("AGENTS.md"), existing).unwrap();
    setup(root, "--instructions", false);
    assert_eq!(
        fs::read_to_string(root.join("AGENTS.md")).unwrap(),
        existing
    );
    for name in [".weave", ".claude", ".agents", "CLAUDE.md"] {
        assert!(!root.join(name).exists());
    }
}
