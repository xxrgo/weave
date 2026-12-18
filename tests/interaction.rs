//! Contrasts from actual asserted inputs, without interpreting the task as a command.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

const APP: &str = "def finish_edit(closing, retrying):\n    if closing:\n        flush()\n    if retrying:\n        reschedule()\n    return True\n";
const CASES: &str = "from editor import finish_edit\ndef test_close():\n    assert finish_edit(True, False)\ndef test_retry():\n    assert finish_edit(False, True)\n";
const TOGETHER: &str = "def test_both():\n    assert finish_edit(True, True)\n";

fn run(root: &Path, args: &[&str], body: &str) -> Value {
    let mut p = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .arg("--json")
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    let out = p.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn inspect(p: &Path) -> Value {
    run(p, &["ask", "--anchor", "editor.py#finish_edit"], "")
}
fn interaction(report: &Value) -> bool {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["kind"] == "interaction")
}

#[test]
fn review_joins_independent_assertions_and_withdraws_on_a_combined_case() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(p.join("editor.py"), APP).unwrap();
    fs::write(p.join("test_editor.py"), CASES).unwrap();
    let report = inspect(p);
    let hit = &report["findings"][0];
    assert_eq!(hit["kind"], "interaction", "{report}");
    assert_eq!(hit["standing"], "question");
    for (path, line) in [
        ("editor.py", 2),
        ("editor.py", 4),
        ("test_editor.py", 3),
        ("test_editor.py", 5),
    ] {
        assert!(
            hit["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["path"] == path && e["line"] == line)
        );
    }
    assert!(hit["check"].as_str().unwrap().contains("closing=true"));
    assert!(hit["check"].as_str().unwrap().contains("retrying=true"));
    assert!(hit["objection"].as_str().unwrap().contains("indirect"));
    assert_eq!(
        run(p, &["ask", "Review finish_edit"], "")["findings"],
        report["findings"]
    );
    assert!(!interaction(&run(p, &["ask", "Where is finish_edit?"], "")));
    run(p, &["setup"], "");
    let proposed = format!("{CASES}{TOGETHER}");
    let comparison = run(
        p,
        &[
            "what-if",
            "--anchor",
            "editor.py#finish_edit",
            "--replace",
            "test_editor.py",
        ],
        &proposed,
    );
    assert!(interaction(&comparison["before"]));
    assert!(!interaction(&comparison["after"]));
    assert_eq!(inspect(p)["findings"], report["findings"]);
    fs::write(p.join("test_editor.py"), proposed).unwrap();
    assert!(!interaction(&inspect(p)));
}

#[test]
fn incomplete_foreign_dynamic_or_coupled_inputs_do_not_support_an_interaction() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    for (source, tests) in [
        (
            APP.to_owned(),
            CASES.replace("from editor", "from other.editor"),
        ),
        (APP.to_owned(), CASES.replace("False, True", "True, False")),
        (
            APP.to_owned(),
            format!("{CASES}def test_table(c, r):\n    assert finish_edit(c, r)\n"),
        ),
        (
            APP.to_owned(),
            format!("{CASES}def test_other():\n    finish_edit(True, True)\n"),
        ),
        (
            APP.replace("if retrying:", "elif retrying:"),
            CASES.to_owned(),
        ),
        (APP.replace("flush()", "return False"), CASES.to_owned()),
        (APP.replace("flush()", "retrying = False"), CASES.to_owned()),
        (
            APP.replace("if retrying:", "if retrying and not closing:"),
            CASES.to_owned(),
        ),
    ] {
        fs::write(p.join("editor.py"), &source).unwrap();
        fs::write(p.join("test_editor.py"), &tests).unwrap();
        assert!(!interaction(&inspect(p)), "{source} {tests}");
    }
}
