//! An experiment must cite why two different output names deserve comparison.
//! Project state, language tools, natural language and network are unnecessary.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn run(dir: &Path, args: &[&str], input: &[u8], ok: bool) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(dir)
        .env_clear()
        .env("PATH", "")
        .args(args)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    if !ok {
        assert!(out.stdout.is_empty());
        return Value::Null;
    }
    serde_json::from_slice(&out.stdout).unwrap()
}
fn scan(dir: &Path, opts: &[&str]) -> Value {
    run(
        dir,
        &[&["scan", "--stateless"][..], opts].concat(),
        &[],
        true,
    )
}
fn cited(r: &Value, path: &str, line: u64) -> bool {
    r["investigation"]["evidence"]
        .as_array()
        .is_some_and(|es| es.iter().any(|e| e["path"] == path && e["line"] == line))
}
fn note(v: &Value) -> String {
    let i = &v["investigation"];
    format!("{} {}", i["check"], i["follow_up"])
}

const CARD: &str = "struct View { value: usize, details: String }\nfn render(raw: &str) -> View {\n    View { value: raw.len(), details: raw.to_lowercase() }\n}\nfn title(line: &str) -> usize {\n    render(line).value\n}\nfn details(text: &str) -> String {\n    render(text).details\n}\n";
const OTHER: &str = "struct Ticket { units: usize }\nfn compact(input: &str) -> Ticket {\n    Ticket { units: input.len() }\n}\nfn reserve(value: &str) -> usize {\n    compact(value).units\n}\n";

fn card(dir: &Path) {
    fs::write(dir.join("card.rs"), CARD).unwrap();
    fs::write(dir.join("ticket.rs"), OTHER).unwrap();
}
#[test]
fn disconnected_views_require_matching_operations_and_an_actual_second_read() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    card(p);
    for args in [
        &[][..],
        &["--path", "card.rs"],
        &["--anchor", "card.rs#title"],
        &["--anchor", "card.rs:6"],
        &["--anchor", "card.rs#render"],
        &["--anchor", "card.rs#title", "--metric", "time"],
    ] {
        let r = scan(p, args);
        let q = note(&r);
        assert!(
            q.contains("value") && q.contains("units") && q.contains("len") && q.contains('?'),
            "{args:?} {r}"
        );
        for (path, line) in [
            ("card.rs", 3),
            ("card.rs", 6),
            ("ticket.rs", 3),
            ("ticket.rs", 6),
            ("card.rs", 9),
        ] {
            assert!(cited(&r, path, line), "{path}:{line} {args:?} {r}");
        }
        assert!(r["investigation"]["evidence"].as_array().unwrap().len() <= 8);
    }
    assert!(!p.join(".weave").exists());
    for a in ["card.rs#missing", "card.rs:1", "card.rs#details"] {
        assert!(!cited(&scan(p, &["--anchor", a]), "ticket.rs", 3));
    }
    for alt in [
        OTHER.replace("&str", "&[u16]"),
        OTHER.replace("input.len()", "input.trim().len()"),
        OTHER.replace("input.len()", "input.chars().count()"),
        OTHER.replace("input.len()", "other.len()"),
        OTHER.replace("    Ticket {", "    let input = other();\n    Ticket {"),
        OTHER.replace("compact(value).units", "compact(value).payload"),
        OTHER.replace("compact(value).units", "\"compact(value).units\""),
        OTHER.replace("units: input.len()", "units: input.len() + 1"),
    ] {
        fs::write(p.join("ticket.rs"), &alt).unwrap();
        let r = scan(p, &["--anchor", "card.rs#title"]);
        assert!(
            !cited(&r, "ticket.rs", 3) && !note(&r).contains("units"),
            "{alt} {r}"
        );
    }
    card(p);
    fs::write(
        p.join("third.rs"),
        OTHER
            .replace("Ticket", "Third")
            .replace("units", "bytes")
            .replace("reserve", "visit")
            .replace("compact", "project"),
    )
    .unwrap();
    let r = scan(p, &["--anchor", "card.rs#title"]);
    assert!(
        !cited(&r, "ticket.rs", 3) && !cited(&r, "third.rs", 3),
        "{r}"
    );
}

const PY: &str = "from core import stamp\n\ndef full(buf):\n    return Wide(label=stamp(buf), body=inflate(buf))\n\ndef badge(blob):\n    return full(blob).label\n\ndef open_data(blob):\n    return full(blob).body\n";
const PEER: &str = "from core import stamp as sign\n\ndef narrow(raw):\n    return Meta(checksum=sign(raw))\n\ndef verify(blob):\n    return narrow(blob).checksum\n";
const CORE: &str = "def stamp(chunk):\n    return hash(chunk)\n";
fn python(p: &Path) {
    for (path, data) in [
        ("core.py", CORE),
        ("screen.py", PY),
        ("meta.py", PEER),
        ("unrelated.py", CORE),
    ] {
        fs::write(p.join(path), data).unwrap()
    }
}
#[test]
fn cross_file_aliases_need_a_common_definition_not_a_common_spelling() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    python(p);
    let a = ["--anchor", "screen.py#badge"];
    let r = scan(p, &a);
    for (name, line) in [
        ("core.py", 1),
        ("meta.py", 4),
        ("meta.py", 7),
        ("screen.py", 4),
        ("screen.py", 7),
        ("screen.py", 10),
    ] {
        assert!(cited(&r, name, line), "{name}:{line} {r}");
    }
    assert!(note(&r).contains("checksum") && note(&r).contains("stamp"));
    assert!(!cited(&r, "unrelated.py", 1));
    let s = json!({"snapshot":r["snapshot"],"via":"screen.py:7","at":"screen.py#full","calls":7,"work":{"made":14,"used":7}});
    run(p, &["setup"], &[], true);
    let warm = run(p, &["scan", "--anchor", "screen.py#badge"], &[], true);
    assert_eq!(r["investigation"], warm["investigation"]);
    let obs = |ok| run(p, &["scan", "--observe"], s.to_string().as_bytes(), ok);
    let measured = obs(true);
    assert!(
        cited(&measured, "meta.py", 4) && cited(&measured, "screen.py", 10),
        "{measured}"
    );
    assert_eq!(measured["reported"]["calls"], 7);
    for edited in [
        PEER.replace("from core", "from unrelated"),
        PEER.replace("sign(raw)", "sign(raw[::-1])"),
        PEER.replace("sign(raw)", "sign(other)"),
        PEER.replace("    return Meta", "    sign = transform\n    return Meta"),
        PEER.replace("sign(raw)", "sign(raw) + 1"),
    ] {
        fs::write(p.join("meta.py"), &edited).unwrap();
        obs(false);
        let changed = run(p, &["scan", "--anchor", "screen.py#badge"], &[], true);
        assert!(!note(&changed).contains("checksum"), "{edited} {changed}");
    }
    python(p);
    assert_eq!(obs(true), measured);
}

#[test]
fn editing_a_source_or_alternative_replays_the_same_visible_question() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    python(p);
    let review = |name, code: &str| {
        run(
            p,
            &[
                "what-if",
                "--stateless",
                "--scan",
                "--anchor",
                "screen.py#badge",
                "--replace",
                name,
            ],
            code.as_bytes(),
            true,
        )
    };
    let r = review("core.py", &CORE.replace("hash(chunk)", "len(chunk)"));
    assert!(cited(&r["before"], "core.py", 1));
    assert_eq!(
        r["before"]["investigation"]["check"],
        r["after"]["investigation"]["check"]
    );
    assert!(r["replay_experiment"]["next"].is_string(), "{r}");
    let moved = review("meta.py", &format!("\n\n{PEER}"));
    assert!(moved.get("replay_experiment").is_none());
    let peer = review("meta.py", &PEER.replace("from core", "from unrelated"));
    assert!(!cited(&peer["after"], "meta.py", 4));
    assert!(peer["replay_experiment"]["next"].is_string());
    let elsewhere = review("unrelated.py", &CORE.replace("hash(chunk)", "len(chunk)"));
    assert!(elsewhere.get("replay_experiment").is_none());
    assert_eq!(fs::read_to_string(p.join("core.py")).unwrap(), CORE);
    assert!(!p.join(".weave").exists());
}
#[test]
fn object_results_connect_only_when_the_selected_key_is_explicit() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("src.ts"),
        "export function bytes(s: string) {return s.length;}\n",
    )
    .unwrap();
    fs::write(p.join("a.ts"),"import {bytes} from './src';\nfunction parse(input: string){return {total: bytes(input), body: input.trim()};}\nfunction quota(d: string){return parse(d).total;}\n").unwrap();
    let body = "import {bytes as count} from './src';\nfunction offer(text: string){return {span: count(text)};}\nfunction show(d: string){return offer(d).span;}\n";
    let scope = ["--anchor", "a.ts#quota"];
    for (code, ok) in [
        (body.to_owned(), true),
        (
            body.replace("span: count(text)", "span: count(text), ...override"),
            false,
        ),
        (
            body.replace("span: count(text)", "[span]: count(text)"),
            false,
        ),
        (
            body.replace("span: count(text)", "span: count(text), span: 0"),
            false,
        ),
        (body.replace("count(text)", "count(text.trim())"), false),
    ] {
        fs::write(p.join("b.ts"), &code).unwrap();
        let r = scan(p, &scope);
        assert_eq!(cited(&r, "b.ts", 2), ok, "{code} {r}");
        assert_eq!(cited(&r, "src.ts", 1), ok);
    }
}

fn query(root: &Path, args: &[&str], data: &str, ok: bool) -> Value {
    run(root, args, data.as_bytes(), ok)
}
fn at(root: &Path, anchor: &str) -> Value {
    scan(root, &["--anchor", anchor])
}
fn has(r: &Value, line: u64) -> bool {
    cited(r, "app.rs", line)
}
const SHARED: &str = r#"struct Shelf{cache: Option<Pair>}
struct Pair{a: i32,b: u64}
impl Shelf {
    fn fill(&mut self, x: Option<i32>){ self.cache = Some(Pair { a:x.unwrap(),b:4 }); }
    fn text(&mut self) -> i32 {
        if self.cache.is_none() {
            self.fill(Some(2));
        }
        self.cache.as_ref().unwrap().a
    }
    fn size(&mut self) -> u64 {
        if self.cache.is_none() {
            self.fill(Some(2));
        }
        self.cache.as_ref().unwrap().b
    }
    fn locate(&mut self) {
        self.size();
    }
}
"#;
#[test]
fn different_readers_can_reach_the_same_initial_work_in_either_order() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("app.rs"), SHARED).unwrap();
    for anchor in [
        "app.rs#Shelf::text",
        "app.rs#Shelf::size",
        "app.rs#Shelf::fill",
        "app.rs:7",
        "app.rs:13",
    ] {
        let r = at(p, anchor);
        assert!(has(&r, 7) && has(&r, 13) && has(&r, 4), "{anchor} {r}");
        let q = r["investigation"].to_string();
        assert!(
            q.contains("text") && q.contains("size") && q.contains("fill"),
            "{q}"
        );
    }
    let r = at(p, "app.rs#Shelf::text");
    let sample =
        json!({"snapshot":r["snapshot"],"at":"app.rs#Shelf::fill","via":"app.rs:7","calls":1});
    let observed = query(
        p,
        &["scan", "--stateless", "--observe"],
        &sample.to_string(),
        true,
    );
    assert!(has(&observed, 13), "{observed}");
    assert_eq!(observed["reported"]["calls"], 1);
    let compare = query(
        p,
        &[
            "what-if",
            "--stateless",
            "--scan",
            "--replace",
            "app.rs",
            "--anchor",
            "app.rs#Shelf::text",
        ],
        &SHARED.replace("b:4", "b:6"),
        true,
    );
    assert!(compare["replay_experiment"]["next"].is_string());
    assert!(!p.join(".weave").exists());
}
#[test]
fn a_different_guard_argument_or_owner_is_not_the_same_setup() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for changed in [
        SHARED.replacen("is_none", "is_some", 1),
        SHARED.replacen("Some(2)", "Some(3)", 1),
        SHARED.replacen("self.fill", "other.fill", 1),
        SHARED.replacen("self.cache.is_none()", "self.other.is_none()", 1),
        SHARED.replacen("fn size", "}\nimpl Other {\n    fn size", 1),
    ] {
        fs::write(p.join("app.rs"), changed).unwrap();
        let r = at(p, "app.rs#Shelf::text");
        assert!(!has(&r, 13), "{r}");
    }
}

const CONVERT: &str = r#"struct Original{ id: usize }
struct Editable{ id: usize }
impl Original {
    fn create(text:&str) -> Result<Self, ()> { Ok(Self {id:text.len()}) }
    fn finish(&mut self) { record(); }
    fn change(mut self) -> Editable {
        self.finish();
        Editable { id:self.id }
    }
    pub fn identity(&self) -> usize { self.id }
}
impl Editable {
    pub fn identity(&self) -> usize { self.id }
}
impl TryFrom<&str> for Editable {
    type Error=();
    fn try_from(s:&str) -> Result<Self,Self::Error> {
        let x=Original::create(s)?;
        Ok(x.change())
    }
}
fn record() {}
"#;
#[test]
fn find_the_read_before_conversion_and_check_the_displaced_preparation() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("app.rs"), CONVERT).unwrap();
    let cold = query(p, &["scan", "--stateless"], "", true);
    assert!(has(&cold, 18) && has(&cold, 19), "{cold}");
    for anchor in [
        "app.rs#Editable::try_from",
        "app.rs#Original::create",
        "app.rs#Original::change",
        "app.rs#Original::identity",
        "app.rs#Editable::identity",
        "app.rs:18-19",
        "app.rs:7",
    ] {
        let r = at(p, anchor);
        for line in [4, 6, 7, 10, 13, 18, 19] {
            assert!(has(&r, line), "{anchor}:{line} {r}");
        }
        let q = r["investigation"].to_string();
        assert!(
            q.contains("identity") && q.contains("change") && q.contains("finish"),
            "{q}"
        );
    }
    assert!(!has(&at(p, "app.rs#Missing::identity"), 18));
    query(p, &["setup"], "", true);
    let prepared = query(p, &["scan"], "", true);
    assert_eq!(cold["investigation"], prepared["investigation"]);
    let preview = query(
        p,
        &[
            "what-if",
            "--scan",
            "--replace",
            "app.rs",
            "--anchor",
            "app.rs#Editable::try_from",
        ],
        &CONVERT.replace("record();", "other();"),
        true,
    );
    assert!(
        preview["replay_experiment"]["next"].is_string(),
        "{preview}"
    );
}
#[test]
fn an_unrelated_type_modified_field_or_second_assignment_cannot_supply_the_read() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for changed in [
        CONVERT.replace("id:self.id", "id:self.id+1"),
        CONVERT.replace("Ok(x.change())", "Ok(other.change())"),
        CONVERT.replace("Ok(x.change())", "x = other; Ok(x.change())"),
        CONVERT.replace("impl Editable {", "impl Different {"),
        CONVERT.replacen("{ self.id }", "{ self.id + 1 }", 1),
        CONVERT.replace("Original::create", "Different::create"),
        CONVERT.replace("Ok(x.change())", "Ok(x.change(unknown()))"),
    ] {
        fs::write(p.join("app.rs"), &changed).unwrap();
        let r = at(p, "app.rs#Editable::try_from");
        assert!(!has(&r, 10) || !has(&r, 13), "{changed} {r}");
    }
}

#[test]
fn matching_one_field_does_not_clear_a_changed_alternative_or_its_post_state() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let src = r#"struct Registry;
impl Registry {
    fn first(&mut self) -> (u32,u32) { self.reset(); (1,3) }
    fn second(&mut self) -> (u32,u32) { self.retain(); (1,3) }
    fn reset(&mut self) {}
    fn retain(&mut self) {}
    fn read(&mut self) -> u32 { self.first().1 }
    fn other(&mut self) -> u32 { self.second().1 }
}
"#;
    fs::write(p.join("r.rs"), src).unwrap();
    let preview = |body: &str| {
        query(
            p,
            &[
                "what-if",
                "--scan",
                "--stateless",
                "--anchor",
                "r.rs#Registry::read",
                "--replace",
                "r.rs",
            ],
            body,
            true,
        )
    };
    let changed = preview(&src.replace("self.retain()", "self.reset()"));
    let original = &changed["before"]["investigation"];
    assert_eq!(
        original["check"],
        changed["after"]["investigation"]["check"]
    );
    assert!(
        original["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "peer_producer")
    );
    assert!(
        changed["replay_experiment"]["next"].is_string(),
        "{changed}"
    );
    let unrelated = preview(&src.replace(
        "fn retain(&mut self) {}",
        "fn retain(&mut self) { /* unrelated to the cited expressions */ }",
    ));
    assert!(unrelated.get("replay_experiment").is_none());
    let moved = preview(&format!("\n{src}"));
    assert!(moved.get("replay_experiment").is_none());
}
#[test]
fn one_exact_setup_call_can_contain_an_argument_but_two_hits_cannot_share_a_count() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for (body, ok) in [
        ("self.stage(Some(value))", true),
        ("other.stage(Some(value))", false),
        ("self.stage(Some(value)); self.stage(None)", false),
        ("self.stage(self.stage(Some(value)))", false),
        ("self.stage(Some(value), None)", false),
        ("other.wrap(Some(value))", false),
    ] {
        let src = format!(
            "struct Job;\nimpl Job {{\n    fn stage(&mut self,x:Option<u32>){{}}\n    fn run(&mut self,value:u32) {{\n        {body};\n    }}\n}}"
        );
        fs::write(p.join("j.rs"), src).unwrap();
        let r = query(p, &["scan", "--stateless"], "", true);
        let data =
            json!({"snapshot":r["snapshot"],"calls":1,"at":"j.rs#Job::stage","via":"j.rs:5"});
        let q = query(
            p,
            &["scan", "--observe", "--stateless"],
            &data.to_string(),
            ok,
        );
        if ok {
            assert_eq!(q["reported"]["calls"], 1);
            assert_eq!(q["investigation"]["evidence"][0]["symbol"], "stage");
        }
    }
    assert!(!p.join(".weave").exists());
}
#[test]
fn formatting_and_unused_adapter_parameters_do_not_support_a_storage_hypothesis() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let fn_a = "fn convert(a:&[u8], value:usize) -> usize { let count = a.len(); if count>0 { count } else { value } }";
    for (parameters, yes) in [
        ("a:&[u8],\n value:usize,", false),
        ("a:&[u8], _unused:&[u32], value:usize", false),
        ("a:Vec<u8>, value:usize", true),
    ] {
        let fn_b = fn_a
            .replace("convert", "other")
            .replace("a:&[u8], value:usize", parameters);
        fs::write(p.join("input.rs"), format!("{fn_a}\n{fn_b}")).unwrap();
        let r = query(p, &["scan", "--stateless"], "", true);
        let found = r["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["kind"] == "alternative");
        assert_eq!(found, yes, "{parameters} {r}");
    }
}

fn inspect(p: &Path, data: &str, anchor: &str) -> Value {
    fs::write(p.join("policy.py"), data).unwrap();
    let result = at(p, anchor);
    assert!(!p.join(".weave").exists());
    result
}
fn cites(r: &Value, line: u64) -> bool {
    cited(r, "policy.py", line)
}
const CHECKS: &str = r#"class Gate:
    def check(self, actual, expect):
        return actual == expect

    def finished(self, item):
        for key, rule in self.constraints.pairs():
            found = item.lookup(key, None)
            good = self.check(found, rule)
            if not good:
                return False
        return True

    def fresh(self, name, fields):
        if not name:
            return False
        for label, want in self.constraints.pairs():
            value = fields.lookup(label)
            if not self.check(value, want):
                return False
        return True
"#;

#[test]
fn the_same_policy_runs_on_distinct_inputs_before_and_after_a_possible_conversion() {
    let d = tempfile::tempdir().unwrap();
    for selector in [
        "policy.py#Gate::finished",
        "policy.py#Gate::fresh",
        "policy.py#Gate::check",
        "policy.py:7-8",
        "policy.py:17-18",
    ] {
        let r = inspect(d.path(), CHECKS, selector);
        for n in [2, 6, 7, 8, 16, 17, 18] {
            assert!(cites(&r, n), "{n} {selector} {r}");
        }
        let note = r["investigation"].to_string();
        assert!(
            note.contains("finished")
                && note.contains("fresh")
                && note.contains("check")
                && note.contains('?'),
            "{note}"
        );
    }
}
#[test]
fn object_or_key_substitution_breaks_a_filter_comparison() {
    let d = tempfile::tempdir().unwrap();
    for altered in [
        CHECKS.replace("self.check(value", "peer.check(value"),
        CHECKS.replace("self.check(value", "self.check(other"),
        CHECKS.replace("check(value, want)", "check(value, default)"),
        CHECKS.replace("fields.lookup(label)", "fields.lookup(other)"),
        CHECKS.replace("fields.lookup(label)", "copied.lookup(label)"),
        CHECKS.replace(
            "in self.constraints.pairs():\n            value",
            "in self.other.pairs():\n            value",
        ),
        CHECKS.replace(
            "value = fields.lookup(label)",
            "value = fields.lookup(label)\n            value = replace(value)",
        ),
        CHECKS.replace("    def fresh", "class Other:\n    def fresh"),
        CHECKS.replace("    def fresh", "    @alter\n    def fresh"),
    ] {
        let r = inspect(d.path(), &altered, "policy.py#Gate::finished");
        assert!(!(cites(&r, 7) && cites(&r, 17)), "{altered} {r}");
    }
}

const FIRST: &str = r#"class Registry:
    def choose(self, key):
        for item in self.buckets:
            if item.kind == key:
                return item
        return None

    def listing(self, preferences):
        for key in preferences:
            entry = self.choose(key)
            if entry is not None:
                return entry.codes
        return None

    def index(self):
        output = {}
        for part in self.buckets:
            if part.visible():
                for code, number in part.codes.items():
                    output[number] = code
        return output
"#;
#[test]
fn selecting_one_and_traversing_many_need_a_conflicting_example() {
    let d = tempfile::tempdir().unwrap();
    for selector in [
        "policy.py#Registry::choose",
        "policy.py#Registry::listing",
        "policy.py#Registry::index",
        "policy.py:12",
        "policy.py:19",
    ] {
        let r = inspect(d.path(), FIRST, selector);
        for line in [3, 5, 10, 12, 17, 19] {
            assert!(cites(&r, line), "{selector} {line} {r}");
        }
        assert!(r["investigation"]["check"].as_str().unwrap().contains('?'));
    }
    for data in [
        FIRST.replace(
            "in self.buckets:\n            if part",
            "in self.hidden:\n            if part",
        ),
        FIRST.replace("self.choose(key)", "peer.choose(key)"),
        FIRST.replace("part.codes", "part.labels"),
        FIRST.replace("return item\n", "return other\n"),
        FIRST.replace("return entry.codes", "return replacement.codes"),
        FIRST.replace(
            "entry = self.choose(key)",
            "entry = self.choose(key)\n            entry = other",
        ),
    ] {
        let r = inspect(d.path(), &data, "policy.py#Registry::listing");
        assert!(!cites(&r, 19), "{data} {r}");
    }
}

#[test]
fn a_bare_call_does_not_inherit_an_unrelated_files_materialization() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let args = ["--anchor", "use.py#join", "--metric", "time"];
    for name in ["zip", "pair"] {
        fs::write(
            p.join("other.py"),
            format!("def {name}(a,b):\n    return list(a)\n"),
        )
        .unwrap();
        for (prefix, recognized) in [
            ("", false),
            ("from other import ", true),
            ("from missing import ", false),
        ] {
            let line = if prefix.is_empty() {
                String::new()
            } else {
                format!("{prefix}{name}\n")
            };
            fs::write(
                p.join("use.py"),
                format!("{line}def join(a,b):\n    return {name}(a,b)\n"),
            )
            .unwrap();
            let r = scan(p, &args);
            let pointed = r["findings"].to_string().contains("other.py");
            assert_eq!(pointed, recognized, "{name} {prefix} {r}");
        }
    }
}

const REBUILD: &str = r#"struct Buffer { values: Vec<u8> }
impl Buffer {
    fn normalize(&mut self) {
        let mut next = Buffer::new();
        for part in self.iter() {
            next.add(part.trim());
        }
        *self = next;
    }
    fn snapshot(&self) -> Buffer {
        let mut b = Buffer::new();
        b.values = self.values.clone();
        b
    }
    fn new() -> Self { Self { values: Vec::new() } }
    fn add(&mut self, value: u8) { self.values.push(value); }
}
"#;

#[test]
fn rebuilding_the_receiver_calls_for_an_outlier_test_against_its_copy_path() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("app.rs"), REBUILD).unwrap();
    let anchor = "app.rs#Buffer::normalize";
    for args in [
        &[][..],
        &["--path", "app.rs"],
        &["--anchor", anchor],
        &["--anchor", "app.rs:6"],
        &["--anchor", anchor, "--metric", "throughput"],
    ] {
        let r = scan(p, args);
        assert!(
            has(&r, 4) && has(&r, 6) && has(&r, 8) && has(&r, 12),
            "{args:?} {r}"
        );
        let q = note(&r);
        assert!(
            q.contains("snapshot") && q.contains("small") && q.contains("copy"),
            "{q}"
        );
    }
    for source in [
        REBUILD.replace("*self = next", "*self = previous"),
        REBUILD.replace("next.add(part", "other.add(part"),
        REBUILD.replace("self.iter()", "other.iter()"),
        REBUILD.replace("self.values.clone()", "other.values.clone()"),
        REBUILD.replace("self.values.clone()", "self.values.len()"),
        REBUILD.replace("next.add(part.trim());", "next.add(replacement);"),
    ] {
        fs::write(p.join("app.rs"), &source).unwrap();
        let r = at(p, anchor);
        assert!(!(has(&r, 6) && has(&r, 12)), "{source} {r}");
    }
}

#[test]
fn an_unreturned_literal_and_a_discarded_struct_are_not_field_sources() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    python(p);
    fs::write(p.join("meta.py"), PEER.replace("return Meta", "Meta")).unwrap();
    assert!(!cited(&at(p, "screen.py#badge"), "meta.py", 4));
    card(p);
    let discarded = OTHER.replace("input.len() }", "input.len() };");
    assert_ne!(OTHER, discarded);
    fs::write(p.join("ticket.rs"), discarded).unwrap();
    assert!(!cited(&at(p, "card.rs#title"), "ticket.rs", 3));
}

#[test]
fn conversion_sites_survive_instrumentation_but_a_different_receiver_cannot_borrow_the_counts() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let variant = CONVERT
        .replace("{ self.id }", "{ count(); self.id }")
        .replace("self.finish();", "log!(); self.finish();")
        .replace("let x=Original", "watch(); let x=Original");
    fs::write(p.join("app.rs"), &variant).unwrap();
    let r = at(p, "app.rs#Editable::try_from");
    for (line, name) in [(18, "Original::create"), (19, "Original::change")] {
        let data = json!({"snapshot":r["snapshot"],"at":format!("app.rs#{name}"),"via":format!("app.rs:{line}"),"calls":3});
        let q = query(
            p,
            &["scan", "--stateless", "--observe"],
            &data.to_string(),
            true,
        );
        assert_eq!(q["reported"]["calls"], 3);
        assert!(has(&q, 18) && has(&q, 4), "{q}");
        assert!(note(&q).contains("identity"), "{q}");
        let zero = json!({"calls":0, "snapshot":r["snapshot"],"at":format!("app.rs#{name}"),"via":format!("app.rs:{line}")});
        let empty = query(
            p,
            &["scan", "--stateless", "--observe"],
            &zero.to_string(),
            true,
        );
        assert!(note(&empty).contains("missed") && !note(&empty).contains("identity"));
    }
    fs::write(
        p.join("app.rs"),
        variant.replace("x.change()", "unrelated.change()"),
    )
    .unwrap();
    let new = at(p, "app.rs#Editable::try_from");
    let wrong = json!({"snapshot":new["snapshot"],"at":"app.rs#Original::change","via":"app.rs:19","calls":2});
    query(
        p,
        &["scan", "--stateless", "--observe"],
        &wrong.to_string(),
        false,
    );
}

const ATTACH: &str = "from typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from engine import Sink\n\nclass Sender:\n    def __init__(self, target: Sink, *options):\n        self.out = target\n\n    def send(self, item):\n        return self.out.accept(item, key=None)\n";
const SINK: &str = "class Sink:\n    def accept(self, item, key, flags=False):\n        if flags: notify(item)\n        return item\n";
#[test]
fn attribute_handoffs_stay_explicitly_reported_and_preserve_their_receiver_proof() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("engine.py"), SINK).unwrap();
    fs::write(p.join("send.py"), ATTACH).unwrap();
    let before = at(p, "send.py#Sender::send");
    assert!(!before["findings"].to_string().contains("engine.py"));
    let s = json!({"snapshot":before["snapshot"],"via":"send.py:10","at":"engine.py#Sink::accept","calls":4});
    let sample = s.to_string();
    let shown = query(p, &["scan", "--stateless", "--observe"], &sample, true);
    for (path, line) in [
        ("send.py", 3),
        ("send.py", 6),
        ("send.py", 7),
        ("send.py", 10),
        ("engine.py", 1),
        ("engine.py", 2),
    ] {
        assert!(cited(&shown, path, line), "{path}:{line} {shown}");
    }
    assert!(note(&shown).contains("receiver") && note(&shown).contains("annotation"));
    query(p, &["setup"], "", true);
    let prepared = query(p, &["scan", "--observe"], &sample, true);
    assert_eq!(shown["investigation"], prepared["investigation"]);
    let edited = ATTACH.replace("self.out.accept", "other.accept");
    let temp = tempfile::tempdir().unwrap();
    let proposed = temp.path().join("alternate.py");
    fs::write(&proposed, &edited).unwrap();
    let replay = query(
        p,
        &[
            "what-if",
            "--scan",
            "--observe",
            "--replace",
            "send.py",
            "--with",
            proposed.to_str().unwrap(),
        ],
        &sample,
        true,
    );
    assert!(replay["after"].get("reported").is_none());
    assert!(!replay["after"].to_string().contains("receiver_type"));
    fs::write(p.join("send.py"), edited).unwrap();
    query(p, &["scan", "--observe"], &sample, false);
}

#[test]
fn a_report_does_not_override_receiver_replacement_or_an_impossible_signature() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("engine.py"), SINK).unwrap();
    fs::write(p.join("shadow.py"), SINK).unwrap();
    for text in [
        ATTACH.replace("from engine", "from shadow"),
        ATTACH.replace("if TYPE_CHECKING:", "if debug:"),
        ATTACH.replace("target: Sink", "target: Other"),
        ATTACH.replace("self.out = target", "self.out = changed"),
        ATTACH.replace(
            "self.out = target",
            "self.out = target\n        self.out = alternate",
        ),
        ATTACH.replace(
            "return self.out",
            "self.out = other\n        return self.out",
        ),
        ATTACH.replace(
            "return self.out",
            "self.out.accept = callback\n        return self.out",
        ),
        ATTACH.replace("key=None", "wrong=None"),
        ATTACH.replace("key=None", "item=None"),
        ATTACH.replace("item, key=None", "item"),
        ATTACH.replace("item, key=None", "item, **kwargs"),
        ATTACH.replace("self.out.accept", "self.unrelated.accept"),
        ATTACH.replace("self.out.accept", "peer.out.accept"),
    ] {
        fs::write(p.join("send.py"), &text).unwrap();
        let r = at(p, "send.py#Sender::send");
        let line = text.lines().position(|l| l.contains(".accept(")).unwrap() + 1;
        let data = json!({"snapshot":r["snapshot"],"at":"engine.py#Sink::accept","via":format!("send.py:{line}"),"calls":1});
        query(
            p,
            &["scan", "--observe", "--stateless"],
            &data.to_string(),
            false,
        );
    }
}

#[test]
fn the_exact_declaration_line_and_symbol_reach_the_same_grounded_comparison() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    card(p);
    fs::write(p.join("app.rs"), CONVERT).unwrap();
    for (name, line) in [
        ("card.rs#title", "card.rs:5"),
        ("app.rs#Editable::try_from", "app.rs:17"),
    ] {
        let a = at(p, name);
        assert!(a["investigation"]["evidence"].is_array());
        assert_eq!(a["investigation"], at(p, line)["investigation"], "{line}");
    }
    assert!(
        at(p, "card.rs:4")["investigation"]
            .get("evidence")
            .is_none()
    );
    assert!(
        at(p, "app.rs:16")["investigation"]
            .get("evidence")
            .is_none()
    );
    assert!(
        at(p, "app.rs:21")["investigation"]
            .get("evidence")
            .is_none()
    );
}
#[test]
fn a_reported_guard_still_points_to_the_other_reader_after_leading_calls() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let observed = SHARED.replace("        if self.cache", "        event!(); if self.cache");
    fs::write(p.join("app.rs"), &observed).unwrap();
    let r = at(p, "app.rs#Shelf::size");
    let data =
        json!({"snapshot":r["snapshot"],"at":"app.rs#Shelf::fill","via":"app.rs:13","calls":1});
    let q = query(
        p,
        &["scan", "--stateless", "--observe"],
        &data.to_string(),
        true,
    );
    assert!(
        has(&q, 7) && has(&q, 13) && note(&q).contains("text"),
        "{q}"
    );
    assert!(has(&q, 18) && note(&q).contains("locate"), "{q}");
}
#[test]
fn comment_lines_do_not_consume_the_statement_budget_for_the_policy() {
    let d = tempfile::tempdir().unwrap();
    let source = CHECKS.replace(
        "        for key",
        &format!("{}        for key", "        # explanation\n".repeat(20)),
    );
    let r = inspect(d.path(), &source, "policy.py#Gate::fresh");
    assert!(cites(&r, 27) && cites(&r, 37), "{r}");
}
