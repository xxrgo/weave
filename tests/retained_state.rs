//! A later use can change the cost and correctness of saving a value.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn run(p: &Path, args: &[&str], body: &[u8]) -> Value {
    let mut proc = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env_clear()
        .env("PATH", "")
        .args(args)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    proc.stdin.take().unwrap().write_all(body).unwrap();
    let out = proc.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn scan(p: &Path, k: &str) -> Value {
    run(p, &["scan", "--anchor", k, "--stateless"], b"")
}
fn has(r: &Value, k: &str) -> bool {
    r["investigation"]["evidence"]
        .as_array()
        .is_some_and(|es| es.iter().any(|e| e["role"] == k))
}
fn proposal(p: &Path, key: &str, file: &str, contents: &str) -> Value {
    run(
        p,
        &[
            "what-if",
            "--stateless",
            "--scan",
            "--anchor",
            key,
            "--replace",
            file,
        ],
        contents.as_bytes(),
    )
}
const STORAGE: &str = r#"struct Pack {
    text:String,
    spare:String,
    starts:Vec<usize>,
    index:Vec<usize>,
}
impl Pack {
    fn enter(&mut self, word:&str) {
        self.starts.push(self.text.len());
        self.text.push_str(word);
    }
    fn matches(&mut self, key:&str) -> bool {
        match self.starts.pop() {
            Some(i) => {
                let label = &self.text[i..];
                label == key
            }
            None => false
        }
    }
    fn remove(&mut self) -> String {
        self.text.split_off(self.starts.pop().unwrap())
    }
    fn count(&self) -> usize { self.starts.len() }
}
"#;

#[test]
fn two_different_consumers_make_the_lifetime_question_concrete() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("a.rs"), STORAGE).unwrap();
    for key in [
        "a.rs#Pack::enter",
        "a.rs#Pack::matches",
        "a.rs#Pack::remove",
        "a.rs:10",
        "a.rs:12",
        "a.rs:15",
        "a.rs:22",
    ] {
        let r = scan(p, key);
        for role in [
            "saved_offset",
            "payload_append",
            "suffix_read",
            "suffix_take",
        ] {
            assert!(has(&r, role), "{key} {role} {r}");
        }
        let q = r["investigation"]["check"].as_str().unwrap();
        assert!(
            q.contains("enter") && q.contains("matches") && q.contains("remove") && q.contains('?')
        );
    }
    for key in ["a.rs#Pack::count", "a.rs:16"] {
        assert!(!has(&scan(p, key), "payload_append"));
    }
    let cold = run(p, &["scan", "--stateless"], b"");
    assert!(has(&cold, "payload_append"));
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], b"");
    let warm = run(p, &["scan"], b"");
    assert_eq!(cold["investigation"], warm["investigation"]);
    let anchor = "a.rs#Pack::enter";
    let revised = STORAGE.replace("label == key", "label.len() == key.len()");
    let edit = proposal(p, anchor, "a.rs", &revised);
    assert_eq!(
        edit["before"]["investigation"]["check"],
        edit["after"]["investigation"]["check"]
    );
    assert_eq!(edit["replay_experiment"]["reason"], "shared_path_changed");
    assert!(
        proposal(p, anchor, "a.rs", &format!("\n{STORAGE}"))
            .get("replay_experiment")
            .is_none()
    );
    assert_eq!(fs::read_to_string(p.join("a.rs")).unwrap(), STORAGE);
}

#[test]
fn mismatched_buffers_and_positions_cannot_be_merged() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("a.rs"), STORAGE).unwrap();
    let anchor = "a.rs#Pack::enter";
    assert!(has(&scan(p, anchor), "payload_append"));
    for s in [
        STORAGE.replace("push(self.text.len())", "push(self.spare.len())"),
        STORAGE.replace("self.text.push_str", "self.spare.push_str"),
        STORAGE.replace("&self.text[i..]", "&self.spare[i..]"),
        STORAGE.replace("self.text.split_off", "self.spare.split_off"),
        STORAGE.replace("match self.starts", "match self.index"),
        STORAGE.replace("self.starts.pop().unwrap()", "self.index.pop().unwrap()"),
        STORAGE.replace("let label", "let i = 0; let label"),
        STORAGE.replace("self.text[i..]", "self.text[..i]"),
        STORAGE.replace("self.text[i..]", "self.text[i+1..]"),
        STORAGE.replace("self.text[i..]", "self.text[0..]"),
        STORAGE.replace(
            "self.text.push_str",
            "self.text.clear(); self.text.push_str",
        ),
        STORAGE.replace("self.text.push_str(word);", ""),
        STORAGE.replace("fn remove", "}\nimpl Other {\n    fn remove"),
        STORAGE.replace("text:String", "text:Custom"),
        STORAGE.replace("starts:Vec<usize>", "starts:LinkedList<usize>"),
    ] {
        let q = proposal(p, anchor, "a.rs", &s);
        assert!(!has(&q["after"], "payload_append"), "{s} {q}");
        assert!(q.get("replay_experiment").is_some());
    }
}

#[test]
fn named_pops_and_an_unwrapped_offset_can_select_the_same_byte_buffer() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let code = "struct Store { log: Vec<u8>, marks: Vec<usize> }\nimpl Store {\n fn save(&mut self,v:&[u8]){\n  self.marks.push(self.log.len());\n  self.log.extend_from_slice(v);\n }\n fn size(&mut self)->Option<usize>{\n  let k=self.marks.pop()?;\n  Some(self.log[k..].len())\n }\n fn keep(&mut self)->Vec<u8>{\n  let n=self.marks.pop().unwrap();\n  self.log.split_off(n)\n }\n}\n";
    for (s, allowed) in [
        (code.to_owned(), true),
        (code.replace("let k=self.marks.pop()?", "let k=0"), false),
        (
            code.replace("let n=self.marks.pop().unwrap()", "let n=self.marks.len()"),
            false,
        ),
        (
            code.replace(
                "let k=self.marks.pop()?;",
                "let k=self.marks.pop()?; let k=1;",
            ),
            false,
        ),
        (
            code.replace("self.log.split_off(n)", "self.log.split_off(n+1)"),
            false,
        ),
    ] {
        fs::write(p.join("s.rs"), &s).unwrap();
        let r = scan(p, "s.rs#Store::save");
        assert_eq!(has(&r, "payload_append"), allowed, "{s} {r}");
    }
}

const RESTORE: &str = "class Panel:\n    def apply(self,value):\n        self.total+=value\n    def draw(self,amount):\n        self.apply(amount)\n        return self.total\n    def load(self, fields):\n        self.__dict__ = fields\n";
#[test]
fn a_state_installation_is_a_dispatch_question_not_a_measured_path() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("ui.py"), RESTORE).unwrap();
    let key = "ui.py#Panel::draw";
    let r = scan(p, key);
    assert!(has(&r, "state_install") && has(&r, "dispatch_check"), "{r}");
    assert!(!has(&r, "producer"));
    assert!(!has(&scan(p, "ui.py:6"), "state_install"));
    for alt in [
        RESTORE.replace("self.__dict__", "self.apply"),
        RESTORE.replace("fields\n", "replacement\n"),
        RESTORE.replace("def load", "def __init__"),
        RESTORE.replace("    def load", "class Separate:\n    def load"),
        RESTORE.replace("self.__dict__", "other.__dict__"),
        RESTORE.replace(
            "self.apply(amount)",
            "self.apply = other\n        self.apply(amount)",
        ),
        RESTORE.replace("self.apply(amount)", "other.apply(amount)"),
    ] {
        let pair = proposal(p, key, "ui.py", &alt);
        assert!(!has(&pair["after"], "state_install"), "{alt} {pair}");
    }
    let change = proposal(
        p,
        key,
        "ui.py",
        &RESTORE.replace("= fields\n", "= fields\n        self.total += 1\n"),
    );
    assert_eq!(change["replay_experiment"]["reason"], "shared_path_changed");
}
