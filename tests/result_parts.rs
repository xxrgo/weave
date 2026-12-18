//! A positional result can cross two different boundaries. The test uses
//! only source coordinates and the public binary, with no prompt or tools.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

const SOURCE: &str = r#"class Press:
    def resolve(self, key, strict=False):
        if strict and key < 0:
            return None
        return key // 2, key % 2

    def mark(self, n, check=False):
        item = self.resolve(n, strict=check)
        if item is None:
            return None
        number, bit = item
        return bit

    def load(self, key, flag=False):
        result = self.resolve(strict=flag, key=key)
        if result is None:
            return False
        page, offset = result
        self.index = page
        self.side = offset
        self.publish()
        return True

    def unused(self):
        return 1

class Unrelated:
    def resolve(self, key, strict=False):
        return key, 0
"#;

fn run(root: &Path, args: &[&str], input: &str, ok: bool) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(out.status.success(), ok, "{args:?} {out:?}");
    if !ok {
        return Value::Null;
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

fn scan(root: &Path, entry: &str) -> Value {
    run(root, &["scan", "--anchor", entry], "", true)
}

fn cited(r: &Value, role: &str, line: u64) -> bool {
    r["investigation"]["evidence"]
        .as_array()
        .is_some_and(|items| {
            items
                .iter()
                .any(|e| e["role"] == role && e["line"] == line && e["path"] == "p.py")
        })
}

#[test]
fn each_endpoint_can_ask_what_the_other_piece_changes() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("p.py"), SOURCE).unwrap();
    for anchor in [
        "p.py#Press::mark",
        "p.py#Press::load",
        "p.py#Press::resolve",
        "p.py:5",
        "p.py:8",
        "p.py:9",
        "p.py:11",
        "p.py:12",
        "p.py:15-16",
        "p.py:18",
        "p.py:19",
        "p.py:20",
        "p.py",
    ] {
        let r = scan(p, anchor);
        let q = &r["investigation"];
        for (role, line) in [
            ("shared_result", 2),
            ("result_value", 5),
            ("reader_call", 8),
            ("returned_part", 12),
            ("writer_call", 15),
            ("matching_write", 20),
            ("other_write", 19),
        ] {
            assert!(cited(&r, role, line), "{anchor} {role} {q}");
        }
        assert!(q["evidence"].as_array().unwrap().len() <= 8);
        let question = q["check"].as_str().unwrap();
        for term in ["mark", "load", "resolve", ".side", ".index", "?"] {
            assert!(question.contains(term), "{q}");
        }
        let check = q["follow_up"].as_str().unwrap();
        for term in ["fixed", ".index", "state", "observer"] {
            assert!(check.contains(term), "{q}");
        }
    }
    for other in [
        "p.py#Unrelated::resolve",
        "p.py#Press::unused",
        "p.py#Missing::mark",
        "p.py:3",
        "p.py:21",
    ] {
        assert!(!cited(&scan(p, other), "shared_result", 2), "{other}");
    }
    assert!(!p.join(".weave").exists());
}

fn split(r: &Value) -> bool {
    r["investigation"]["evidence"]
        .as_array()
        .is_some_and(|items| items.iter().any(|e| e["role"] == "other_write"))
}

const BRANCHES: &str = r#"class Dispatch:
    def lookup(self, token_id, current=True, limit=2):
        if token_id < 0:
            return None
        return token_id, limit
    def show(self, ref, current=True, limit=2):
        x = self.lookup(ref, current=current, limit=limit)
        if x is None:
            return self.height
        else:
            order, num = x
            return num
    def publish(self, ref, current=True, limit=2):
        y = self.lookup(ref, limit=limit, current=current)
        if y is not None:
            key, amount = y
            self.destination = key
            self.height = amount
"#;

#[test]
fn matching_success_arms_do_not_require_identical_guard_syntax() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let file = p.join("p.py");
    for src in [
        BRANCHES.to_owned(),
        BRANCHES
            .replace("x is None", "None is x")
            .replace("y is not None", "None is not y"),
        BRANCHES.replace(
            "        else:\n            order, num = x\n            return num",
            "        order, num = x\n        return num",
        ),
        BRANCHES.replace(
            "if y is not None:",
            "if y is None:\n            return\n        else:",
        ),
    ] {
        fs::write(&file, &src).unwrap();
        for name in ["Dispatch::lookup", "Dispatch::show", "Dispatch::publish"] {
            let r = scan(p, &format!("p.py#{name}"));
            assert!(split(&r), "{name} {src} {}", r["investigation"]);
            assert!(
                r["investigation"]["check"]
                    .as_str()
                    .unwrap()
                    .contains("part 2")
            );
        }
    }
    fs::write(&file, BRANCHES).unwrap();
    let exact = scan(p, "p.py:17");
    for (role, line) in [
        ("reader_call", 7),
        ("returned_part", 12),
        ("writer_call", 14),
        ("other_write", 17),
        ("matching_write", 18),
    ] {
        assert!(cited(&exact, role, line), "{role} {exact}");
    }
}

#[test]
fn a_guess_about_truthiness_or_an_unrelated_branch_cannot_join_two_callers() {
    let d = tempfile::tempdir().unwrap();
    for bad in [
        BRANCHES.replace("y is not None", "y is None"),
        BRANCHES.replace("y is not None", "y"),
        BRANCHES.replace("y is not None", "y != None"),
        BRANCHES.replace("y is not None", "ref is not None"),
        BRANCHES.replace("x is None", "x is not None"),
        BRANCHES.replace("        else:", "        elif current:"),
        BRANCHES.replace(
            "        else:",
            "        elif limit: return 0\n        else:",
        ),
        BRANCHES.replace("return self.height", "x = self.other(ref)"),
        BRANCHES.replace("key, amount = y", "key, amount = previous"),
        BRANCHES.replace(
            "key, amount = y",
            "y = fallback\n            key, amount = y",
        ),
        format!("{BRANCHES}        self.destination = 100\n"),
        format!("{BRANCHES}        else:\n            self.height = 0\n"),
    ] {
        fs::write(d.path().join("p.py"), &bad).unwrap();
        assert!(!split(&scan(d.path(), "p.py#Dispatch::publish")), "{bad}");
    }
}

#[test]
fn explicitly_supplied_alternatives_must_identify_one_of_the_two_consumers() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let text = format!("{BRANCHES}\nclass Other:\n    def show(self, ref): return ref\n");
    fs::write(p.join("p.py"), text).unwrap();
    let a = scan(p, "p.py#Dispatch::publish");
    for (at, alternative, related) in [
        ("Dispatch::lookup", "Dispatch::show", true),
        ("Dispatch::publish", "Dispatch::lookup", true),
        ("Dispatch::publish", "Dispatch::show", true),
        ("Dispatch::lookup", "Other::show", false),
    ] {
        let sample = json!({"snapshot":a["snapshot"],"at":format!("p.py#{at}"),"alternative":format!("p.py#{alternative}"),"calls":7});
        let r = run(
            p,
            &["scan", "--stateless", "--observe"],
            &sample.to_string(),
            true,
        );
        assert_eq!(
            split(&r),
            related,
            "{at} {alternative} {}",
            r["investigation"]
        );
        assert_eq!(r["reported"]["calls"], 7);
        assert!(
            r["investigation"]["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["role"] == "suggested_alternative")
        );
    }
}

#[test]
fn longer_paths_keep_both_consumers_or_withhold_the_comparison() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let path = "components/projection/current/document.py";
    fs::create_dir_all(p.join("components/projection/current")).unwrap();
    fs::write(p.join(path), SOURCE).unwrap();
    let r = scan(p, &format!("{path}#Press::load"));
    assert!(split(&r));
    let sample = json!({
        "snapshot": r["snapshot"], "via": format!("{path}:8"),
        "at": format!("{path}#Press::resolve"), "calls": 3,
        "work": {"made":6,"used":3}
    });
    let seen = run(p, &["scan", "--observe"], &sample.to_string(), true);
    assert!(split(&seen), "{}", seen["investigation"]);
    let series = seen["investigation"]["evidence"].as_array().unwrap();
    assert!(series.len() <= 8);
    for role in [
        "reported_call",
        "reported_target",
        "writer_call",
        "matching_write",
        "returned_part",
    ] {
        assert!(
            series
                .iter()
                .any(|e| e["path"] == path && e["role"] == role)
        );
    }
    let long = format!("{}.py", "long".repeat(24));
    fs::write(p.join(&long), SOURCE).unwrap();
    let too_wide = scan(p, &format!("{long}#Press::mark"));
    assert!(!split(&too_wide));
}

#[test]
fn direct_receiver_unpack_and_renamed_parameters_follow_the_returned_slot() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let source = r#"class Table:
    def pair(self, code: int, pad: bool = False):
        return code, code % 4, pad
    def pick(self, item):
        [_, lane, _] = self.pair(item, pad=True)
        return lane
    def place(self, n):
        self.row, self.tray, self.empty = self.pair(n, True)
    def other(self, n):
        a, b, c = self.pair(n, False)
        self.r = a
        self.s = b
        self.t = c
"#;
    fs::write(p.join("p.py"), source).unwrap();
    for entry in ["p.py#Table::pick", "p.py#Table::place", "p.py:8"] {
        let r = scan(p, entry);
        let e = r["investigation"]["evidence"].as_array().unwrap();
        assert!(
            e.iter()
                .any(|x| x["role"] == "matching_write" && x["symbol"] == "tray")
        );
        assert_eq!(e.iter().filter(|x| x["role"] == "other_write").count(), 2);
        assert!(!cited(&r, "writer_call", 10));
        if entry == "p.py#Table::place" {
            assert_eq!(r["findings"][0]["kind"], "reuse", "{r}");
            assert!(
                r["findings"][0]["objection"]
                    .as_str()
                    .unwrap()
                    .contains("False")
            );
        }
    }
    assert!(!split(&scan(p, "p.py#Table::other")));
    for bad in [
        source.replace("pad=True", "pad=None"),
        source.replace("n, True", "n"),
        source.replace("n, True", "n, pad=True, pad=False"),
        source.replace("self.row, self.tray", "a.row, a.tray"),
        source.replace("self.row, self.tray", "self.row, self.row"),
        source.replace("_, lane, _", "_, lane, lane"),
        source.replace("_, lane, _", "_, *lane, _"),
        source.replace("_, lane, _", "_, lane"),
        source.replace("def pair", "async def pair"),
        source.replace("return code, code % 4, pad", "pass"),
        source.replace("return code, code % 4, pad", "..."),
        source.replace("return code, code % 4, pad", "return"),
        source.replace("return code, code % 4, pad", "return None"),
        source.replace("return code, code % 4, pad", "raise NotImplementedError"),
    ] {
        fs::write(p.join("p.py"), &bad).unwrap();
        assert!(!split(&scan(p, "p.py#Table::pick")), "{bad}");
    }
}

#[test]
fn reordered_assignments_use_the_value_not_the_destination_order() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let source = SOURCE
        .replace(
            "        item =",
            "        \"Only one position is exposed.\"\n        item =",
        )
        .replace("if item is None:", "if (None is item):")
        .replace("number, bit = item", "(number, bit) = (item)")
        .replace("return bit", "return (bit)")
        .replace(
            "self.publish()",
            "self.revision += 1\n        self.publish()",
        );
    for body in [
        "self.side = offset\n        self.index = page",
        "self.side, self.index = offset, page",
        "(self.side, self.index) = (offset, page)",
    ] {
        let text = source.replace("self.index = page\n        self.side = offset", body);
        fs::write(p.join("p.py"), &text).unwrap();
        let r = scan(p, "p.py#Press::load");
        assert!(cited(&r, "matching_write", 20), "{text} {r}");
        let other = r["investigation"]["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["role"] == "other_write")
            .unwrap();
        assert_eq!(other["symbol"], "index");
    }
}

#[test]
fn ambiguous_or_interrupted_bindings_do_not_supply_the_missing_part() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for changed in [
        SOURCE.replace("result = self.", "result = other."),
        SOURCE.replace("strict=flag, key=key", "strict=key, key=flag"),
        SOURCE.replace("strict=flag, key=key", "strict=flag, note=key"),
        SOURCE.replace("strict=flag, key=key", "strict=flag, strict=key"),
        SOURCE.replace("strict=flag, key=key", "key, *flag"),
        SOURCE.replace("strict=flag, key=key", "key, **flag"),
        SOURCE.replace("strict=check", "strict=not check"),
        SOURCE.replace("return key // 2, key % 2", "return key, key, key"),
        SOURCE.replace("return key // 2, key % 2", "return (key,)"),
        SOURCE.replace("self.resolve(n,", "self.resolve(next(n),"),
        SOURCE.replace("if item is None:", "if other is None:"),
        SOURCE.replace("if item is None:", "if item is not None:"),
        SOURCE.replace(
            "if item is None:",
            "if item is None:\n            item = other",
        ),
        SOURCE.replace("number, bit = item", "number, bit = other"),
        SOURCE.replace(
            "number, bit = item",
            "number, bit = item\n        bit = other",
        ),
        SOURCE.replace("return bit", "return bit + 1"),
        SOURCE.replace("return bit", "return number, bit"),
        SOURCE.replace("page, offset = result", "page, offset = result or fallback"),
        SOURCE.replace("page, offset = result", "page, self = result"),
        SOURCE.replace("self.side = offset", "self.side = page"),
        SOURCE.replace("self.side = offset", "self.index = offset"),
        SOURCE.replace("self.side = offset", "other.side = offset"),
        SOURCE.replace("self.side = offset", "update()\n        self.side = offset"),
        SOURCE.replace(
            "self.side = offset",
            "self.side = offset\n        self.side = 0",
        ),
        SOURCE.replace(
            "self.side = offset",
            "self.side = offset\n        self.side += 1",
        ),
        SOURCE.replace(
            "self.index = page\n        self.side = offset",
            "self.index, self.side = page, page",
        ),
        SOURCE.replace(
            "self.index = page\n        self.side = offset",
            "self.index, self.side = page, offset, other",
        ),
        SOURCE.replace("def mark", "@wrap\n    def mark"),
        SOURCE.replace("def load", "@staticmethod\n    def load"),
        SOURCE.replace("def load", "def resolve(self, a, b): pass\n    def load"),
        SOURCE.replace("    def load", "class Press:\n    def load"),
        SOURCE.replace("    def load", "class Other:\n    def load"),
        SOURCE.replace("return 1", "self.resolve = another"),
        SOURCE.replace("return 1", "setattr(self, 'resolve', another)"),
        SOURCE.replace("return 1", "self.__dict__ = state"),
        SOURCE.replace("def unused(self):", "def __getattribute__(self, key):"),
        format!("{SOURCE}\nclass Press: pass\n"),
        format!("{SOURCE}\nPress.resolve = foreign\n"),
        format!("{SOURCE}\ndef broken(:\n"),
    ] {
        fs::write(p.join("p.py"), &changed).unwrap();
        let r = scan(p, "p.py#Press::mark");
        assert!(!split(&r), "{changed} {r}");
    }
}

#[test]
fn measurements_belong_to_one_call_and_mutating_the_producer_requires_replay() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let file = p.join("p.py");
    fs::write(&file, SOURCE).unwrap();
    let cold = run(
        p,
        &["scan", "--stateless", "--anchor", "p.py#Press::load"],
        "",
        true,
    );
    assert!(split(&cold));
    run(p, &["setup"], "", true);
    let warm = scan(p, "p.py#Press::load");
    assert_eq!(warm["investigation"], cold["investigation"]);
    let sample =
        json!({"snapshot":cold["snapshot"], "at":"p.py#Press::resolve", "via":"p.py:8", "calls":3});
    let observed = |ok| run(p, &["scan", "--observe"], &sample.to_string(), ok);
    let measured = observed(true);
    assert_eq!(measured["reported"]["calls"], 3);
    assert!(cited(&measured, "reported_call", 8) && cited(&measured, "writer_call", 15));
    let mut counted = sample.clone();
    counted["work"] = json!({"made":6,"used":3});
    let work = run(p, &["scan", "--observe"], &counted.to_string(), true);
    assert_eq!(work["reported"]["work"], counted["work"]);
    for (role, line) in [
        ("reported_call", 8),
        ("next_condition", 3),
        ("writer_call", 15),
        ("other_write", 19),
    ] {
        assert!(cited(&work, role, line), "{role} {work}");
    }
    counted["alternative"] = json!("p.py#Press::unused");
    let supplied = run(p, &["scan", "--observe"], &counted.to_string(), true);
    assert!(cited(&supplied, "suggested_alternative", 24) && !split(&supplied));
    let mut zero = sample.clone();
    zero["calls"] = json!(0);
    assert!(!split(&run(
        p,
        &["scan", "--observe"],
        &zero.to_string(),
        true
    )));
    let preview = |body: &str| {
        run(
            p,
            &[
                "what-if",
                "--scan",
                "--replace",
                "p.py",
                "--anchor",
                "p.py#Press::mark",
            ],
            body,
            true,
        )
    };
    let changed = SOURCE.replace("if strict", "self.seen = key\n        if strict");
    let diff = preview(&changed);
    assert_eq!(
        diff["before"]["investigation"]["check"],
        diff["after"]["investigation"]["check"]
    );
    assert_eq!(diff["replay_experiment"]["reason"], "shared_path_changed");
    assert!(
        preview(&SOURCE.replace("return 1", "return 2"))
            .get("replay_experiment")
            .is_none()
    );
    assert!(
        preview(&format!("\n{SOURCE}"))
            .get("replay_experiment")
            .is_none()
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), SOURCE);
    fs::write(
        &file,
        SOURCE.replace("self.side = offset", "self.side = backup"),
    )
    .unwrap();
    observed(false);
    assert!(!split(&scan(p, "p.py#Press::load")));
    fs::write(&file, SOURCE).unwrap();
    assert_eq!(observed(true), measured);
}
