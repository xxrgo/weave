//! The host obtains the owner's decision. Exercise review boundaries without
//! changing the real user's permissions or reading anyone's notebook.
mod support;
use serde_json::Value;
use std::{fs, path::Path, process::Output};
use tempfile::{TempDir, tempdir};

struct Trial {
    project: TempDir,
    machine: TempDir,
    user: TempDir,
}

impl Trial {
    fn new() -> Self {
        let trial = Self {
            project: tempdir().unwrap(),
            machine: tempdir().unwrap(),
            user: tempdir().unwrap(),
        };
        fs::write(trial.root().join("calc.py"), "def run(x): return x\n").unwrap();
        trial.ok(&["setup"]);
        trial
    }
    fn root(&self) -> &Path {
        self.project.path()
    }
    fn call(&self, args: &[&str]) -> Output {
        support::authorized()
            .current_dir(self.root())
            .env("WEAVE_TEST_MACHINE", self.machine.path())
            .env("WEAVE_TEST_ACCOUNT", self.user.path())
            .args(args)
            .arg("--json")
            .output()
            .unwrap()
    }
    fn ok(&self, args: &[&str]) -> Value {
        let out = self.call(args);
        assert!(
            out.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&out.stderr)
        );
        serde_json::from_slice(&out.stdout).unwrap()
    }
    fn denied(&self, args: &[&str]) {
        let out = self.call(args);
        assert_eq!(out.status.code(), Some(3), "{args:?} {out:?}");
        assert!(out.stdout.is_empty());
    }
    fn status(&self) -> Value {
        self.ok(&["memory", "status"])
    }
    fn request(&self, scope: &str) -> String {
        let review = self.ok(&["memory", "request", scope]);
        assert_eq!(review["requested_scope"], scope);
        assert_eq!(review["identity"], self.status()["identity"]);
        assert_eq!(review["scope"], self.status()["scope"]);
        let id = review["request_id"].as_str().unwrap();
        assert_eq!(id.len(), 32);
        assert!(!self.status().to_string().contains(id));
        id.to_owned()
    }
    fn apply(&self, scope: &str, id: &str) -> Value {
        self.ok(&["memory", "apply", scope, "--approval", id])
    }
}

const SAVE: &[&str] = &[
    "remember",
    "check order",
    "--at",
    "calc.py:run",
    "--check",
    "compare rows",
    "--blocker",
    "ties",
];

#[test]
fn a_review_is_scoped_to_one_account_checkout_and_requested_change() {
    let mut t = Trial::new();
    assert_eq!(t.status()["scope"], "off");
    let first = t.request("reports");
    assert_eq!(t.status()["scope"], "off");
    t.denied(SAVE);
    t.denied(&["memory", "apply", "alternatives", "--approval", &first]);
    t.denied(&["memory", "apply", "reports", "--approval", "approve"]);
    let mut second = Trial::new();
    std::mem::swap(&mut t.user, &mut second.user);
    second.denied(&["memory", "apply", "reports", "--approval", &first]);
    t.denied(&["memory", "apply", "reports", "--approval", &first]);
    std::mem::swap(&mut t.user, &mut second.user);
    let replacement = t.request("reports");
    assert_ne!(first, replacement);
    t.denied(&["memory", "apply", "reports", "--approval", &first]);
    let granted = t.apply("reports", &replacement);
    assert_eq!(granted["scope"], "reports");
    assert_eq!(granted["account_scope"], "reports");
    assert_eq!(granted["forget"], "each");
    assert_eq!(granted["export"], "each");
    t.denied(&["memory", "apply", "reports", "--approval", &replacement]);
    assert_eq!(t.ok(&["setup"])["memory"], "reports");
    let record = t.ok(SAVE);
    let id = record["id"].as_str().unwrap();
    let path = t.root().join(".weave/records.v1.json");
    let original = fs::read(&path).unwrap();
    let narrow = t.request("alternatives");
    assert_eq!(t.apply("alternatives", &narrow)["scope"], "alternatives");
    t.denied(SAVE);
    let off = t.request("off");
    assert_eq!(t.apply("off", &off)["scope"], "off");
    t.denied(&["memories"]);
    assert_eq!(fs::read(&path).unwrap(), original);
    let back = t.request("reports");
    t.apply("reports", &back);
    assert_eq!(t.ok(&["memories"])["records"][0]["record"]["id"], id);
    std::mem::swap(&mut t.user, &mut second.user);
    t.denied(&["memories"]);
    assert_eq!(second.status()["scope"], "off");
    assert!(t.machine.path().read_dir().unwrap().next().is_none());
}

#[test]
fn administrator_restrictions_and_changed_policy_override_a_chat_request() {
    let t = Trial::new();
    let pending = t.request("reports");
    t.ok(&["memory", "allow", "alternatives"]);
    t.denied(&["memory", "apply", "reports", "--approval", &pending]);
    t.denied(&["memory", "request", "reports"]);
    assert_eq!(t.status()["scope"], "alternatives");
    t.denied(SAVE);
    t.ok(&["memory", "allow", "reports"]);
    let fresh = t.request("reports");
    t.apply("reports", &fresh);
    t.ok(SAVE);
    t.ok(&["memory", "revoke"]);
    assert_eq!(t.status()["scope"], "off");
    t.denied(&["memory", "request", "alternatives"]);
    t.denied(&["memories"]);
}

#[test]
fn expired_and_malformed_requests_fail_closed_and_setup_does_not_repair_them() {
    let t = Trial::new();
    let id = t.request("reports");
    let file = t.user.path().join(t.status()["identity"].as_str().unwrap());
    let mut record: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    record["pending"]["issued"] = 1.into();
    fs::write(&file, serde_json::to_vec(&record).unwrap()).unwrap();
    t.denied(&["memory", "apply", "reports", "--approval", &id]);
    t.denied(SAVE);
    fs::write(&file, b"reports").unwrap();
    t.denied(&["memory", "status"]);
    t.denied(SAVE);
    assert_eq!(t.ok(&["setup"])["memory"], "unavailable");
    assert_eq!(fs::read(&file).unwrap(), b"reports");
    assert!(t.ok(&["scan", "--stateless"]).get("snapshot").is_some());
}

#[test]
fn a_recreated_notebook_cannot_inherit_a_review_or_an_account_grant() {
    let t = Trial::new();
    let grant = t.request("reports");
    let original = t.apply("reports", &grant);
    t.ok(SAVE);
    let pending = t.request("alternatives");
    fs::rename(t.root().join(".weave"), t.root().join(".saved")).unwrap();
    t.ok(&["setup"]);
    let clean = t.status();
    assert_ne!(clean["identity"], original["identity"]);
    assert_eq!(clean["scope"], "off");
    t.denied(&["memory", "apply", "alternatives", "--approval", &pending]);
    t.denied(SAVE);
    assert!(t.root().join(".saved/records.v1.json").is_file());
}

#[test]
fn a_concurrent_approval_cannot_consume_the_same_request_twice() {
    let t = Trial::new();
    let id = t.request("reports");
    let apply = || t.call(&["memory", "apply", "reports", "--approval", &id]);
    let results = std::thread::scope(|s| {
        let first = s.spawn(apply);
        let second = s.spawn(apply);
        [first.join().unwrap(), second.join().unwrap()]
    });
    assert_eq!(results.iter().filter(|r| r.status.success()).count(), 1);
    assert_eq!(t.status()["scope"], "reports");
    t.denied(&["memory", "apply", "reports", "--approval", &id]);
}
