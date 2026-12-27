//! A source or bundle user can install ordinary skill directories verbatim.
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

#[test]
fn each_portable_skill_matches_its_guide_and_licensed_project_copy() {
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
        let installed = root.join(".agents/skills").join(&relative);
        assert_eq!(bytes, fs::read(&installed).unwrap());
        assert_eq!(
            fs::read(installed.with_file_name("LICENSE")).unwrap(),
            include_bytes!("../LICENSE")
        );
        let text = String::from_utf8(bytes).unwrap();
        let (header, _) = text.split_once("\n---\n").unwrap();
        assert!(header.lines().any(|line| line == "license: MIT"));
        assert!(include_str!("../LICENSE").starts_with("MIT License\n"));
        assert!(!header.contains("disable-model-invocation") && !header.contains("user-invocable"));
        fs::write(&installed, text.replace('\n', "\r\n")).unwrap();
    }
    // Copied skills on Windows also work without rewriting their line endings.
    let before = fs::read(root.join(".agents/skills/weave-invent/SKILL.md")).unwrap();
    weave(&["teach"]);
    assert_eq!(
        fs::read(root.join(".agents/skills/weave-invent/SKILL.md")).unwrap(),
        before
    );
    assert!(!root.join(".weave").exists());
    assert!(!root.join(".claude").exists() && !root.join("CLAUDE.md").exists());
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

#[test]
fn edited_license_blocks_the_entire_skill_update() {
    let clean = tempdir().unwrap();
    let teach = || {
        Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(clean.path())
            .arg("teach")
            .output()
            .unwrap()
    };
    assert!(teach().status.success());
    let skills = clean.path().join(".agents/skills");
    let first = skills.join("weave-init/LICENSE");
    let last = skills.join("weave-further/LICENSE");
    fs::remove_file(&first).unwrap();
    let mut edited = fs::read(&last).unwrap();
    edited.push(b' ');
    fs::write(&last, &edited).unwrap();
    let result = teach();
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("weave-further/LICENSE"));
    assert!(!first.exists());
    assert_eq!(fs::read(last).unwrap(), edited);
}
