//! A cheaper projection can shift work or lose a second caller's contract.
//! Exercise the real CLI with no agent, prompt, existing graph, or project setup.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn invoke(root: &Path, args: &[&str], body: Option<&Value>, ok: bool) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .env_clear()
        .env("PATH", "")
        .arg("--root")
        .arg(root)
        .args(args)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(data) = body {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(data.to_string().as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    if !ok {
        assert!(out.stdout.is_empty() && !String::from_utf8_lossy(&out.stderr).contains("PRIVATE"));
        return Value::Null;
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

fn query(p: &Path, anchor: &str) -> Value {
    invoke(p, &["scan", "--stateless", "--anchor", anchor], None, true)
}
fn cite<'a>(r: &'a Value, role: &str) -> Option<&'a Value> {
    r["investigation"]["evidence"]
        .as_array()?
        .iter()
        .find(|e| e["role"] == role)
}
fn exp(r: &Value) -> String {
    r["investigation"]["follow_up"]
        .as_str()
        .unwrap_or("")
        .to_owned()
}

const VIEW: &str = "def parse(doc):\n    if doc.bad: raise ValueError()\n    return doc\n\ndef caption(doc):\n    return parse(doc).title\n\ndef export(doc):\n    return parse(doc).payload\n";

#[test]
fn a_receiver_write_matters_only_when_it_can_replace_this_method() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    for (assignment, valid) in [
        ("self.position = 0", true),
        ("self.position, self.offset = 1, 2", true),
        ("self.other = replace", true),
        ("other.read = replace", true),
        ("self = different", false),
        ("self.read = replace", false),
        ("self.read, self.other = replace, extra", false),
        ("self.__class__ = Different", false),
        ("self.__dict__['read'] = replace", false),
        ("del self.read", false),
    ] {
        let body = format!(
            "class Handler:\n    def read(self, value):return value\n    def run(self, value):\n        {assignment}\n        return self.read(value)\n"
        );
        fs::write(root.join("stream.py"), body).unwrap();
        let anchor = "stream.py#Handler.run";
        let s = json!({"snapshot":query(root,anchor)["snapshot"],"via":"stream.py:5","at":"stream.py#Handler.read","calls":1});
        let r = invoke(root, &["scan", "--stateless", "--observe"], Some(&s), valid);
        if valid {
            assert_eq!(r["reported"]["calls"], 1);
        }
    }
}

#[test]
fn an_opposite_caller_survives_local_specialization_and_proposal_review() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("sample");
    fs::create_dir(&p).unwrap();
    let src = "def create(data,notify):\n    if notify: announce(data)\n    return data\n\ndef preview(data):\n    return create(data,False)\n\ndef submit(data):\n    return create(data,True)\n";
    fs::write(p.join("sync.py"), src).unwrap();
    let anchor = "sync.py#preview";
    let r = query(&p, anchor);
    assert_eq!(r["findings"][0]["kind"], "reuse");
    assert_eq!(r["findings"][0]["evidence"][1]["line"], 9);
    let sample = json!({"snapshot":r["snapshot"],"via":"sync.py:6","at":"sync.py#create","calls":4,
                      "branch":{"line":2,"yes":0,"no":4}});
    let measured = invoke(
        &p,
        &["scan", "--stateless", "--observe"],
        Some(&sample),
        true,
    );
    assert_eq!(cite(&measured, "opposite_call").unwrap()["line"], 9);
    assert!(exp(&measured).contains("submit") && exp(&measured).contains("opposite"));
    assert_eq!(measured["reported"]["calls"], 4);
    let draft = dir.path().join("replacement");
    fs::write(&draft, src.replace("announce(data)", "pass")).unwrap();
    let pair = invoke(
        &p,
        &[
            "what-if",
            "--scan",
            "--stateless",
            "--anchor",
            anchor,
            "--replace",
            "sync.py",
            "--with",
            draft.to_str().unwrap(),
        ],
        None,
        true,
    );
    let challenge = &pair["challenges"][0];
    assert_eq!(challenge["reason"], "shared_path_changed", "{pair}");
    assert_eq!(challenge["stages"][0]["symbol"], "create");
    assert_eq!(challenge["stages"][2]["symbol"], "submit");
    assert_eq!(challenge["check"], r["findings"][0]["check"]);
    for changed in [
        src.replace(",True)", ",False)"),
        src.replace(",True)", ",data.flag)"),
        src.replace("    if notify:", "    notify = bool(data)\n    if notify:"),
    ] {
        fs::write(p.join("sync.py"), &changed).unwrap();
        let mut fresh = sample.clone();
        let line = |needle: &str| changed.lines().position(|s| s.contains(needle)).unwrap() + 1;
        fresh["via"] = json!(format!("sync.py:{}", line("return create(data,False)")));
        fresh["branch"]["line"] = json!(line("if notify:"));
        fresh["snapshot"] = query(&p, anchor)["snapshot"].clone();
        let result = invoke(
            &p,
            &["scan", "--stateless", "--observe"],
            Some(&fresh),
            true,
        );
        assert!(cite(&result, "opposite_call").is_none());
    }
}

#[test]
fn a_broad_comparison_prefers_two_linked_uses_without_widening_a_selected_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(
        p.join("alpha.py"),
        "def create(x):\n    if x: record(x)\n    return x\ndef display(x):return create(x).size\n",
    )
    .unwrap();
    fs::write(p.join("view.py"), VIEW).unwrap();
    let all = invoke(p, &["scan", "--stateless"], None, true);
    assert_eq!(all["findings"], json!([]));
    assert_eq!(cite(&all, "other_read").unwrap()["path"], "view.py");
    let area = invoke(
        p,
        &["scan", "--stateless", "--path", "alpha.py"],
        None,
        true,
    );
    assert!(cite(&area, "other_read").is_none());
    assert_eq!(cite(&area, "producer").unwrap()["path"], "alpha.py");
}

#[test]
fn one_structured_location_is_enough_and_an_explicit_scope_still_wins() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("project");
    fs::create_dir(&p).unwrap();
    fs::write(p.join("view.py"), VIEW).unwrap();
    let old = query(&p, "view.py:6");
    let s = json!({"snapshot":old["snapshot"],"at":"view.py#parse","via":"view.py:6","calls":2});
    let automatic = invoke(&p, &["scan", "--stateless", "--observe"], Some(&s), true);
    let explicit = invoke(
        &p,
        &["scan", "--stateless", "--observe", "--anchor", "view.py:6"],
        Some(&s),
        true,
    );
    assert_eq!(automatic, explicit);
    assert!(cite(&automatic, "other_read").is_some());
    invoke(
        &p,
        &["scan", "--observe", "--anchor", "view.py#export"],
        Some(&s),
        false,
    );
    invoke(
        &p,
        &["scan", "--observe", "--path", "view.py"],
        Some(&s),
        false,
    );
    let at = json!({"snapshot":old["snapshot"],"at":"view.py#parse","calls":0});
    let zero = invoke(&p, &["scan", "--stateless", "--observe"], Some(&at), true);
    assert_eq!(zero["reported"]["calls"], 0);
    assert!(cite(&zero, "reported_target").is_some());
    let draft = dir.path().join("draft");
    fs::write(&draft, VIEW.replace("parse(doc).title", "doc.title")).unwrap();
    let r = invoke(
        &p,
        &[
            "what-if",
            "--stateless",
            "--scan",
            "--observe",
            "--replace",
            "view.py",
            "--with",
            draft.to_str().unwrap(),
        ],
        Some(&s),
        true,
    );
    assert_eq!(r["before"]["reported"]["calls"], 2);
    assert!(r["after"].get("reported").is_none());
    assert!(exp(&r["before"]).contains("export"));
    assert_eq!(r["replay_experiment"]["reason"], "baseline_observation");
    assert!(!p.join(".weave").exists());
}

#[test]
fn a_counter_missing_the_candidate_or_disagreeing_with_a_literal_changes_the_experiment() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let source = "def form(x,strict):\n    if strict:\n        if x: reject(x)\n    if x is None: raise ValueError()\n    return x\ndef show(x):\n    return form(x,False).title\n";
    fs::write(p.join("input.py"), source).unwrap();
    let name = "input.py#show";
    let args = ["scan", "--observe", "--stateless", "--anchor", name];
    let mut s = json!({"snapshot":query(p,name)["snapshot"],"via":"input.py:7","at":"input.py#form","calls":3,
        "branch":{"line":2,"yes":1,"no":2}});
    let r = invoke(p, &args, Some(&s), true);
    assert!(
        exp(&r).contains("disagree") && !exp(&r).contains("Omit"),
        "{r}"
    );
    assert!(cite(&r, "next_condition").is_none());
    s["branch"] = json!({"line":2,"yes":0,"no":0});
    let missed = invoke(p, &args, Some(&s), true);
    assert!(exp(&missed).contains("counter"));
    assert!(cite(&missed, "next_condition").is_none());
    s["branch"] = json!({"line":2,"yes":0,"no":3});
    let reached = invoke(p, &args, Some(&s), true);
    assert_eq!(cite(&reached, "next_condition").unwrap()["line"], 4);
}

#[test]
fn observation_shapes_and_positions_are_specific_even_for_an_admitted_file() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("view.py"), VIEW).unwrap();
    let name = "view.py#parse";
    let s = json!({"snapshot":query(p,name)["snapshot"],"at":name,"calls":2});
    for extras in [
        json!({"work":[2,1]}),
        json!({"branch":[2,0,1]}),
        json!({"work":{"made":1,"used":1,"PRIVATE":"skip"}}),
        json!({"at":"view.py:3","branch":{"line":2,"yes":1,"no":1}}),
    ] {
        let mut bad = s.clone();
        bad.as_object_mut()
            .unwrap()
            .extend(extras.as_object().unwrap().clone());
        invoke(
            p,
            &["scan", "--anchor", name, "--observe", "--stateless"],
            Some(&bad),
            false,
        );
    }
    assert!(!p.join(".weave").exists());
}

#[test]
fn a_narrow_result_keeps_the_consumer_that_depends_on_the_other_field() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("view.py"), VIEW).unwrap();
    let broad = invoke(root, &["scan", "--stateless"], None, true);
    assert_eq!(broad["findings"], json!([]));
    assert_eq!(broad["status"], "no_match");
    let focused = query(root, "view.py#caption");
    for report in [&broad, &focused, &query(root, "view.py:6")] {
        let sibling = cite(report, "other_read").expect("show the competing read");
        assert_eq!(sibling["symbol"], "payload");
        assert_eq!(sibling["line"], 9);
        assert!(
            exp(report).contains("export") && exp(report).contains(".payload"),
            "{report}"
        );
    }
    let s = json!({"snapshot":focused["snapshot"],"via":"view.py:6","at":"view.py#parse","calls":17,"work":{"made":34,"used":17}});
    let seen = invoke(
        root,
        &[
            "scan",
            "--stateless",
            "--anchor",
            "view.py#caption",
            "--observe",
        ],
        Some(&s),
        true,
    );
    assert!(
        exp(&seen).contains("export") && exp(&seen).contains("together"),
        "{seen}"
    );
    assert_eq!(seen["findings"], focused["findings"]);
    assert_eq!(seen["reported"]["calls"], 17);
    assert!(cite(&seen, "other_read").is_some());
    assert!(!root.join(".weave").exists());
}
#[test]
fn a_shared_body_edit_needs_the_other_output_even_when_the_question_does_not_move() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("tree");
    fs::create_dir(&root).unwrap();
    fs::write(root.join("view.py"), VIEW).unwrap();
    let replacement = dir.path().join("draft");
    let args = [
        "what-if",
        "--scan",
        "--stateless",
        "--anchor",
        "view.py#caption",
        "--replace",
        "view.py",
        "--with",
        replacement.to_str().unwrap(),
    ];
    for (code, want) in [
        (
            VIEW.replace("return doc", "return Shallow(doc.title)"),
            true,
        ),
        (
            VIEW.replace("return parse(doc).payload", "return parse(doc).misc"),
            true,
        ),
        (format!("\n{VIEW}"), false),
        (format!("{VIEW}\ndef unrelated(): return 9\n"), false),
    ] {
        fs::write(&replacement, code).unwrap();
        let doc = invoke(&root, &args, None, true);
        assert_eq!(doc.get("replay_experiment").is_some(), want, "{doc}");
        if want {
            assert!(exp(&doc["before"]).contains("export"));
        }
    }
    assert_eq!(fs::read_to_string(root.join("view.py")).unwrap(), VIEW);
}

#[test]
fn a_foreign_or_shadowed_same_name_does_not_create_a_second_demand() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("lib.py"), "def parse(x): return x\n").unwrap();
    fs::write(
        p.join("view.py"),
        "from lib import parse\ndef label(x): return parse(x).tag\n",
    )
    .unwrap();
    fs::write(
        p.join("save.py"),
        "from lib import parse as load\ndef save(x): return load(x).data\n",
    )
    .unwrap();
    let r = query(p, "view.py#label");
    assert_eq!(cite(&r, "other_read").unwrap()["path"], "save.py");
    for changed in [
        "def parse(x): return x\ndef save(x): return parse(x).data\n",
        "from lib import parse\ndef save(x,parse): return parse(x).data\n",
        "from lib import parse\ndef save(x): return lambda: parse(x).data\n",
        "from lib import parse\ndef save(x): return parse(x).tag\n",
        "from lib import parse\ndef save(x): return parse(x).data if x else None\n",
        "from lib import parse\ndef save(x): return parse(x)['PRIVATE']\n",
    ] {
        fs::write(p.join("save.py"), changed).unwrap();
        let r = query(p, "view.py#label");
        assert!(
            cite(&r, "other_read").is_none() && !r.to_string().contains("PRIVATE"),
            "{r}"
        );
    }
}
#[test]
fn an_observed_arm_skips_a_nested_check_on_the_other_side() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for (file, src, marker, positive, negative) in [
        (
            "multi.py",
            "def work(x):\n    if not x: ignore()\n    elif x.ready: note(x)\n    elif x.valid: other(x)\n    if x.changed: check(x)\n    return x\n",
            3,
            5,
            4,
        ),
        (
            "chain.ts",
            "function work(x:number,full:boolean){\n    if(full) {\n        note(x);\n    } else if(x) {\n        other(x);\n    }\n    if(!x) reject();\n    return x\n}\n",
            2,
            7,
            4,
        ),
        (
            "chain.rs",
            "fn work(x:bool,full:bool)->bool{\n    if full {\n        note(x);\n    } else if x {\n        other(x);\n    }\n    if !x { reject(); }\n    x\n}\n",
            2,
            7,
            4,
        ),
        (
            "chain.py",
            "def work(x,full):\n    if full:\n        note(x)\n    elif x:\n        other(x)\n    if not x: reject()\n    return x\n",
            2,
            6,
            4,
        ),
        (
            "step.py",
            "def work(x,full):\n    if full:\n        if x: note(x)\n    else:\n        if x: other(x)\n    if not x: reject()\n    return x\n",
            2,
            3,
            5,
        ),
        (
            "step.ts",
            "function work(x:number,full:boolean){\n    if(full) {\n        if(x) note(x)\n    } else {\n        if(x) other(x)\n    }\n    if(!x) reject()\n    return x\n}\n",
            2,
            3,
            5,
        ),
        (
            "step.rs",
            "fn work(x:bool,full:bool)->bool{\n    if full {\n        if x { note(x); }\n    } else {\n        if x { other(x); }\n    }\n    if !x { reject(); }\n    x\n}\n",
            2,
            3,
            5,
        ),
    ] {
        fs::write(p.join(file), src).unwrap();
        let name = format!("{file}#work");
        let snap = query(p, &name);
        for (yes, no, line) in [(3, 0, positive), (0, 3, negative)] {
            let sample = json!({"snapshot":snap["snapshot"],"at":name,"calls":3,"branch":{"line":marker,"yes":yes,"no":no}});
            let r = invoke(
                p,
                &["scan", "--stateless", "--anchor", &name, "--observe"],
                Some(&sample),
                true,
            );
            assert_eq!(cite(&r, "next_condition").unwrap()["line"], line, "{r}");
        }
    }
}
#[test]
fn a_literal_flag_is_a_lead_only_when_the_test_uses_that_input() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for (file, src, line) in [
        (
            "case.py",
            "def build(x,full):\n    if full:\n        if x: audit(x)\n    if not x: reject()\n    return x\ndef pick(x):return build(x,False).part\n",
            4,
        ),
        (
            "case.rs",
            "fn build(x:Row,full:bool)->Row {\n    if full {\n        if x.ready { audit(); }\n    }\n    if x.empty { reject(); }\n    x\n}\nfn pick(x:Row)->i32 {build(x,false).part}\n",
            5,
        ),
        (
            "case.ts",
            "function build(x:Row,full:boolean){\n    if (!full) {\n        if(x.ready) audit();\n    }\n    if(x.empty) reject();\n    return x;\n}\nfunction pick(x:Row){return build(x,true).part}\n",
            5,
        ),
    ] {
        fs::write(p.join(file), src).unwrap();
        let name = format!("{file}#pick");
        let q = query(p, &name);
        assert!(exp(&q).contains("constant"), "{q}");
        assert_eq!(cite(&q, "next_condition").unwrap()["line"], line);
        for changed in [
            src.replace("False", "x")
                .replace(",true)", ",x)")
                .replace(",false)", ",x)"),
            src.replace(
                "    if",
                if file.ends_with("py") {
                    "    full = x\n    if"
                } else {
                    "    full = x;\n    if"
                },
            ),
        ] {
            fs::write(p.join(file), changed).unwrap();
            let r = query(p, &name);
            assert!(!exp(&r).contains("constant"), "{r}");
        }
    }
}

#[test]
fn a_missed_base_method_can_lead_to_an_observed_override_across_modules() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let base = "class Painter:\n    def make(self, row):\n        return row\n    def show(self, row):\n        return self.make(row).tag\n";
    fs::write(p.join("base.py"), base).unwrap();
    fs::write(
        p.join("mid.py"),
        "from base import Painter as Parent\nclass Layers(Parent): pass\n",
    )
    .unwrap();
    let original = "from . import mid\nclass Fast(mid.Layers):\n    def make(self, row):\n        if not row: raise ValueError()\n        return row\n";
    fs::write(p.join("leaf.py"), original).unwrap();
    fs::write(
        p.join("decoy.py"),
        "class Fake:\n    def make(self,row): return row\n",
    )
    .unwrap();
    let key = "base.py#Painter::show";
    let args = ["scan", "--stateless", "--anchor", key, "--observe"];
    let snapshot = query(p, key)["snapshot"].clone();
    let mut sample =
        json!({"via":"base.py:5","at":"base.py#Painter.make","snapshot":snapshot,"calls":0});
    let absent = invoke(p, &args, Some(&sample), true);
    assert_eq!(
        cite(&absent, "possible_override").unwrap()["path"],
        "leaf.py"
    );
    assert!(
        exp(&absent).contains("Fast") && !exp(&absent).contains("Fake"),
        "{absent}"
    );
    sample["calls"] = json!(3);
    sample["at"] = json!("leaf.py#Fast.make");
    let positive = invoke(p, &args, Some(&sample), true);
    assert_eq!(
        cite(&positive, "reported_target").unwrap()["path"],
        "leaf.py"
    );
    assert_eq!(cite(&positive, "base_method").unwrap()["path"], "base.py");
    assert_eq!(
        positive["investigation"]["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["role"] == "derived_class")
            .count(),
        2
    );
    assert!(exp(&positive).contains("receiver"));
    assert_eq!(positive["reported"]["calls"], 3);
    assert_eq!(positive["findings"], absent["findings"]);
    sample["at"] = json!("decoy.py#Fake.make");
    invoke(p, &args, Some(&sample), false);
    sample["at"] = json!("leaf.py#Fast.make");
    for src in [
        original.replace("mid.Layers", "Other"),
        original.replace("mid.Layers", "mid.Layers, Other"),
        original.replace("class Fast", "@replaced\nclass Fast"),
        original.replace("class Fast", "mid = something_else\nclass Fast"),
        original.replace("from . import mid", "from elsewhere import mid"),
        original.replace("self, row", "self, row, more"),
        format!("{original}\nclass Fast: pass\n"),
    ] {
        fs::write(p.join("leaf.py"), src).unwrap();
        sample["snapshot"] = query(p, key)["snapshot"].clone();
        invoke(p, &args, Some(&sample), false);
    }
    assert!(!p.join(".weave").exists());
}

#[test]
fn a_direct_measurement_may_stop_at_a_method_with_a_recursive_or_foreign_inner_call() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let src = "class A:\n    def apply(self,x,mode=None):\n        if mode: return self.other.apply(x)\n        return x\n    def show(self,x):\n        return self.apply(x,mode=1)\n";
    fs::write(p.join("lib.py"), src).unwrap();
    let key = "lib.py#A.show";
    let args = ["scan", "--anchor", key, "--stateless", "--observe"];
    let mut s = json!({"snapshot":query(p,key)["snapshot"],"via":"lib.py:6","at":"lib.py#A.apply","calls":1});
    let r = invoke(p, &args, Some(&s), true);
    assert_eq!(r["reported"]["calls"], 1);
    assert!(cite(&r, "reported_call").is_some());
    for altered in [
        src.replace("self.apply(x,mode=1)", "peer.apply(x,mode=1)"),
        src.replace("mode=1", "bogus=1"),
        src.replace("mode=1", "x=1"),
    ] {
        fs::write(p.join("lib.py"), altered).unwrap();
        s["snapshot"] = query(p, key)["snapshot"].clone();
        invoke(p, &args, Some(&s), false);
    }
}
