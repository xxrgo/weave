//! A passing case from one route is not a complete specification of another.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn scan(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn proof(r: &Value, role: &str) -> Option<u64> {
    r["investigation"]["evidence"]
        .as_array()?
        .iter()
        .find(|v| v["role"] == role)?["line"]
        .as_u64()
}
const CODE: &str = "def check(job, quick, full):\n    if quick:\n        if ready(job):\n            source = build(job)\n        send(job, source)\n        return\n    if full:\n        source = build(job)\n        if trim:\n            normalize(source)\n        store(source)\n";
#[test]
fn preserve_the_other_outcome_of_a_guard_before_borrowing_another_paths_rules() {
    let d = tempdir().unwrap();
    let p = d.path();
    let f = p.join("paths.py");
    fs::write(&f, CODE).unwrap();
    for selection in ["paths.py#check", "paths.py:3", "paths.py:8", "paths.py:5"] {
        let r = scan(p, &["scan", "--stateless", "--anchor", selection]);
        for (role, line) in [
            ("first_gate", 2),
            ("nested_gate", 3),
            ("first_use", 4),
            ("later_call", 5),
            ("other_gate", 7),
            ("other_use", 8),
            ("other_condition", 9),
        ] {
            assert_eq!(proof(&r, role), Some(line), "{selection} {r}");
        }
        assert!(
            r["investigation"]["follow_up"]
                .as_str()
                .unwrap()
                .contains("passing")
        );
    }
    assert!(!p.join(".weave").exists());
    scan(p, &["setup"]);
    let before = scan(p, &["scan", "--anchor", "paths.py#check"]);
    assert_eq!(proof(&before, "nested_gate"), Some(3));
    let proposal = tempdir().unwrap();
    let input = proposal.path().join("new.py");
    fs::write(&input, CODE.replace("ready(job)", "fresh(job)")).unwrap();
    let preview = scan(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "paths.py#check",
            "--replace",
            "paths.py",
            "--with",
            input.to_str().unwrap(),
        ],
    );
    assert_eq!(
        preview["before"]["investigation"]["check"],
        preview["after"]["investigation"]["check"]
    );
    assert_eq!(
        preview["replay_experiment"]["reason"],
        "shared_path_changed"
    );
    for code in [
        CODE.replace(
            "source = build(job)\n        if trim",
            "source = build(other)\n        if trim",
        ),
        CODE.replace(
            "source = build(job)\n        if trim",
            "source = emit(job)\n        if trim",
        ),
        CODE.replace("        return\n", "        next_step()\n"),
        CODE.replace("if full:", "if not quick:")
            .replace("send(job, source)", "other = source"),
        CODE.replace("build(job)", "build('sensitive')"),
    ] {
        fs::write(&f, code).unwrap();
        let r = scan(p, &["scan", "--anchor", "paths.py#check"]);
        assert!(proof(&r, "nested_gate").is_none(), "{r}");
    }
    fs::write(f, CODE).unwrap();
    assert_eq!(before, scan(p, &["scan", "--anchor", "paths.py#check"]));
}
#[test]
fn independent_flags_alone_do_not_establish_a_difference_in_handling() {
    let d = tempdir().unwrap();
    let p = d.path();
    let f = p.join("write.py");
    let source = "def emit(save, publish, preview):\n    state.preview = preview\n    if save:\n        send(state.batch)\n    if publish:\n        if save:\n            rewind()\n        commit(state.batch)\n";
    fs::write(&f, source).unwrap();
    let read = || scan(p, &["scan", "--stateless", "--anchor", "write.py#emit"]);
    let r = read();
    assert!(proof(&r, "first_gate").is_none());
    assert!(
        proof(
            &scan(p, &["scan", "--stateless", "--anchor", "write.py:2"]),
            "other_gate"
        )
        .is_none()
    );
    for x in [
        source.replace("if publish:", "if save:"),
        source.replace("commit(state.batch)", "commit(state.other)"),
        source.replace("if publish:", "elif publish:"),
        source.replace("state.batch", "False"),
        source.replace("state.batch", "private('value')"),
    ] {
        fs::write(&f, &x).unwrap();
        assert!(proof(&read(), "other_gate").is_none(), "{x}");
    }
}
