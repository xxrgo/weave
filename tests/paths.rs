//! Run the public, prompt-free interface against disposable checkouts.
//! Controls change the binding or the decision, never the request.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn put(root: &Path, name: &str, code: &str) {
    let path = root.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, code).unwrap();
}
fn run(root: &Path, args: &[&str], proposal: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .arg("--json")
        .env("PATH", "")
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if !proposal.is_empty() {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(proposal.as_bytes())
            .unwrap();
    }
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn scan(root: &Path, anchor: &str) -> Value {
    run(root, &["scan", "--anchor", anchor], "")
}
fn lead(r: &Value) -> &Value {
    &r["findings"][0]
}
fn has(r: &Value, role: &str, path: &str, line: u32) -> bool {
    lead(r)["evidence"].as_array().is_some_and(|es| {
        es.iter()
            .any(|e| e["role"] == role && e["path"] == path && e["line"] == line)
    })
}
fn calls(r: &Value) -> Vec<(&str, u64)> {
    lead(r)["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["role"] == "via_call")
        .map(|e| (e["path"].as_str().unwrap(), e["line"].as_u64().unwrap()))
        .collect()
}

#[test]
fn selected_entry_is_local_even_when_another_program_uses_the_same_names() {
    let root = tempdir().unwrap();
    let p = root.path();
    let source = "from .core import choose\ndef start(values):\n    log(values)\n    return choose(values)\n";
    put(p, "features/ui.py", source);
    put(
        p,
        "features/core.py",
        "def choose(xs): return sorted(xs)[0]\n",
    );
    put(
        p,
        "extras/ui.py",
        "def start(xs): return choose(xs)\ndef choose(xs): return xs\n",
    );
    for r in [
        scan(p, "features/ui.py#start"),
        scan(p, "features/ui.py:4"),
        run(p, &["scan", "--stateless", "--path", "features/ui.py"], ""),
    ] {
        assert_eq!(lead(&r)["kind"], "demand", "{r}");
        assert_eq!(calls(&r), [("features/ui.py", 4)]);
        assert!(has(&r, "ordering", "features/core.py", 1));
        assert!(!r.to_string().contains("extras/"));
    }
    assert!(!p.join(".weave").exists());
    assert_ne!(lead(&scan(p, "features/ui.py:3"))["kind"], "demand");
    assert!(scan(p, "start")["findings"].as_array().unwrap().is_empty());
    for wrong in [
        source.replace(".core", "foreign.core"),
        source.replace("log(values)", "choose = other"),
        source.replace("choose(values)", "choose()"),
        source.replace("choose(values)", "obj.choose(values)"),
    ] {
        put(p, "features/ui.py", &wrong);
        let r = scan(p, "features/ui.py#start");
        assert_ne!(lead(&r)["kind"], "demand", "{r}");
        assert!(!r["follow"].to_string().contains("features/core.py"));
    }
}

#[test]
fn the_selected_call_is_filtered_before_ranking_and_a_local_match_does_not_hide_it() {
    let root = tempdir().unwrap();
    let p = root.path();
    put(
        p,
        "feed.py",
        "def match_all(rows, known):\n    for r in rows:\n        if r not in known:\n            known.append(r)\n\ndef tail(items): return sorted(items)[-1]\n\ndef build(rows, known):\n    match_all(rows, known)\n    tail(known)\n    return sorted(rows)[0]\n",
    );
    let full = scan(p, "feed.py#build");
    assert_eq!(lead(&full)["kind"], "growth", "{full}");
    assert_eq!(calls(&full), [("feed.py", 9)]);
    let narrow = scan(p, "feed.py:10");
    assert_eq!(lead(&narrow)["kind"], "demand", "{narrow}");
    assert_eq!(calls(&narrow), [("feed.py", 10)]);
    assert!(has(&narrow, "span", "feed.py", 10));
    assert!(has(&narrow, "ordering", "feed.py", 6));
    assert!(!narrow.to_string().contains("match_all"));
}

#[test]
fn explicit_relative_modules_and_member_receivers_are_not_wildcards() {
    let root = tempdir().unwrap();
    let p = root.path();
    let lib = "function brief(xs){return xs.sort()[0];}\nmodule.exports = { brief };\n";
    let source =
        "const { brief } = require('../lib/filter');\nfunction run(items){return brief(items);}\n";
    put(p, "app/start.js", source);
    put(p, "lib/filter.js", lib);
    let r = scan(p, "app/start.js#run");
    assert_eq!(lead(&r)["kind"], "demand", "{r}");
    assert_eq!(calls(&r), [("app/start.js", 2)]);
    for changed in [
        lib.replace("{ brief }", "{ another }"),
        lib.replace("module.exports", "// module.exports"),
        lib.replace("{ brief }", "{ brief: other }"),
    ] {
        put(p, "lib/filter.js", &changed);
        assert_ne!(lead(&scan(p, "app/start.js#run"))["kind"], "demand");
    }
    put(p, "lib/filter.js", lib);
    for wrong in [
        source.replace("../lib", "../elsewhere"),
        source.replace("const { brief }", "const { other: brief }"),
        source.replace("require(", "custom("),
        source.replace("run(items)", "run(items, brief)"),
    ] {
        put(p, "app/start.js", &wrong);
        assert_ne!(lead(&scan(p, "app/start.js#run"))["kind"], "demand");
    }
    let class = "class Watch:\n    def show(self, rows):\n        return self.pick(rows)\n    def pick(self, rows):\n        return sorted(rows)[0]\nclass Other:\n    def pick(self, rows): return rows\n";
    put(p, "watch.py", class);
    let member = scan(p, "watch.py#Watch::show");
    assert!(has(&member, "ordering", "watch.py", 5), "{member}");
    assert!(
        member["follow"]
            .to_string()
            .contains("watch.py#Watch::pick")
    );
    put(p, "watch.py", &class.replace("self.pick", "external.pick"));
    let wrong = scan(p, "watch.py#Watch::show");
    assert_ne!(lead(&wrong)["kind"], "demand", "{wrong}");
    assert!(!wrong["follow"].to_string().contains("Watch::pick"));
}

#[test]
fn a_callback_is_an_explicit_entry_and_never_a_delegation_from_registration() {
    let root = tempdir().unwrap();
    let p = root.path();
    let source = "import { choose } from './inner/worker';\nconst poll = install(async (data) => {\n    note(data);\n    return choose(data);\n});\nfunction later(data){ install(() => choose(data)); }\n";
    put(p, "ui.ts", source);
    put(
        p,
        "inner/worker.ts",
        "export function choose(xs: number[]){return xs.sort()[0];}\n",
    );
    for r in [
        scan(p, "ui.ts:2-5"),
        scan(p, "ui.ts:4"),
        run(p, &["scan", "--path", "ui.ts"], ""),
    ] {
        assert_eq!(lead(&r)["kind"], "demand", "{r}");
        assert!(has(&r, "callback_call", "ui.ts", 4));
        assert!(lead(&r)["objection"].as_str().unwrap().contains("callback"));
    }
    for sel in ["ui.ts:3", "ui.ts#later", "ui.ts:6"] {
        let r = scan(p, sel);
        assert_ne!(lead(&r)["kind"], "demand", "{sel} {r}");
    }
    for wrong in [
        source.replace("async (data)", "async (choose)"),
        source.replace("note(data);", "let choose = other;"),
        source.replace("return choose(data);", "return defer(() => choose(data));"),
        source.replace("./inner", "./wrong"),
    ] {
        put(p, "ui.ts", &wrong);
        assert_ne!(lead(&scan(p, "ui.ts:2-5"))["kind"], "demand");
    }
}

#[test]
fn grouped_use_needs_a_matching_local_crate_module_and_an_export() {
    let root = tempdir().unwrap();
    let p = root.path();
    let caller = "use delivery::{helpers::Status, core::dispatch};\nfn launch(rows:&[u8]){dispatch(rows);}\n";
    put(
        p,
        "Cargo.toml",
        "[package]\nname = \"delivery\"\nversion = \"0.0.1\"\n",
    );
    put(p, "src/lib.rs", "pub mod core;\npub mod helpers;\n");
    put(p, "src/main.rs", caller);
    put(
        p,
        "src/core.rs",
        "pub fn dispatch<'a>(rows: &'a [u8]) -> u8 {let mut v = rows.to_vec(); v.sort(); v[0]}\n",
    );
    let r = scan(p, "src/main.rs#launch");
    assert!(
        r["follow"].to_string().contains("src/core.rs#dispatch"),
        "{r}"
    );
    for wrong in [
        caller.replace("delivery", "remote"),
        caller.replace("core::dispatch", "wrong::dispatch"),
        caller.replace("core::dispatch", "core::other as dispatch"),
    ] {
        put(p, "src/main.rs", &wrong);
        assert!(
            !scan(p, "src/main.rs#launch")["follow"]
                .to_string()
                .contains("dispatch")
        );
    }
    put(p, "src/main.rs", caller);
    put(p, "src/lib.rs", "// pub mod core;\n");
    assert!(
        !scan(p, "src/main.rs#launch")["follow"]
            .to_string()
            .contains("dispatch")
    );
}

#[test]
fn rust_instance_calls_are_bidirectional_even_with_an_unrelated_impl() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let code = "struct Index;\nimpl Index {\n    fn scan_rows(&mut self, items: Vec<i32>) -> i32 {\n        self.pick(items)\n    }\n}\nimpl Index {\n    fn pick(&self, mut rows: Vec<i32>) -> i32 {\n        rows.sort();\n        rows[0]\n    }\n}\nstruct Peer;\nimpl Peer {\n    fn scan_rows(&self, v: Vec<i32>) -> i32 {self.pick(v)}\n    fn pick(&self, v: Vec<i32>) -> i32 { 42 }\n}\n";
    put(p, "rows.rs", code);
    for warm in [false, true] {
        if warm {
            run(p, &["setup"], "");
        }
        let r = scan(p, "rows.rs#Index::scan_rows");
        assert_eq!(lead(&r)["kind"], "demand", "{r}");
        assert!(has(&r, "via_call", "rows.rs", 4));
        assert!(r["follow"].to_string().contains("rows.rs#Index::pick"));
        let leaf = scan(p, "rows.rs#Index::pick");
        let e = leaf["follow"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["relation"] == "caller")
            .unwrap();
        assert_eq!(e["anchor"], "rows.rs#Index::scan_rows");
        assert_eq!(e["from"]["line"], 4);
        assert!(!leaf.to_string().contains("Peer"));
        let b = scan(p, "rows.rs#Peer::pick");
        assert!(has(&b, "possible_caller", "rows.rs", 15), "{b}");
        assert!(!b.to_string().contains("Index::scan_rows"));
    }
    for bad in [
        "foreign.pick(items)",
        "self::pick(items)",
        "self.child.pick(items)",
        "self.pick()",
        "later(|| self.pick(items))",
    ] {
        put(p, "rows.rs", &code.replace("self.pick(items)", bad));
        let r = scan(p, "rows.rs#Index::pick");
        assert!(!r["follow"].to_string().contains("scan_rows"), "{bad} {r}");
    }
}

#[test]
fn a_local_method_is_still_reachable_in_a_large_tree_with_repeated_names() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for index in 0..90 {
        put(
            p,
            &format!("part{index}.rs"),
            &format!(
                "struct Bag{index}; impl Bag{index} {{\nfn inspect(&self) {{ self.pick(); }}\nfn pick(&self) {{ }}\n}}"
            ),
        );
    }
    let r = scan(p, "part89.rs#Bag89::pick");
    assert!(has(&r, "possible_caller", "part89.rs", 2), "{r}");
    assert!(
        r["follow"].to_string().contains("part89.rs#Bag89::inspect"),
        "{r}"
    );
    assert!(!r.to_string().contains("part88.rs"));
}

#[test]
fn a_test_local_helper_cannot_lend_an_assertion_to_a_production_namesake() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    put(
        p,
        "src/lib.rs",
        "pub fn transform(tag: i32)->i32 { tag+1 }\n",
    );
    put(
        p,
        "tests/other.rs",
        "fn transform(n:i32)->i32 {0}\n#[test]\nfn checks_fixture(){assert_eq!(transform(0),0);}\n",
    );
    let r = scan(p, "src/lib.rs#transform");
    assert!(!r.to_string().contains("checks_fixture"), "{r}");
    assert!(!r.to_string().contains("tests/other.rs"), "{r}");
    put(p, "library.py", "def deliver(x): return x\n");
    for bad in [
        "def deliver(x): return x\ndef test_self(): assert deliver(0)==0\n",
        "from library import deliver\ndef test_self(deliver): assert deliver(0)==0\n",
        "from library import deliver\ndef test_self():\n    deliver=fixture\n    assert deliver(0)==0\n",
    ] {
        put(p, "test_other.py", bad);
        let a = scan(p, "library.py#deliver");
        assert!(!a.to_string().contains("test_other.py"), "{a}");
    }
    put(
        p,
        "test_other.py",
        "from library import deliver\ndef test_entry(): assert deliver(1)==1\n",
    );
    assert!(
        scan(p, "library.py#deliver")
            .to_string()
            .contains("test_entry")
    );
}

#[test]
fn a_named_helper_alone_is_not_a_reuse_claim_on_structured_selection() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let lib = "def write(item): return item.key\ndef backup(item): return write(item)\ndef submit(item): return write(item)\n";
    put(p, "orders.py", lib);
    for name in ["orders.py#submit", "orders.py#write"] {
        let r = scan(p, name);
        assert_ne!(lead(&r)["kind"], "reuse", "{r}");
        assert!(r["follow"].as_array().is_some_and(|v| !v.is_empty()));
    }
    put(p, "log.py", "def check(x): return write(x)\n");
    let r = scan(p, "log.py#check");
    assert!(!r["findings"].to_string().contains("orders.py"), "{r}");
}

#[test]
fn nested_rust_modules_require_the_actual_unambiguous_declaration_chain() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let head = "mod engine;\nfn run(x:Vec<u32>)->u32 { engine::tables::first(x) }\n";
    let helper = "pub fn first(mut data:Vec<u32>) -> u32 {data.sort(); data[0]}\n";
    put(p, "src/main.rs", head);
    put(p, "src/engine/mod.rs", "pub mod tables;\n");
    put(p, "src/engine/tables.rs", helper);
    for site in ["src/main.rs#run", "src/main.rs:2"] {
        let r = scan(p, site);
        assert_eq!(lead(&r)["kind"], "demand", "{r}");
        assert!(
            r["follow"]
                .to_string()
                .contains("src/engine/tables.rs#first")
        );
    }
    for wrong in [
        "// pub mod tables;",
        "mod wrong;",
        "#[path = \"somewhere.rs\"]\npub mod tables;",
    ] {
        put(p, "src/engine/mod.rs", wrong);
        let r = scan(p, "src/main.rs#run");
        assert_ne!(lead(&r)["kind"], "demand", "{r}");
        assert!(!r["follow"].to_string().contains("tables.rs"));
    }
    put(p, "src/engine/mod.rs", "pub mod tables;\n");
    put(p, "src/engine.rs", "pub mod tables;\n");
    let r = scan(p, "src/main.rs#run");
    assert_ne!(lead(&r)["kind"], "demand", "{r}");
    fs::remove_file(p.join("src/engine.rs")).unwrap();
    put(
        p,
        "src/main.rs",
        &head.replace("mod engine;", "mod engine;\nmod view;"),
    );
    put(
        p,
        "src/view.rs",
        "use crate::engine::tables::first;\npub fn display(x:Vec<u32>)->u32 {first(x)}\n",
    );
    let r = scan(p, "src/view.rs#display");
    assert_eq!(lead(&r)["kind"], "demand", "{r}");
}

#[test]
fn dynamic_or_shadowed_module_objects_withhold_commonjs_routes() {
    let d = tempdir().unwrap();
    let p = d.path();
    let entry = "const { pick } = require('./data');\nfunction show(xs){ return pick(xs); }\n";
    let provider = "function pick(xs) {return xs.sort()[0];}\nmodule.exports = {pick};\n";
    for (a, b) in [
        (format!("const require=other;\n{entry}"), provider.into()),
        (
            format!("function require(path){{return {{}};}}\n{entry}"),
            provider.into(),
        ),
        (entry.into(), format!("const module={{}};\n{provider}")),
        (
            entry.into(),
            format!("{provider}\nmodule.exports.pick=other;"),
        ),
        (entry.into(), format!("{provider}\npick=other;")),
    ] {
        put(p, "entry.js", &a);
        put(p, "data.js", &b);
        let r = scan(p, "entry.js#show");
        assert_ne!(lead(&r)["kind"], "demand", "{a} {b} {r}");
        assert!(!r["follow"].to_string().contains("data.js"), "{r}");
    }
}

#[test]
fn renamed_constructor_requires_the_exact_class_and_a_stable_receiver() {
    let root = tempdir().unwrap();
    let p = root.path();
    let src = "from grades import Ledger as Tariff\ndef quote(xs):\n    book = Tariff()\n    return book.floor(xs)\n";
    let class = "class Ledger:\n    def floor(self,xs): return sorted(xs)[0]\n";
    put(p, "grades.py", class);
    put(p, "aaa.py", class);
    put(p, "gate.py", src);
    for r in [
        scan(p, "gate.py#quote"),
        scan(p, "gate.py:4"),
        run(p, &["scan", "--stateless", "--limit", "1"], ""),
    ] {
        assert!(has(&r, "ordering", "grades.py", 2), "{r}");
        assert!(has(&r, "via_call", "gate.py", 4), "{r}");
        assert!(has(&r, "construction", "gate.py", 3), "{r}");
    }
    for bad in [
        src.replace("grades", "absent"),
        src.replace("Ledger", "Other"),
        src.replace("return book", "book = other\n    return book"),
        src.replace("book.floor", "alien.floor"),
        src.replace("quote(xs)", "quote(xs,Tariff)"),
    ] {
        put(p, "gate.py", &bad);
        let r = scan(p, "gate.py#quote");
        assert_ne!(lead(&r)["kind"], "demand", "{r}");
    }
}

#[test]
fn callback_body_can_reach_a_second_operation_without_promoting_registration() {
    let root = tempdir().unwrap();
    let p = root.path();
    let source =
        "import { decode as read } from './wave.js';\nonData(xs => {\n  return read(xs);\n});\n";
    put(p, "panel.js", source);
    put(
        p,
        "wave.js",
        "export function decode(xs){ return select(xs); }\nfunction select(xs){ return xs.sort()[0]; }\n",
    );
    let r = scan(p, "panel.js:3");
    assert!(has(&r, "callback_call", "panel.js", 3), "{r}");
    assert!(has(&r, "via_call", "wave.js", 1));
    assert!(has(&r, "ordering", "wave.js", 2));
    assert_ne!(lead(&scan(p, "panel.js:2"))["kind"], "demand");
    for bad in [
        source.replace("decode", "other"),
        source.replace("xs =>", "(xs,read) =>"),
        source.replace("./wave", "./absent"),
    ] {
        put(p, "panel.js", &bad);
        assert_ne!(lead(&scan(p, "panel.js:3"))["kind"], "demand");
    }
}

#[test]
fn chained_navigation_and_project_checks_use_resolved_aliases() {
    let root = tempdir().unwrap();
    let p = root.path();
    let src = "from forward import relay as send\ndef open_bin(xs): return send(xs)\n";
    put(p, "door.py", src);
    put(
        p,
        "forward.py",
        "from measures import weigh\ndef relay(xs): return weigh(xs)\n",
    );
    put(
        p,
        "measures.py",
        "def weigh(xs): return sample(xs)\ndef sample(xs): return sorted(xs)[0]\n",
    );
    put(
        p,
        "test_door.py",
        "from door import open_bin\ndef test_open(): assert open_bin([3,1]) == 1\n",
    );
    let r = scan(p, "door.py#open_bin");
    assert!(
        r["follow"].to_string().contains("measures.py#sample"),
        "{r}"
    );
    let all = run(p, &["scan", "--stateless", "--limit", "1"], "");
    assert!(has(&all, "assertion", "test_door.py", 2), "{all}");
    assert_eq!(
        calls(&all),
        [("door.py", 2), ("forward.py", 2), ("measures.py", 1)]
    );
    for bad in [
        src.replace("forward", "absent"),
        src.replace("relay", "missing"),
        src.replace("open_bin(xs)", "open_bin(xs,send)"),
    ] {
        put(p, "door.py", &bad);
        assert!(
            !scan(p, "door.py#open_bin")["follow"]
                .to_string()
                .contains("measures.py")
        );
        assert!(!has(
            &run(p, &["scan", "--limit", "1"], ""),
            "assertion",
            "test_door.py",
            2
        ));
    }
}

#[test]
fn a_more_specific_challenge_survives_ranking_and_rebinding() {
    let root = tempdir().unwrap();
    let p = root.path();
    let src = "from normal import order as arrange\nfrom stream import early as choose\ndef decide(xs,quick):\n    if quick:\n        return choose(xs)\n    else:\n        return arrange(xs)\n";
    put(p, "switch.py", src);
    put(p, "normal.py", "def order(xs): return sorted(xs)[0]\n");
    put(p, "stream.py", "def early(xs): return min(xs)\n");
    for r in [
        scan(p, "normal.py#order"),
        scan(p, "switch.py#decide"),
        run(p, &["scan", "--limit", "1"], ""),
    ] {
        assert!(has(&r, "ordering", "normal.py", 1), "{r}");
        assert!(has(&r, "alternative_definition", "stream.py", 1), "{r}");
        assert!(has(&r, "peer_call", "switch.py", 5), "{r}");
        assert!(has(&r, "guard", "switch.py", 4), "{r}");
    }
    for bad in [
        src.replace("stream", "missing"),
        src.replace("choose(xs)", "choose(ys)"),
        src.replace("early", "absent"),
    ] {
        put(p, "switch.py", &bad);
        assert!(!has(
            &scan(p, "normal.py#order"),
            "alternative_definition",
            "stream.py",
            1
        ));
    }
}

#[test]
fn combined_assertion_through_a_rename_changes_the_review_question() {
    let root = tempdir().unwrap();
    let p = root.path();
    put(
        p,
        "pump.py",
        "def drain(pause, restart):\n    if pause:\n        stop()\n    if restart:\n        start()\n    return True\n",
    );
    let cases = "from pump import drain as cycle\ndef test_one(): assert cycle(True,False)\ndef test_two(): assert cycle(False,True)\n";
    put(p, "test_pump.py", cases);
    put(
        p,
        "decoy.py",
        &fs::read_to_string(p.join("pump.py")).unwrap(),
    );
    assert_ne!(lead(&scan(p, "decoy.py#drain"))["kind"], "interaction");
    for r in [
        scan(p, "pump.py#drain"),
        run(p, &["scan", "--limit", "1"], ""),
    ] {
        assert_eq!(lead(&r)["kind"], "interaction", "{r}");
    }
    for bad in [
        format!("{cases}def test_both(): assert cycle(True,True)\n"),
        cases.replace("from pump", "from other"),
        cases.replace("assert cycle(True,False)", "cycle(True,False); assert 1"),
    ] {
        put(p, "test_pump.py", &bad);
        assert_ne!(lead(&scan(p, "pump.py#drain"))["kind"], "interaction");
    }
}

#[test]
fn parameter_dispatch_needs_the_selected_argument_and_an_actual_invocation() {
    let root = tempdir().unwrap();
    let p = root.path();
    let entry = "from runner import apply\nfrom policy import select as find\ndef emit(rows):\n    return apply(rows,find)\n";
    let runner = "def apply(values,callback):\n    return callback(values)\n";
    put(p, "panel.py", entry);
    put(p, "runner.py", runner);
    put(p, "policy.py", "def select(xs): return sorted(xs)[0]\n");
    put(p, "fake.py", "def find(xs): return sorted(xs)[-1]\n");
    let r = scan(p, "panel.py:4");
    assert!(has(&r, "ordering", "policy.py", 1), "{r}");
    assert!(has(&r, "via_call", "panel.py", 4));
    assert!(has(&r, "callback_invocation", "runner.py", 2));
    assert!(!r.to_string().contains("fake.py"));
    for bad in [
        "    return callback",
        "    return schedule(callback)",
        "    return lambda: callback(values)",
        "    callback=elsewhere\n    return callback(values)",
        "    return obj.callback(values)",
        "    return callback()",
    ] {
        put(
            p,
            "runner.py",
            &format!("def apply(values,callback):\n{bad}\n"),
        );
        assert_ne!(lead(&scan(p, "panel.py#emit"))["kind"], "demand", "{bad}");
    }
    put(p, "runner.py", runner);
    for bad in [
        entry.replace("rows,find", "find,rows"),
        entry.replace("emit(rows)", "emit(rows,find)"),
        entry.replace("policy", "absent"),
        entry.replace("rows,find", "rows,obj.find"),
    ] {
        put(p, "panel.py", &bad);
        assert_ne!(lead(&scan(p, "panel.py#emit"))["kind"], "demand", "{bad}");
    }
}

#[test]
fn grouped_rust_alias_requires_the_actual_export() {
    let root = tempdir().unwrap();
    let p = root.path();
    let entry =
        "mod vat;\nuse crate::vat::{lowest as pick};\nfn submit(xs: Vec<u32>)->u32 {pick(xs)}\n";
    put(p, "src/main.rs", entry);
    put(
        p,
        "src/vat.rs",
        "pub fn lowest(mut v:Vec<u32>)->u32 {v.sort(); v[0]}\n",
    );
    let r = scan(p, "src/main.rs#submit");
    assert!(r["follow"].to_string().contains("src/vat.rs#lowest"), "{r}");
    put(p, "src/main.rs", &entry.replace("lowest as", "missing as"));
    assert!(
        !scan(p, "src/main.rs#submit")["follow"]
            .to_string()
            .contains("src/vat.rs#lowest")
    );
}

#[test]
fn ambiguous_import_roots_and_rebound_classes_are_not_fallbacks() {
    let root = tempdir().unwrap();
    let p = root.path();
    put(
        p,
        "gate.py",
        "from curve import first as choose\ndef price(xs): return choose(xs)\n",
    );
    put(p, "curve.py", "def other(xs): return xs\n");
    put(p, "src/curve.py", "def first(xs): return sorted(xs)[0]\n");
    assert_ne!(lead(&scan(p, "gate.py#price"))["kind"], "demand");
    let src = "from model import Cost as Fee\ndef price(xs):\n    bill=Fee()\n    return bill.first(xs)\n";
    let cls = "class Cost:\n    def first(self,xs): return sorted(xs)[0]\n";
    put(p, "model.py", cls);
    for bad in [
        format!("{src}class Fee: pass\n"),
        src.replace("bill=Fee()", "bill=Fee()\n    bill=Fee()"),
    ] {
        put(p, "gate.py", &bad);
        assert_ne!(lead(&scan(p, "gate.py#price"))["kind"], "demand");
    }
    put(p, "gate.py", src);
    for bad in [
        format!("{cls}Cost=other\n"),
        format!("{cls}Cost.first=mock\n"),
        format!("{cls}class Cost: pass\n"),
        cls.replace("Cost:", "Cost(Base):"),
    ] {
        put(p, "model.py", &bad);
        assert_ne!(lead(&scan(p, "gate.py#price"))["kind"], "demand", "{bad}");
    }
}
