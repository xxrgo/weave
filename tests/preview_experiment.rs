//! A different question about the proposal is no verdict on the original experiment.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

const INPUT: &str = r#"def render(value):
    if value < 0:
        raise ValueError()
    return value, str(value)

def size(value):
    return render(value)[0]

def content(value):
    return render(value)[1]
"#;

fn preview(path: &Path, body: &str, args: &[&str]) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(["what-if", "--scan", "--replace", "report.py"])
        .args(args)
        .current_dir(path)
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn a_new_experiment_preserves_the_original_check_without_making_a_finding() {
    let root = tempdir().unwrap();
    let p = root.path();
    let report = p.join("report.py");
    fs::write(&report, INPUT).unwrap();
    let compare =
        |src: &str| -> Value { serde_json::from_str(&preview(p, src, &["--json"])).unwrap() };
    let plain = compare(INPUT);
    assert!(
        plain["before"]["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("size")
    );
    assert!(plain.get("replay_experiment").is_none());
    let moved = compare(&format!("# heading\n{INPUT}"));
    assert!(moved.get("replay_experiment").is_none());
    for src in [
        INPUT.replace(
            "return render(value)[0]",
            "read = render\n    return read(value)[0]",
        ),
        INPUT.replace("return render(value)[0]", "return value"),
    ] {
        let changed = compare(&src);
        for version in ["before", "after"] {
            assert_eq!(changed[version]["status"], "no_match");
            assert_eq!(changed[version]["findings"], serde_json::json!([]));
        }
        assert_eq!(changed["before"], plain["before"]);
        assert_eq!(changed["withdrawn"], serde_json::json!([]));
        assert_eq!(changed["added"], serde_json::json!([]));
        assert_eq!(
            changed["replay_experiment"]["reason"],
            "different_experiment"
        );
        assert!(
            changed["after"]["investigation"]["check"]
                .as_str()
                .unwrap()
                .contains("content")
        );
        let text = preview(p, &src, &[]);
        assert!(text.contains(changed["replay_experiment"]["next"].as_str().unwrap()));
        assert!(text.contains("report.py:7"));
        assert!(changed.get("challenges").is_none());
    }
    let none = compare("def size(value): return value\n");
    assert_eq!(none["replay_experiment"]["reason"], "experiment_absent");
    assert_eq!(fs::read_to_string(report).unwrap(), INPUT);
    assert!(!p.join(".weave").exists());
}

#[test]
fn a_quiet_baseline_has_no_experiment_to_replay() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("report.py"), "def size(value): return value\n").unwrap();
    let result: Value = serde_json::from_str(&preview(p, INPUT, &["--json"])).unwrap();
    assert!(result.get("replay_experiment").is_none());
}
