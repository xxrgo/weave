//! A source or bundle user can install ordinary skill directories verbatim.
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

#[test]
fn each_portable_skill_is_identical_to_its_guide_and_both_installs() {
    let clean = tempdir().unwrap();
    let root = clean.path();
    let skills = Path::new(env!("CARGO_MANIFEST_DIR")).join("skills");
    let weave = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_weave"))
            .env("PATH", "")
            .current_dir(root)
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    weave(&["teach"]);
    for topic in [
        "init", "task", "reframe", "invent", "systems", "unblock", "further",
    ] {
        let relative = format!("weave-{topic}/SKILL.md");
        let bytes = fs::read(skills.join(&relative)).unwrap();
        assert_eq!(bytes, weave(&["guide", topic]));
        for host in [".agents", ".claude"] {
            let installed = root.join(host).join("skills").join(&relative);
            assert_eq!(bytes, fs::read(&installed).unwrap());
            let crlf = String::from_utf8(bytes.clone())
                .unwrap()
                .replace('\n', "\r\n");
            fs::write(&installed, crlf).unwrap();
        }
    }
    // Copied skills on Windows also work without rewriting their line endings.
    let before = fs::read(root.join(".agents/skills/weave-invent/SKILL.md")).unwrap();
    weave(&["teach"]);
    assert_eq!(
        fs::read(root.join(".agents/skills/weave-invent/SKILL.md")).unwrap(),
        before
    );
    assert!(!root.join(".weave").exists());
}

#[test]
fn a_read_only_explanation_in_an_unparsed_project_uses_no_notebook() {
    let clean = tempdir().unwrap();
    let root = clean.path();
    fs::write(root.join("prefs.ini"), "[folder]\npath=docs\n").unwrap();
    let run = |at: &str| {
        let output = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(root)
            .args(["scan", "--stateless", "--json", "--anchor", at])
            .output()
            .unwrap();
        assert!(output.status.success());
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };
    let answer = run("prefs.ini:2");
    assert_eq!(answer["findings"][0]["evidence"][0]["line"], 2);
    assert_eq!(answer["findings"][0]["evidence"][0]["path"], "prefs.ini");
    fs::write(root.join("prefs.ini"), "[folder]\npath=drafts\n").unwrap();
    assert_ne!(answer["snapshot"], run("prefs.ini:2")["snapshot"]);
    assert_eq!(fs::read_dir(root).unwrap().count(), 1);
}
