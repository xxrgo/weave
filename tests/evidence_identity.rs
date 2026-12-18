//! Static, measured and proposed paths must refer to the same expression.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn cli(p: &Path, args: &[&str], body: &[u8], ok: bool) -> Value {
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
    assert_eq!(
        out.status.success(),
        ok,
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    if !ok {
        assert!(out.stdout.is_empty());
        return json!({"error": String::from_utf8(out.stderr).unwrap()});
    }
    serde_json::from_slice(&out.stdout).unwrap()
}
fn scan(p: &Path, k: &str) -> Value {
    cli(p, &["scan", "--anchor", k, "--stateless"], b"", true)
}
fn role<'a>(r: &'a Value, k: &str) -> Option<&'a Value> {
    r["investigation"]["evidence"]
        .as_array()?
        .iter()
        .find(|e| e["role"] == k)
}
fn observed(p: &Path, via: &str, at: &str, ok: bool) -> Value {
    let r = scan(p, via);
    let input = json!({"snapshot":r["snapshot"],"via":via,"at":at,"calls":1});
    cli(
        p,
        &["scan", "--observe", "--stateless"],
        input.to_string().as_bytes(),
        ok,
    )
}
fn edit(p: &Path, at: &str, file: &str, change: &str) -> Value {
    cli(
        p,
        &[
            "what-if",
            "--scan",
            "--stateless",
            "--anchor",
            at,
            "--replace",
            file,
        ],
        change.as_bytes(),
        true,
    )
}

const CACHE: &str = r#"struct Block { cached: Option<(u32,u32)> }
impl Block {
    fn touch(&mut self) {}
    fn read(&mut self) { self.cached=Some((3, 7)); }
    fn low(&mut self)->u32{
        self.touch(); if self.cached.is_none() { self.read(); }
        self.cached.unwrap().0
    }
    fn high(&mut self)->u32{
        self.touch(); if self.cached.is_none() { self.read(); }
        self.cached.unwrap().1
    }
}
"#;
#[test]
fn guard_uses_the_actual_method_even_with_a_prefix_on_the_same_line() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("c.rs"), CACHE).unwrap();
    let r = scan(p, "c.rs#Block::low");
    assert_eq!(role(&r, "shared_setup").unwrap()["symbol"], "read", "{r}");
    let prep = observed(p, "c.rs:6", "c.rs#Block::read", true);
    let counter = observed(p, "c.rs:6", "c.rs#Block::touch", true);
    assert!(
        prep["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("high")
    );
    assert!(
        !counter["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("high")
    );
    let changed = edit(p, "c.rs#Block::low", "c.rs", &CACHE.replace("3, 7", "4, 8"));
    assert_eq!(
        changed["replay_experiment"]["reason"],
        "shared_path_changed"
    );
    let ambiguous = CACHE.replace("self.touch()", "self.read()");
    fs::write(p.join("c.rs"), ambiguous).unwrap();
    let bad = observed(p, "c.rs:6", "c.rs#Block::read", false);
    let msg = bad["error"].as_str().unwrap();
    assert!(
        msg.contains("line 6") && msg.contains("without via"),
        "{msg}"
    );
    let target = "c.rs#Block::read";
    let snapshot = scan(p, target);
    let count = json!({"snapshot":snapshot["snapshot"],"at":target,"calls":2});
    let target_only = cli(
        p,
        &["scan", "--observe", "--stateless"],
        count.to_string().as_bytes(),
        true,
    );
    assert!(
        role(&target_only, "reported_target").is_some()
            && role(&target_only, "reported_call").is_none()
    );
}
#[test]
fn a_third_reader_and_whitespace_do_not_hide_the_other_consumers() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    let third=CACHE.replace("\n}\n","\n    fn extra(&mut self)->u32{\n        if self.cached.is_none(){self.read();}\n        self.cached.unwrap().0\n    }\n}\n")
        .replacen("self.read();","self.read( );",1);
    fs::write(p.join("c.rs"), &third).unwrap();
    for name in ["low", "high", "extra"] {
        let r = scan(p, &format!("c.rs#Block::{name}"));
        assert_eq!(role(&r, "shared_setup").unwrap()["symbol"], "read");
    }
}

const CONVERT: &str = r#"struct Old { n:u32 }
struct Next { n:u32 }
impl Old {
    fn new(n:u32)->Result<Self,()> { Ok(Self{n}) }
    fn log(&self) {}
    fn ensure(&mut self) { self.n+=1; }
    fn into(mut self)->Next {
        self.log(); self.ensure();
        Next { n:self.n }
    }
    fn read(&self)->u32 { self.n }
}
impl Next {
    fn read(&self)->u32 { self.n }
    fn access(v:u32)->Result<Self,()>{
        let item=Old::new(v)?;
        Ok(item.into())
    }
}
impl From<Result<Old,()>> for Next {
    fn from(_:Result<Old,()>)->Self { Self{n:0} }
}
"#;
#[test]
fn the_hidden_adjustment_matters_even_when_its_line_has_another_call() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("src.rs"), CONVERT).unwrap();
    let key = "src.rs#Next::access";
    let r = scan(p, key);
    assert_eq!(
        role(&r, "preparation_definition").unwrap()["symbol"],
        "ensure"
    );
    let preview = edit(p, key, "src.rs", &CONVERT.replace("self.n+=1", "self.n+=2"));
    assert_eq!(
        preview["replay_experiment"]["reason"],
        "shared_path_changed"
    );
}
#[test]
fn the_result_wrapper_is_not_the_inner_receiver() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let direct = CONVERT.replace("Result<Self,()> { Ok(Self{n}) }", "Self { Self{n} }");
    let key = "src.rs#Next::access";
    for (s, accept) in [
        (CONVERT.to_owned(), true),
        (CONVERT.replace("(v)?", "(v)"), false),
        (direct.clone(), false),
        (direct.replace("(v)?", "(v)"), true),
    ] {
        fs::write(p.join("src.rs"), &s).unwrap();
        let r = scan(p, key);
        assert_eq!(role(&r, "conversion").is_some(), accept, "{s} {r}");
        observed(p, "src.rs:17", "src.rs#Old::into", accept);
    }
}

#[test]
fn a_lookup_is_not_evidence_of_writing_to_a_destination() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let text = "struct Bag { data:Vec<u8> }\nimpl Bag {\n    fn copy(&self)->Self { let mut b=Bag::new(); b.data=self.data.clone(); b }\n    fn make(&mut self) {\n        let mut next=Bag::new();\n        for x in self.iter(){next.change(x);}\n        *self=next;\n    }\n    fn new()->Self { Self{data:Vec::new()} }\n    fn change(&mut self,x:&u8){ self.data.push(*x); }\n    fn iter(&self)->std::slice::Iter<'_,u8>{self.data.iter()}\n}\n";
    fs::write(p.join("lib.rs"), text).unwrap();
    let a = "lib.rs#Bag::make";
    assert!(role(&scan(p, a), "output_write").is_some());
    let query = text.replace(
        "change(&mut self,x:&u8){ self.data.push(*x); }",
        "change(&self,x:&u8)->bool { self.data.contains(x) }",
    );
    for changed in [query.clone(), query.replace("let mut next", "let next")] {
        let pair = edit(p, a, "lib.rs", &changed);
        assert!(role(&pair["after"], "output_write").is_none(), "{pair}");
    }
}

fn choices(ext: &str, pattern: &str) -> String {
    if ext == "rs" {
        format!(
            "struct Options{{ brief:fn(&str)->Lite }}\nstruct Full {{ width:usize }}\nstruct Lite {{ amount:usize }}\nfn full(text:&str)->Full{{Full{{width:text.len()}}}}\nfn title(t:&str)->usize{{full(t).width}}\nfn brief(data:&str)->Lite{{Lite{{amount:data.len()}}}}\nfn send(t:&str,options:Options)->usize{{\n    {pattern}\n    brief(t).amount\n}}\n"
        )
    } else {
        format!(
            "function count(s){{return s.length;}}\nfunction full(text){{return {{width:count(text)}};}}\nfunction title(t){{return full(t).width;}}\nfunction brief(data){{return {{amount:count(data)}};}}\nfunction send(t,options){{\n    {pattern}\n    return brief(t).amount;\n}}\n"
        )
    }
}
#[test]
fn destructured_names_block_a_peer_without_treating_the_property_key_as_a_binding() {
    for (lang, rows) in [
        (
            "js",
            vec![
                ("const {brief} = options;", false),
                ("const {other: brief} = options;", false),
                ("const {brief: local} = options;", true),
                ("const {api: [brief = alt]} = options;", false),
                ("const {api: [local = brief]} = options;", true),
                ("const [one, ...brief] = options;", false),
                ("({brief}=options);", false),
            ],
        ),
        (
            "ts",
            vec![
                ("let {brief = def} = options;", false),
                ("let {stage: {fn: brief}} = options;", false),
            ],
        ),
        (
            "rs",
            vec![
                ("let Options { brief } = options;", false),
                ("let Options { brief: local } = options;", true),
                ("let Some(brief) = options else {return 0;};", false),
                ("let (other, mut brief) = options;", false),
                ("let [brief, ..] = options;", false),
                ("let r#brief = options.brief;", false),
                ("let [r#brief] = options;", false),
                ("let Options { r#brief } = options;", false),
                ("let Options { r#brief: local } = options;", true),
            ],
        ),
    ] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        let file = format!("s.{lang}");
        for (pattern, valid) in rows {
            let source = choices(lang, pattern);
            fs::write(p.join(&file), &source).unwrap();
            let r = scan(p, &format!("{file}#title"));
            assert_eq!(
                role(&r, "peer_input").is_some(),
                valid,
                "{lang} {pattern} {r}"
            );
            let line = source
                .lines()
                .position(|line| line.contains("brief(t).amount"))
                .unwrap()
                + 1;
            observed(
                p,
                &format!("{file}:{line}"),
                &format!("{file}#brief"),
                valid,
            );
        }
    }
}

#[test]
fn rust_alternatives_can_repeat_a_binding_without_losing_an_entire_file() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let variants = (0..44)
        .map(|i| format!("V{i}(Slot)"))
        .collect::<Vec<_>>()
        .join(", ");
    let patterns = (0..44)
        .map(|i| format!("Tag::V{i}(Slot {{ read: op, .. }})"))
        .collect::<Vec<_>>()
        .join(" | ");
    let code = format!(
        "struct Slot {{ read:fn()->usize }}\nenum Tag {{ {variants} }}\nfn read()->usize{{5}}\nfn process(tag:Tag)->usize{{\n    match tag {{\n        {patterns} => read()\n    }}\n}}\n"
    );
    for (s, valid) in [
        (code.clone(), true),
        (code.replace("read: op", "read"), false),
    ] {
        fs::write(p.join("k.rs"), s).unwrap();
        let r = scan(p, "k.rs#process");
        assert_eq!(r["coverage"]["scope"]["incomplete"], 0, "{r}");
        observed(p, "k.rs:6", "k.rs#read", valid);
    }
    let large = (0..140)
        .map(|i| format!("x{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let over = format!(
        "fn read()->usize{{1}}\nfn process(a:[u8;140])->usize{{\n    let [{large}]=a;\n    read()\n}}\n"
    );
    fs::write(p.join("k.rs"), over).unwrap();
    let r = scan(p, "k.rs#process");
    assert_eq!(r["coverage"]["scope"]["incomplete"], 1, "{r}");
    observed(p, "k.rs:4", "k.rs#read", false);
}

#[test]
fn a_rust_binding_starts_after_the_initializer_and_ends_at_its_block() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for (line, ok) in [
        ("let [read, y] = read(a);", true),
        ("let [read] = [other]; let [read, y] = read(a);", false),
        ("{ let [read] = [other]; } let [read, y] = read(a);", true),
        ("let read=other; {let [read, y]=read(a);}", false),
        ("let _ = read(a); let read=other;", true),
        ("for read in read(a) {}", true),
        ("for read in [other] { let _=read(a); }", false),
        ("if let Some(read) = x { } else { let _=read(a); }", true),
        ("if let Some(read) = x { let _=read(a); }", false),
        ("if let Some(read) = x && read(a)[0]>0 { }", false),
        ("match x { Some(read) if read(a)[0]>0 => {}, _=>{} }", false),
        ("match x { Some(read)=>{}, _=>{let _=read(a);} }", true),
    ] {
        let source = format!(
            "fn read(a:u8)->[u8;2]{{[a,1]}}\nfn sample(a:u8,x:Option<fn(u8)->[u8;2]>){{\n    {line}\n}}\n"
        );
        fs::write(p.join("s.rs"), source).unwrap();
        observed(p, "s.rs:3", "s.rs#read", ok);
    }
}

const SERVER: &str =
    "class Handler:\n    def accept(self, data, width, extra=False):\n        return data\n";
const CLIENT: &str = "from __future__ import annotations\nfrom typing import TYPE_CHECKING\nif TYPE_CHECKING:\n    from wrong import Unused; from core import Handler\nclass Client:\n    def __init__(self, channel: Handler):\n        self.sink = channel\n    def send(self, item):\n        self.seen += 1\n        return self.sink.accept(item, width=3).text\n";
#[test]
fn a_type_import_belongs_to_its_statement_and_the_member_can_take_an_inline_keyword() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("core.py"), SERVER).unwrap();
    fs::write(p.join("wrong.py"), format!("class Unused: pass\n{SERVER}")).unwrap();
    for (imports, line) in [
        ("from wrong import Unused; from core import Handler", 10),
        ("from core import Handler; from wrong import Unused", 10),
        ("from wrong import Unused\n    from core import Handler", 11),
    ] {
        let text = CLIENT.replace(
            "from wrong import Unused; from core import Handler",
            imports,
        );
        fs::write(p.join("client.py"), text).unwrap();
        let via = format!("client.py:{line}");
        let r = observed(p, &via, "core.py#Handler::accept", true);
        assert_eq!(role(&r, "receiver_defaults").unwrap()["line"], 2);
        observed(p, &via, "wrong.py#Handler::accept", false);
    }
}

#[test]
fn receiver_and_method_replacement_differ_from_incrementing_counters() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for (write, allowed) in [
        ("self.seen = 0", true),
        ("self.sink.visits = 1", true),
        ("self.sink.accept = other", false),
        ("self.sink.__dict__['accept'] = fake", false),
        ("self.sink.__class__ = Replacement", false),
        ("self.sink = replacement", false),
        ("self.sink.accept, ignored = values", false),
    ] {
        let text = CLIENT.replace(
            "self.sink = channel",
            &format!("self.sink = channel\n        {write}"),
        );
        fs::write(p.join("client.py"), text).unwrap();
        fs::write(p.join("core.py"), SERVER).unwrap();
        observed(p, "client.py:11", "core.py#Handler::accept", allowed);
    }
    fs::write(p.join("client.py"), CLIENT).unwrap();
    for (write, allowed) in [
        ("self.count = 1", true),
        ("self.accept = other", false),
        ("self.__dict__['accept'] = other", false),
    ] {
        let server = SERVER.replace(
            "class Handler:",
            &format!("class Handler:\n    def __init__(self): {write}"),
        );
        fs::write(p.join("core.py"), server).unwrap();
        observed(p, "client.py:10", "core.py#Handler::accept", allowed);
    }
}

#[test]
fn explicit_attribute_operations_hold_back_the_affected_method_only() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for (statement, valid) in [
        ("setattr(OBJ,'accept',other)", false),
        ("object.__setattr__(OBJ,'accept',other)", false),
        ("OBJ.__setattr__('accept',other)", false),
        ("setattr(OBJ, key, other)", false),
        ("setattr(OBJ, 'count', 1)", true),
        ("OBJ.__dict__.update(accept=other)", false),
        ("OBJ.__dict__.update(count=1,accept=other)", false),
        ("OBJ.__dict__.update(other)", false),
        ("OBJ.__dict__.update(count=1)", true),
        ("OBJ.__dict__['count']=1", true),
        ("OBJ.__dict__['accept']=other", false),
        ("setattr(OBJ, '__class__', Other)", false),
        ("setattr(peer, 'accept', other)", true),
    ] {
        let change = statement.replace("OBJ", "self.sink");
        fs::write(
            p.join("client.py"),
            CLIENT.replace(
                "self.sink = channel",
                &format!("self.sink = channel\n        {change}"),
            ),
        )
        .unwrap();
        fs::write(p.join("core.py"), SERVER).unwrap();
        observed(p, "client.py:11", "core.py#Handler::accept", valid);
        fs::write(p.join("client.py"), CLIENT).unwrap();
        let change = statement.replace("OBJ", "self");
        fs::write(
            p.join("core.py"),
            SERVER.replace(
                "class Handler:",
                &format!("class Handler:\n    def __init__(self): {change}"),
            ),
        )
        .unwrap();
        observed(p, "client.py:10", "core.py#Handler::accept", valid);
    }
}

#[test]
fn loops_over_a_finite_list_invalidate_only_the_keys_they_may_set() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let original = "class Labels(object):\n    names = ['width', 'size']\n\nclass Report:\n    def __init__(self):\n        for key in Labels.names:\n            setattr(self, '_' + key, custom)\n    def _validate(self,amount):\n        return amount\n    def check(self, value):\n        return self._validate(value)\n";
    let literal = original
        .replace("Labels.names:", "('queued', '_size'):")
        .replace("'_' + key", "key");
    for (s, ok) in [
        (literal.clone(), true),
        (literal.replace("'_size'", "'_validate'"), false),
        (
            literal.replace(
                "            setattr(self, key",
                "            key = '_validate'\n            setattr(self, key",
            ),
            false,
        ),
        (literal.replace("('queued', '_size')", "possible()"), false),
        (original.to_owned(), true),
        (original.replace("'size'", "'validate'"), false),
        (original.replace("'_' + key", "'_' + value"), false),
        (
            original.replace("class Labels(object):", "@replace\nclass Labels(object):"),
            false,
        ),
        (
            format!("{original}\nLabels.names.append('validate')\n"),
            false,
        ),
        (format!("{original}\nLabels.names = ['validate']\n"), false),
        (format!("{original}\nitems = Labels.names\n"), false),
        (
            format!("{original}\nclass Labels:\n    names=['validate']\n"),
            false,
        ),
        (
            original.replace("def __init__(self)", "def __init__(self, Labels)"),
            false,
        ),
    ] {
        fs::write(p.join("e.py"), &s).unwrap();
        let line = s
            .lines()
            .position(|x| x.contains("return self._validate"))
            .unwrap()
            + 1;
        observed(p, &format!("e.py:{line}"), "e.py#Report::_validate", ok);
    }
}

#[test]
fn invalid_keywords_do_not_establish_reads_across_producers() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for (key, valid) in [
        ("data=value", true),
        ("other=value", false),
        ("value", true),
        ("**mapping", false),
    ] {
        let source = format!(
            "def complete(raw): return raw\ndef small(data): return data\ndef title(x): return complete(x).name\ndef show(value): return small({key}).name\n"
        );
        fs::write(p.join("a.py"), source).unwrap();
        let r = scan(p, "a.py#title");
        assert_eq!(role(&r, "peer_producer").is_some(), valid, "{key} {r}");
        let w = observed(p, "a.py:3", "a.py#complete", true);
        assert_eq!(role(&w, "peer_producer").is_some(), valid);
        observed(p, "a.py:4", "a.py#small", valid);
    }
}

const CHOICE: &str = "class Directory:\n    def current(self, code):\n        for group in self.groups:\n            if group.code==code:\n                return group\n    def title(self, options):\n        for key in options:\n            result = self.current(key)\n            if result:\n                return result.items\n    def everything(self):\n        values=[]\n        for g in self.groups:\n            for field in g.items:\n                values.append(field)\n        return values\n";
#[test]
fn a_guard_assignment_can_replace_either_selected_value() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for (text, valid) in [
        (CHOICE.to_owned(), true),
        (
            CHOICE.replace("if result:", "if (result := result.other):"),
            false,
        ),
        (
            CHOICE.replace(
                "if group.code==code",
                "if (group := group.alias).code==code",
            ),
            false,
        ),
        (
            CHOICE
                .replace(
                    "            for field",
                    "            if (g := g.other):\n                for field",
                )
                .replace(
                    "                values.append",
                    "                    values.append",
                ),
            false,
        ),
        (
            CHOICE.replace("if result:", "if result and (event := ok()):"),
            true,
        ),
    ] {
        fs::write(p.join("d.py"), &text).unwrap();
        let r = scan(p, "d.py#Directory::title");
        assert_eq!(role(&r, "selected_field").is_some(), valid, "{text} {r}");
    }
}

#[test]
fn policy_inputs_can_have_equal_arity_but_must_still_reach_the_comparison() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let s = "class Matcher:\n    def compare(self,x,y):return x==y\n    def reject(self, row):\n        for key, rule in self.rules.items():\n            actual = row.get(key)\n            if not self.compare(actual,rule): return False\n        return True\n    def validate(self, obj):\n        for name, expected in self.rules.items():\n            value = obj.get(name)\n            if not self.compare(value,expected): return False\n        return True\n";
    for (prefix, allowed) in [
        ("", true),
        ("if row is None:\n            row = fresh()\n        ", true),
        ("row = self.other\n        ", false),
        (
            "if use_other:\n            row = self.other\n        ",
            false,
        ),
        ("if (row := self.fallback): pass\n        ", false),
        ("row, flags = self.other\n        ", false),
    ] {
        let source = s.replace("for key", &format!("{prefix}for key"));
        fs::write(p.join("m.py"), source).unwrap();
        let r = scan(p, "m.py#Matcher::reject");
        assert_eq!(role(&r, "shared_policy").is_some(), allowed, "{prefix} {r}");
        assert_eq!(
            role(&r, "policy_default").is_some(),
            prefix.contains("is None")
        );
    }
}
