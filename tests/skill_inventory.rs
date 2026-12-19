//! Installation state describes the bundled guides. Names alone do not establish ownership.
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};

fn invoke(root: &Path, args: &[&str]) -> String {
    let result = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}

#[test]
fn report_extra_entries_without_claiming_or_deleting_them() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    invoke(root, &["teach"]);
    let hosts = [".agents", ".claude"];
    let guide = invoke(root, &["guide", "task"]);
    for host in hosts {
        let base = root.join(host).join("skills");
        fs::create_dir(base.join("unrelated")).unwrap();
        fs::create_dir(base.join("weave-retired")).unwrap();
        fs::write(base.join("weave-retired/SKILL.md"), &guide).unwrap();
        fs::create_dir(base.join("weave-local")).unwrap();
        fs::write(base.join("weave-local/SKILL.md"), "personal guidance").unwrap();
    }
    for args in [
        &["teach", "--json"][..],
        &["setup", "--instructions", "--json"],
        &["setup", "--skills", "--json"],
        &["status", "--json"],
    ] {
        let r: Value = serde_json::from_str(&invoke(root, args)).unwrap();
        assert_eq!(r["project_skills"], "installed");
        assert_eq!(
            r["skill_review"]["additional_entries"],
            json!([
                ".agents/skills/weave-local",
                ".agents/skills/weave-retired",
                ".claude/skills/weave-local",
                ".claude/skills/weave-retired"
            ])
        );
        assert_eq!(r["skill_review"]["incomplete"], false);
        assert!(!r.to_string().contains("personal guidance"));
        if args[0] == "teach" {
            assert!(!root.join(".weave").exists());
        }
        for host in hosts {
            let base = root.join(host).join("skills");
            assert!(base.join("unrelated").is_dir());
            assert_eq!(
                fs::read_to_string(base.join("weave-retired/SKILL.md")).unwrap(),
                guide
            );
            assert_eq!(
                fs::read_to_string(base.join("weave-local/SKILL.md")).unwrap(),
                "personal guidance"
            );
        }
    }
    for args in [&["status"][..], &["teach"], &["setup", "--instructions"]] {
        let text = invoke(root, args);
        assert!(text.contains(".claude/skills/weave-local"));
        assert!(text.contains("ownership unknown"));
    }
}

#[test]
fn extra_skill_reporting_is_bounded_and_does_not_read_user_files() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path();
    let clean: Value =
        serde_json::from_str(&invoke(root, &["setup", "--skills", "--json"])).unwrap();
    assert_eq!(clean["skill_review"]["additional_entries"], json!([]));
    assert_eq!(clean["skill_review"]["incomplete"], false);
    let dir = root.join(".agents/skills");
    for n in 0..45 {
        fs::create_dir(dir.join(format!("weave-custom-{n:02}"))).unwrap();
    }
    fs::create_dir(dir.join("weave-extra private name")).unwrap();
    let r: Value = serde_json::from_str(&invoke(root, &["status", "--json"])).unwrap();
    assert_eq!(r["skill_review"]["incomplete"], true);
    assert_eq!(
        r["skill_review"]["additional_entries"]
            .as_array()
            .unwrap()
            .len(),
        32
    );
    assert!(!r.to_string().contains("private name"));
}
