//! Changing who supplies one result can silently move a different responsibility.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const PY: &str = "\
class Order:
    def edit(self, note):
        self.input, self.label = note
    def process(self, value):
        self.name = str(value)
        self.failed = value < 0
    def display(self):
        if self.label:
            return self.label
        return self.name
    def send(self):
        if self.failed:
            return False
        return True
";
const RS: &str = "\
struct Order { label: Option<u32>, name: Option<u32>, failed: bool }
impl Order {
    fn edit(&mut self, x: Option<u32>) { self.label = x; }
    fn process(&mut self, x: u32) {
        self.name = Some(x);
        self.failed = x > 2;
    }
    fn display(&self) -> Option<u32> {
        if self.label.is_some() { return self.label; }
        self.name
    }
    fn send(&self) -> bool {
        if self.failed { return false; }
        true
    }
}
";
const TS: &str = "\
class Order {
  label: number = 0; name: number = 0; failed = false;
  edit(x: number) { this.label = x; }
  process(x: number) {
    this.name = x;
    this.failed = x > 2;
  }
  display() {
    if (this.label) { return this.label; }
    return this.name;
  }
  send() {
    if (this.failed) { return false; }
    return true;
  }
}
";
fn run(dir: &Path, args: &[&str], data: &[u8]) -> Value {
    let mut p = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .arg("--json")
        .current_dir(dir)
        .env_clear()
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(data).unwrap();
    let out = p.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn ask(dir: &Path, target: &str) -> Value {
    run(dir, &["scan", "--stateless", "--anchor", target], &[])
}
fn marks(doc: &Value) -> Vec<(&str, &str, u64)> {
    doc["investigation"]["evidence"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|e| {
            (
                e["role"].as_str().unwrap(),
                e["symbol"].as_str().unwrap(),
                e["line"].as_u64().unwrap(),
            )
        })
        .collect()
}
fn linked(doc: &Value) -> bool {
    marks(doc).iter().any(|m| m.0 == "guard_write")
}
#[test]
fn a_choice_of_sources_exposes_the_other_decision_without_a_task_or_install() {
    for (path, source) in [("a.py", PY), ("a.rs", RS), ("a.ts", TS)] {
        let d = tempfile::tempdir().unwrap();
        let dir = d.path();
        fs::write(dir.join(path), source).unwrap();
        let answer = run(dir, &["scan", "--stateless"], &[]);
        let evidence = marks(&answer);
        assert_eq!(
            evidence,
            [
                ("alternate_write", "label", 3),
                ("alternate_read", "label", 9),
                ("state_write", "name", 5),
                ("state_read", "name", 10),
                ("guard_write", "failed", 6),
                ("guard_read", "failed", if path == "a.py" { 12 } else { 13 }),
            ],
            "{path}: {}",
            answer["investigation"]
        );
        let q = &answer["investigation"];
        for text in ["edit", "process", "display", "send", "failed"] {
            assert!(q.to_string().contains(text), "{q}");
        }
        assert!(answer["findings"].as_array().unwrap().is_empty());
        for target in [
            "#Order::display",
            "#Order::process",
            "#Order::send",
            "#Order::edit",
            ":5",
            ":9-10",
        ] {
            assert_eq!(
                marks(&ask(dir, &format!("{path}{target}"))),
                evidence,
                "{path}{target}"
            );
        }
        assert!(!linked(&ask(dir, &format!("{path}#Other::display"))));
        assert!(!dir.join(".weave").exists());
        run(dir, &["setup"], &[]);
        let warm = run(dir, &["scan"], &[]);
        assert_eq!(q, &warm["investigation"]);
    }
}
#[test]
fn the_other_consumer_is_part_of_proposal_replay_even_if_its_field_does_not_change() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("order.py"), PY).unwrap();
    let a = "order.py#Order::display";
    let original = ask(p, a);
    assert!(linked(&original));
    for (new, reason) in [
        (PY.replace("value < 0", "value > 0"), "shared_path_changed"),
        (
            PY.replace("if self.failed", "if not self.failed"),
            "shared_path_changed",
        ),
        (
            PY.replace("self.failed =", "self.pending ="),
            "experiment_absent",
        ),
        (format!("{PY}\ndef unrelated(): return False\n"), ""),
    ] {
        let v = run(
            p,
            &[
                "what-if",
                "--stateless",
                "--scan",
                "--replace",
                "order.py",
                "--anchor",
                a,
            ],
            new.as_bytes(),
        );
        assert_eq!(
            v["replay_experiment"]["reason"].as_str().unwrap_or(""),
            reason,
            "{}",
            v["after"]["investigation"]
        );
        assert_eq!(fs::read_to_string(p.join("order.py")).unwrap(), PY);
    }
}
#[test]
fn unrelated_receivers_ambiguous_writes_and_uncovered_lines_do_not_supply_a_route() {
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("a.py");
    for bad in [
        PY.replace("self.name =", "other.name ="),
        PY.replace("if self.failed", "if other.failed"),
        PY.replace("self.failed =", "x = lambda: self.failed =="),
        PY.replace("return self.name", "return other.name"),
        PY.replace("return self.name", "return self.label"),
        PY.replace("self.failed = value < 0", "self.failed: bool"),
        PY.replace("    def process", "    @staticmethod\n    def process"),
        PY.replace("    def send", "class Other:\n    def send"),
        PY.replace(
            "        self.failed =",
            "        self = replacement()\n        self.failed =",
        ),
        format!("{PY}    def reset(self):\n        self.failed = True\n"),
        format!("{PY}    def reset(self):\n        self.failed |= True\n"),
        format!("{PY}    def reset(self):\n        del self.failed\n"),
        format!("{PY}    def reset(self):\n        self.name = 0\n"),
        format!("{PY}    def send(self): return True\n"),
    ] {
        fs::write(&f, &bad).unwrap();
        let r = ask(d.path(), "a.py#Order::display");
        assert!(!linked(&r), "{}\n{bad}", r["investigation"]);
    }
    fs::write(&f, PY).unwrap();
    assert!(!linked(&ask(d.path(), "a.py:8")));
}

#[test]
fn static_methods_and_a_second_receiver_on_the_same_line_do_not_participate() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("o.ts");
    let name = "o.ts#Order::display";
    for bad in [
        TS.replace("process(x:", "public static process(x:"),
        TS.replace("this.failed =", "other.failed ="),
        TS.replace("  send()", "  bump() { this.name++; }\n  send()"),
        TS.replace("  send()", "  erase() { delete this.name; }\n  send()"),
    ] {
        fs::write(&file, &bad).unwrap();
        assert!(!linked(&ask(d.path(), name)), "{bad}");
    }
    fs::write(
        &file,
        format!("{} function other() {{ return 1; }}", TS.replace('\n', " ")),
    )
    .unwrap();
    let start = ask(d.path(), name);
    assert!(linked(&start));
    for (alt, valid) in [("o.ts#other", false), ("o.ts#Order::edit", true)] {
        let sample = json!({"snapshot":start["snapshot"],"at":"o.ts#Order::process","calls":3,"alternative":alt});
        let r = run(
            d.path(),
            &["scan", "--stateless", "--observe"],
            &serde_json::to_vec(&sample).unwrap(),
        );
        assert_eq!(linked(&r), valid, "{}", r["investigation"]);
    }
}
#[test]
fn an_observation_keeps_its_scope_and_a_suggested_source_needs_evidence() {
    let d = tempfile::tempdir().unwrap();
    fs::write(
        d.path().join("a.py"),
        format!("{PY}\ndef other(): return 1\n"),
    )
    .unwrap();
    let start = ask(d.path(), "a.py#Order::display");
    for extra in [None, Some("a.py#Order::edit"), Some("a.py#other")] {
        let mut query = json!({"snapshot":start["snapshot"],"at":"a.py#Order::process","calls":4});
        if let Some(other) = extra {
            query["alternative"] = other.into();
        }
        let r = run(
            d.path(),
            &["scan", "--stateless", "--observe"],
            &serde_json::to_vec(&query).unwrap(),
        );
        assert_eq!(
            linked(&r),
            extra != Some("a.py#other"),
            "{}",
            r["investigation"]
        );
        assert!(
            r["investigation"]["check"]
                .as_str()
                .unwrap()
                .contains("4 calls")
        );
        assert!(
            marks(&r)
                .iter()
                .any(|&(k, n, _)| k == "reported_target" && n == "process")
        );
        if extra.is_some() {
            assert!(marks(&r).iter().any(|m| m.0 == "suggested_alternative"));
        }
    }
}

#[test]
fn a_projected_choice_keeps_its_other_obligation_after_setup_and_edits() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let src = PY
        .replace("    def display", "    @property\n    def display")
        .replace("if self.label:", "if 'short' in self.label:")
        .replace("return self.label", "return self.label['short']")
        .replace("if self.failed:", "if not self.failed:");
    let file = p.join("line.py");
    fs::write(&file, &src).unwrap();
    let anchor = "line.py#Order::display";
    let a = ask(p, anchor);
    assert!(linked(&a));
    run(p, &["setup"], &[]);
    let alt = src.replace("if not self.failed:", "if not dest.failed:");
    for (text, valid) in [(&src, true), (&alt, false), (&src, true)] {
        fs::write(&file, text).unwrap();
        let fresh = ask(p, anchor);
        let warm = run(p, &["scan", "--anchor", anchor], &[]);
        assert_eq!(fresh["snapshot"], warm["snapshot"]);
        assert_eq!(fresh["investigation"], warm["investigation"]);
        assert_eq!(linked(&warm), valid);
        assert_eq!(a["snapshot"] == warm["snapshot"], valid);
    }
}

#[test]
fn a_document_cutoff_cannot_hide_a_competing_supplier() {
    let d = tempfile::tempdir().unwrap();
    let mut source = PY.to_owned();
    for i in 0..130 {
        source.push_str(&format!("    def step{i}(self):\n"));
        for j in 0..8 {
            source.push_str(&format!("        self.v{i}_{j} = 0\n"));
        }
    }
    source.push_str("    def final(self):\n        self.name = 7\n");
    fs::write(d.path().join("a.py"), source).unwrap();
    assert!(!linked(&ask(d.path(), "a.py#Order::display")));
}

const STORE: &str = "\
class Ledger:
    def change(self, row):
        self.book.append(row)
        self.refresh()
    def refresh(self):
        self.badges.reset()
    def count(self):
        value = self.badges.get()
        return value
";

fn paired(doc: &Value) -> bool {
    marks(doc).iter().any(|m| m.0 == "second_effect")
}

#[test]
fn an_effect_on_another_member_connects_an_independent_reader() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let f = p.join("ledger.py");
    fs::write(&f, STORE).unwrap();
    let cold = run(p, &["scan", "--stateless"], &[]);
    let expected = marks(&cold);
    assert!(paired(&cold), "{}", cold["investigation"]);
    for term in [
        "book", "append", "refresh", "badges", "reset", "count", "get",
    ] {
        let q = &cold["investigation"];
        assert!(
            format!("{} {}", q["check"], q["follow_up"]).contains(term),
            "{q}"
        );
    }
    for (name, line) in [("append", 3), ("refresh", 4), ("reset", 6), ("get", 8)] {
        assert!(expected.iter().any(|m| m.1 == name && m.2 == line));
    }
    for a in [
        "ledger.py#Ledger::change",
        "ledger.py#Ledger::refresh",
        "ledger.py#Ledger::count",
        "ledger.py:3-4",
        "ledger.py:8",
    ] {
        assert_eq!(marks(&ask(p, a)), expected, "{a}");
    }
    assert!(!paired(&ask(p, "ledger.py:9")));
    let sample = json!({"snapshot":cold["snapshot"], "at":"ledger.py#Ledger::change","calls":2});
    let r = run(
        p,
        &["scan", "--stateless", "--observe"],
        &serde_json::to_vec(&sample).unwrap(),
    );
    assert!(paired(&r));
    assert!(
        r["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("2 calls")
    );
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], &[]);
    for (changed, why) in [
        (
            STORE.replace("append(row)", "append(None)"),
            "shared_path_changed",
        ),
        (
            STORE.replace("        self.refresh()\n", ""),
            "experiment_absent",
        ),
    ] {
        let pair = run(
            p,
            &[
                "what-if",
                "--scan",
                "--anchor",
                "ledger.py#Ledger::change",
                "--replace",
                "ledger.py",
            ],
            changed.as_bytes(),
        );
        assert_eq!(
            pair["replay_experiment"]["reason"], why,
            "{}",
            pair["after"]["investigation"]
        );
    }
    assert_eq!(fs::read_to_string(f).unwrap(), STORE);
}

#[test]
fn coincidental_member_names_or_an_unresolved_second_effect_are_not_a_path() {
    let d = tempfile::tempdir().unwrap();
    for raw in [
        STORE.replace("self.badges.get()", "other.badges.get()"),
        STORE
            .replace("count(self)", "count(self, this)")
            .replace("self.badges.get()", "this.badges.get()"),
        STORE.replace("self.badges.get()", "self.prior.get()"),
        STORE.replace("self.badges.get()", "self.badges.reset()"),
        STORE.replace("self.refresh()", "other.refresh()"),
        STORE.replace("self.refresh()", "later = lambda: self.refresh()"),
        STORE.replace("self.refresh()", "if row: self.refresh()"),
        STORE.replace("self.refresh()", "self.refresh(row)"),
        STORE.replace(
            "        self.refresh()",
            "        self.badges = new\n        self.refresh()",
        ),
        STORE.replace("    def count", "class Elsewhere:\n    def count"),
        STORE.replace("    def count", "class Ledger:\n    def count"),
        STORE.replace("value = self.badges.get()", "self.badges.get()"),
        STORE.replace("self.book.append(row)", "self.badges.append(row)"),
        STORE.replace("self.badges.reset()", "if active: self.badges.reset()"),
        format!("{STORE}    def refresh(self): pass\n"),
    ] {
        fs::write(d.path().join("one.py"), &raw).unwrap();
        let a = ask(d.path(), "one.py#Ledger::change");
        assert!(!paired(&a), "{}\n{raw}", a["investigation"]);
    }
}

#[test]
fn javascript_self_is_not_the_instance_receiver() {
    let d = tempfile::tempdir().unwrap();
    let src = "class Notes {\n save() {\n this.file.send();\n this.memo.touch();\n }\n read() {return this.memo.get();}\n}";
    for (input, valid) in [
        (src.to_owned(), true),
        (src.replace("this.memo.get", "self.memo.get"), false),
        (src.replace("this.file", "self.file"), false),
        (src.replace("this.memo", "self.memo"), false),
    ] {
        fs::write(d.path().join("notes.js"), input).unwrap();
        assert_eq!(paired(&ask(d.path(), "notes.js#Notes::read")), valid);
    }
}

#[test]
fn two_direct_effects_need_distinct_members_and_a_used_result() {
    for (path, code) in [
        (
            "one.ts",
            "class Ledger {\n save(x: number) {\n this.file.put(x);\n this.map.purge();\n }\n get() {\n return this.map.fetch();\n }\n}",
        ),
        (
            "one.rs",
            "impl Ledger {\n fn save(&mut self, x: u32) {\n self.file.put(x);\n self.map.purge();\n }\n fn get(&self) -> u32 {\n self.map.fetch()\n }\n}",
        ),
        (
            "one.py",
            "class Ledger:\n    def save(self,x):\n        self.file.put(x)\n        self.map.purge()\n    def get(self):\n        return self.map.fetch()\n",
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join(path), code).unwrap();
        let r = ask(d.path(), &format!("{path}#Ledger::get"));
        assert!(paired(&r), "{path} {}", r["investigation"]);
        assert_eq!(marks(&r).len(), 3);
        fs::write(
            d.path().join(path),
            code.replace("map.fetch", "other.fetch"),
        )
        .unwrap();
        assert!(!paired(&ask(d.path(), &format!("{path}#Ledger::save"))));
    }
}

#[test]
fn a_local_pair_does_not_displace_an_open_return_comparison() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("ledger.py"), "class Ledger:\n    def save(self, x):\n        self.file.put(x)\n        self.map.purge()\n    def get(self):\n        return self.map.fetch()\n").unwrap();
    assert!(paired(&run(p, &["scan", "--stateless"], &[])));
    fs::write(p.join("panel.py"), "def make(x):\n    if not x: raise ValueError()\n    return Box(x)\n\ndef show(x):\n    item = make(x)\n    return item.label\n").unwrap();
    let broad = run(p, &["scan", "--stateless"], &[]);
    assert!(
        broad["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("label")
    );
    assert!(paired(&ask(p, "ledger.py#Ledger::save")));
}
