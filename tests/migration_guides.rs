//! A release carries the same project-independent prompts on disk and in the CLI.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

#[test]
fn release_prompts_are_portable_and_read_only_in_an_unprepared_directory() {
    let caller = tempfile::tempdir().unwrap();
    let guide = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_weave"))
            .env("PATH", "")
            .current_dir(caller.path())
            .arg("guide")
            .args(args)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        output.stdout
    };
    let project: Value = serde_json::from_slice(&guide(&["project", "--json"])).unwrap();
    let revision = project["prompt_revision"].as_str().unwrap();
    let generation = project["extractor"].as_u64().unwrap();
    assert!(revision.starts_with(&format!("{generation}-r")));
    let history = Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/migrations");
    let index = fs::read_to_string(history.join("README.md")).unwrap();
    for topic in ["update", "migrate"] {
        let relative = format!("{revision}/{topic}.md");
        let prompt = fs::read_to_string(history.join(&relative)).unwrap();
        assert!(index.contains(&relative));
        assert!(prompt.contains(revision));
        assert_eq!(guide(&[topic]), prompt.as_bytes());
        let data: Value = serde_json::from_slice(&guide(&[topic, "--json"])).unwrap();
        assert_eq!(data["prompt_revision"], revision);
        assert_eq!(data["guide"], prompt);
        assert_eq!(data["extractor"], generation);
        assert_eq!(data["topic"], topic);
    }
    assert_eq!(guide(&["migration"]), guide(&["migrate"]));
    assert_eq!(fs::read_dir(caller.path()).unwrap().count(), 0);
}
