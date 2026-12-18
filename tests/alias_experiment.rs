//! A method assigned just before invocation must stay a question with both sites.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn query(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env("PATH", "")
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

const SRC: &str = r#"class Reader:
    def project(self, item):
        if item.disabled:
            raise ValueError()
        return item

    def display(self, item):
        local = self.project
        return local(item).score
"#;

#[test]
fn projected_bound_method_keeps_the_assignment_call_and_control() {
    let t = tempdir().unwrap();
    let p = t.path();
    let file = p.join("case.py");
    fs::write(&file, SRC).unwrap();
    let cold = query(p, &["scan", "--stateless"]);
    assert_eq!(cold["findings"], serde_json::json!([]));
    assert!(!p.join(".weave").exists());
    let exp = &cold["investigation"];
    assert!(exp["check"].as_str().unwrap().contains("project"), "{exp}");
    for (role, line) in [
        ("method_binding", 8),
        ("producer_call", 9),
        ("producer", 2),
        ("producer_condition", 3),
    ] {
        assert!(
            exp["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["line"] == line && e["role"] == role),
            "{exp}"
        );
    }
    query(p, &["setup"]);
    for selector in ["case.py#Reader::display", "case.py:8-9", "case.py:8"] {
        assert_eq!(
            &query(p, &["scan", "--anchor", selector])["investigation"],
            exp
        );
    }
    for other in [
        SRC.replace("self.project", "other.project"),
        SRC.replace("local = self.project", "self = item.actor\n        local = self.project"),
        SRC.replace("local = self.project", "self.project = item.project\n        local = self.project"),
        SRC.replace("local = self.project", "global local\n        local = self.project"),
        SRC.replace("local = self.project", "if item.enabled:\n            self.project = item.project\n        local = self.project"),

        SRC.replace("self.project", "self.child.project"),
        SRC.replace(
            "self.project",
            "self.project if item.enabled else self.skip",
        ),
        SRC.replace(
            "return local",
            "local = item.fallback\n        return local",
        ),
        SRC.replace("return local", "notify()\n        return local"),
        SRC.replace("return local", "return lambda: local"),
        SRC.replace("local(item)", "local()"),
        SRC.replace("local = self.project", "local, other = self.project, item"),
        SRC.replace(
            "local = self.project",
            "if item.enabled:\n            local = self.project",
        ),
    ] {
        fs::write(&file, &other).unwrap();
        let next = query(p, &["scan"]);
        assert!(
            next["investigation"].get("evidence").is_none(),
            "{other}\n{next}"
        );
        assert_eq!(
            next["investigation"],
            query(p, &["scan", "--stateless"])["investigation"]
        );
    }
    fs::write(&file, SRC).unwrap();
    assert_eq!(query(p, &["scan"])["investigation"], *exp);
}

#[test]
fn ignored_return_remains_an_effect_question_with_a_local_method_name() {
    let t = tempdir().unwrap();
    let p = t.path();
    let txt = SRC.replace(
        "return local(item).score",
        "local(item)\n        return item",
    );
    fs::write(p.join("case.py"), txt).unwrap();
    let report = query(p, &["scan"]);
    let exp = &report["investigation"];
    assert!(
        exp["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "discarded_call")
    );
    assert!(
        exp["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "method_binding")
    );
    assert!(exp["check"].as_str().unwrap().contains("project"));
}

#[test]
fn an_aliased_stage_end_must_match_both_the_receiver_and_method() {
    let t = tempdir().unwrap();
    let p = t.path();
    let text = r#"class Job:
    def run(self):
        self.meta()
        self.groups()

    def gate(self, name):
        return name

    def meta(self):
        output.start(self.gate("data"))
        output.complete()

    def groups(self):
        for group in self.results:
            group.start(self.gate(group.tag))
            commit = group.complete
            commit()
"#;
    let scan = |source: &str| {
        fs::write(p.join("case.py"), source).unwrap();
        query(p, &["scan", "--stateless"])["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|x| x["kind"] == "stage_pair")
            .cloned()
    };
    let pair = scan(text).expect("related stage");
    assert_eq!(pair["standing"], "question");
    assert!(
        pair["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "method_binding" && e["line"] == 16)
    );
    for wrong in [
        text.replace("group.complete", "other.complete"),
        text.replace("group.complete", "group.discard"),
        text.replace("commit()", "commit = other.complete\n            commit()"),
        text.replace("commit()", "later(commit)"),
        text.replace("commit()", "commit(0)"),
    ] {
        assert!(scan(&wrong).is_none(), "{wrong}");
    }
}

#[test]
fn an_alias_changes_the_evidence_without_losing_the_original_question() {
    let root = tempdir().unwrap();
    let p = root.path();
    let direct = SRC.replace(
        "local = self.project\n        return local",
        "return self.project",
    );
    fs::write(p.join("case.py"), &direct).unwrap();
    fs::write(p.join("proposal.txt"), SRC).unwrap();
    let comparison = query(
        p,
        &[
            "what-if",
            "--scan",
            "--replace",
            "case.py",
            "--with",
            "proposal.txt",
            "--stateless",
        ],
    );
    let a = &comparison["before"]["investigation"];
    let b = &comparison["after"]["investigation"];
    assert_eq!(a["check"], b["check"]);
    assert_ne!(a["evidence"], b["evidence"]);
    assert_eq!(
        comparison["replay_experiment"]["reason"],
        "experiment_support_changed"
    );
    assert_eq!(fs::read_to_string(p.join("case.py")).unwrap(), direct);
    assert!(!p.join(".weave").exists());
}
