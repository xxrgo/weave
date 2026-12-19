use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn invoke(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .env("WEAVE_MEMORY", "reports")
        .env("WEAVE_APPROVE", "true")
        .output()
        .unwrap()
}

#[test]
fn setup_cannot_authorize_a_notebook() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("app.py"), "def run(): return 1").unwrap();
    assert!(invoke(root, &["memory", "status"]).status.success());
    assert!(invoke(root, &["scan", "--stateless"]).status.success());
    assert!(!root.join(".weave").exists());
    assert!(invoke(root, &["setup"]).status.success());
    let dir = root.join(".weave");
    fs::write(
        dir.join("permissions.json"),
        r#"{"scope":"reports","approved":true}"#,
    )
    .unwrap();
    let graph = fs::read(dir.join("graph.v1")).unwrap();
    // No test-only privilege or fixture executable can open a production notebook.
    let fake = support::authorized()
        .current_dir(root)
        .args(SIMPLE)
        .output()
        .unwrap();
    assert!(!fake.status.success());
    let denied = invoke(
        root,
        &[
            "remember",
            "avoid a retry",
            "--at",
            "app.py:run",
            "--blocker",
            "ordering",
            "--check",
            "repeat twice",
        ],
    );
    assert_eq!(denied.status.code(), Some(3), "{denied:?}");
    assert!(!dir.join("records.v1.json").exists());
    for args in [
        &["forget", "0123456789abcdef"][..],
        &[
            "recheck",
            "0123456789abcdef",
            "--snapshot",
            "old",
            "--passed",
            "ok",
        ],
        &["memories"],
        &["impact"],
        &["memory", "allow", "reports"],
        &["memory", "export", "0123456789abcdef"],
    ] {
        let out = invoke(root, args);
        assert_eq!(out.status.code(), Some(3), "{args:?} {out:?}");
    }
    assert_eq!(graph, fs::read(dir.join("graph.v1")).unwrap());
    let r = invoke(root, &["memory", "status", "--json"]);
    let status: serde_json::Value = serde_json::from_slice(&r.stdout).unwrap();
    assert_eq!(status["scope"], "off");
    assert!(!dir.join("rechecks.v1.json").exists());
}

mod support;
use std::io::{BufRead, BufReader};
use std::process::Stdio;

struct Trial {
    project: tempfile::TempDir,
    authority: tempfile::TempDir,
}
impl Trial {
    fn new() -> Self {
        let t = Self {
            project: tempdir().unwrap(),
            authority: tempdir().unwrap(),
        };
        fs::write(
            t.project.path().join("app.py"),
            "def run(): return 1\ndef batch(): return 2\n",
        )
        .unwrap();
        fs::write(t.project.path().join("cases.py"), "assert run()==1").unwrap();
        t.ok(&["setup"]);
        t
    }
    fn cmd(&self) -> Command {
        let mut c = support::authorized();
        c.current_dir(self.project.path())
            .env("WEAVE_TEST_MACHINE", self.authority.path());
        c
    }
    fn ok(&self, args: &[&str]) -> serde_json::Value {
        let o = self.cmd().args(args).arg("--json").output().unwrap();
        assert!(o.status.success(), "{args:?} {o:?}");
        serde_json::from_slice(&o.stdout).unwrap()
    }
    fn denied(&self, args: &[&str]) {
        let o = self.cmd().args(args).output().unwrap();
        assert_eq!(o.status.code(), Some(3), "{args:?} {o:?}");
    }
    fn start(&self, args: &[&str]) -> (std::process::Child, String) {
        let mut child = self
            .cmd()
            .args(args)
            .stderr(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        let code = line.split_whitespace().nth(2).expect(&line).to_owned();
        (child, code)
    }
}
const SIMPLE: &[&str] = &[
    "remember",
    "old experiment",
    "--at",
    "app.py:run",
    "--blocker",
    "order",
    "--check",
    "compare",
];
const OPTION: &[&str] = &[
    "remember",
    "order matters",
    "--at",
    "app.py:run",
    "--blocker",
    "drops duplicates",
    "--check",
    "compare exact outputs",
    "--test",
    "cases.py",
    "--alternative",
    "batch calls",
    "--alternative-at",
    "app.py:batch",
    "--revisit",
    "preserves duplicates",
];

#[test]
fn owner_grant_is_scoped_and_revocation_hides_history_without_erasure() {
    let t = Trial::new();
    t.denied(OPTION);
    let auth = t.ok(&["memory", "allow", "alternatives"]);
    t.denied(SIMPLE);
    let id = t.ok(OPTION)["id"].as_str().unwrap().to_owned();
    let snapshot = t.ok(&["status"])["snapshot"].as_str().unwrap().to_owned();
    t.ok(&[
        "recheck",
        &id,
        "--snapshot",
        &snapshot,
        "--failed",
        "wrong order",
    ]);
    assert!(
        t.ok(&["scan", "--anchor", "app.py#run", "--revisit"])
            .to_string()
            .contains("batch calls")
    );
    let other = Trial::new();
    let o = other
        .cmd()
        .env("WEAVE_TEST_MACHINE", t.authority.path())
        .args(OPTION)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(3));
    t.ok(&["memory", "allow", "reports"]);
    t.ok(SIMPLE);
    let mut secret = SIMPLE.to_vec();
    secret.extend(["--because", "password = secret-example-value"]);
    assert!(!t.cmd().args(secret).output().unwrap().status.success());
    let dir = t.project.path().join(".weave");
    let bytes =
        || ["records.v1.json", "rechecks.v1.json"].map(|file| fs::read(dir.join(file)).unwrap());
    let before = bytes();
    t.ok(&["memory", "revoke"]);
    t.denied(&["memories"]);
    t.denied(&[
        "recheck",
        &id,
        "--snapshot",
        &snapshot,
        "--passed",
        "now matches",
    ]);
    t.denied(&["forget", &id]);
    for args in [
        &["scan", "--anchor", "app.py#run"][..],
        &["ask", "order matters"],
        &["map"],
    ] {
        assert!(!t.ok(args).to_string().contains("batch calls"));
    }
    assert_eq!(before, bytes());
    fs::write(
        t.authority.path().join(auth["identity"].as_str().unwrap()),
        "unknown",
    )
    .unwrap();
    t.denied(OPTION);
    assert_eq!(before, bytes());
}

#[test]
fn one_confirmation_cannot_authorize_another_action_or_attempt() {
    let t = Trial::new();
    t.ok(&["memory", "allow", "reports"]);
    let id = t.ok(OPTION)["id"].as_str().unwrap().to_owned();
    let (mut copy, code) = t.start(&["memory", "export", &id]);
    t.ok(&["memory", "confirm", "forget", &id, &code]);
    t.ok(&["memory", "confirm", "export", "0123456789abcdef", &code]);
    assert!(copy.try_wait().unwrap().is_none());
    t.ok(&["memory", "confirm", "export", &id, &code]);
    let out = copy.wait_with_output().unwrap();
    assert!(out.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&out.stdout).unwrap()["id"],
        id
    );
    let (mut forget, second) = t.start(&["forget", &id]);
    assert_ne!(code, second);
    t.ok(&["memory", "confirm", "forget", &id, &code]);
    assert!(forget.try_wait().unwrap().is_none());
    t.ok(&["memory", "confirm", "forget", &id, &second]);
    assert!(forget.wait().unwrap().success());
    assert_eq!(t.ok(&["memories"])["records"].as_array().unwrap().len(), 0);
}
