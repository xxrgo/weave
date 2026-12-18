//! A first experiment is separate from the finding list and requires no prompt.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str], body: &str) -> String {
    let mut p = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .env_clear()
        .env("PATH", "")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    let result = p.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&result.stderr)
    );
    String::from_utf8(result.stdout).unwrap()
}
fn scan(root: &Path, args: &[&str]) -> Value {
    let args = [&["scan", "--json"][..], args].concat();
    serde_json::from_str(&run(root, &args, "")).unwrap()
}
fn location<'a>(r: &'a Value, role: &str) -> &'a Value {
    r["investigation"]["evidence"]
        .as_array()
        .and_then(|v| v.iter().find(|e| e["role"] == role))
        .unwrap_or_else(|| panic!("missing {role} in {r}"))
}
fn quiet(r: &Value) {
    assert!(r["investigation"].get("evidence").is_none(), "{r}");
}

const VIEW: &str = "from domain import prepare as make\ndef badge(doc):\n    record = make(doc)\n    return record.title\n";
const BUILD: &str =
    "def prepare(doc):\n    if doc is None: raise ValueError()\n    return Record(doc)\n";
#[test]
fn a_quiet_project_can_question_a_representation_from_either_end() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("page.py"), VIEW).unwrap();
    fs::write(p.join("domain.py"), BUILD).unwrap();
    fs::write(p.join("decoy.py"), "def prepare(doc): return doc\n").unwrap();
    let s = scan(p, &["--stateless"]);
    assert_eq!(s["status"], "no_match");
    assert!(s["findings"].as_array().unwrap().is_empty());
    assert_eq!(location(&s, "producer")["path"], "domain.py");
    assert_eq!(location(&s, "producer_call")["line"], 3);
    assert_eq!(location(&s, "member_read")["line"], 4);
    assert_eq!(location(&s, "producer_condition")["line"], 2);
    let observation = &s["investigation"];
    let text = run(p, &["scan"], "");
    for term in [
        "badge",
        "title",
        "prepare",
        "domain.py:2",
        "page.py:3",
        "page.py:4",
        observation["check"].as_str().unwrap(),
        observation["follow_up"].as_str().unwrap(),
    ] {
        assert!(text.contains(term), "missing {term} in {text}");
    }
    assert!(
        !text.contains("No supported route") && !text.contains("decoy") && text.len() <= 600,
        "{text}"
    );
    for args in [
        ["--path", "page.py"],
        ["--anchor", "page.py"],
        ["--anchor", "badge"],
        ["--anchor", "page.py#badge"],
        ["--anchor", "page.py:3"],
        ["--anchor", "page.py:4"],
        ["--anchor", "domain.py#prepare"],
        ["--anchor", "domain.py:2"],
    ] {
        assert_eq!(&scan(p, &args)["investigation"], observation, "{args:?}");
    }
    for metric in ["memory", "time", "throughput"] {
        let r = scan(p, &["--metric", metric]);
        assert_eq!(r["investigation"]["evidence"], observation["evidence"]);
    }
    for args in [
        ["--anchor", "prepare"],
        ["--anchor", "page.py#missing"],
        ["--anchor", "page.py:1"],
        ["--anchor", "page.py:3-99"],
        ["--path", "decoy.py"],
        ["--anchor", "decoy.py#prepare"],
    ] {
        quiet(&scan(p, &args))
    }
    assert!(!p.join(".weave").exists());
}

#[test]
fn an_existing_direct_consumer_is_a_control_not_proof_of_equivalence() {
    for (name, src) in [
        (
            "view.py",
            "def show(x): return render(shape(x))\ndef shape(x):return x.strip()\ndef render(value):return str(value)\ndef manual(y):return render(y)\n",
        ),
        (
            "view.ts",
            "function show(x:string){const y=shape(x);return render(y)}\nfunction shape(x:string){return x.trim()}\nfunction render(value:string){return value}\nfunction manual(y:string){return render(y)}\n",
        ),
        (
            "view.rs",
            "fn show(x:i32)->i32 {render(shape(x))}\nfn shape(x:i32)->i32 {x.abs()}\nfn render(value:i32)->i32 {value*2}\nfn manual(y:i32)->i32 {render(y)}\n",
        ),
    ] {
        let tmp = tempdir().unwrap();
        let p = tmp.path();
        fs::write(p.join(name), src).unwrap();
        let r = scan(p, &[]);
        assert!(r["findings"].as_array().unwrap().is_empty(), "{r}");
        for (role, line) in [
            ("producer_call", 1),
            ("producer", 2),
            ("consumer_call", 1),
            ("consumer", 3),
            ("direct_call", 4),
        ] {
            assert_eq!(location(&r, role)["line"], line);
        }
        let text = run(p, &["scan"], "");
        for label in ["show", "shape", "render", "manual", "?"] {
            assert!(text.contains(label), "{text}");
        }
        assert_eq!(
            scan(p, &["--anchor", &format!("{name}#show")])["investigation"],
            r["investigation"]
        );
    }
}

#[test]
fn prepared_and_preview_follow_changed_bindings_and_revert_without_history() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("page.py"), VIEW).unwrap();
    fs::write(p.join("domain.py"), BUILD).unwrap();
    fs::write(
        p.join("second.py"),
        "def prepare(doc): return Record(doc)\n",
    )
    .unwrap();
    let fresh = scan(p, &[]);
    run(p, &["setup"], "");
    assert_eq!(scan(p, &[])["investigation"], fresh["investigation"]);
    let graph = fs::read(p.join(".weave/graph.v1")).unwrap();
    let changed = VIEW.replace("domain", "second");
    let pair: Value = serde_json::from_str(&run(
        p,
        &["what-if", "--scan", "--replace", "page.py", "--json"],
        &changed,
    ))
    .unwrap();
    assert_eq!(pair["before"]["investigation"], fresh["investigation"]);
    assert_eq!(location(&pair["after"], "producer")["path"], "second.py");
    assert!(
        !pair["after"]["investigation"]
            .to_string()
            .contains("domain.py")
    );
    assert_eq!(fs::read(p.join(".weave/graph.v1")).unwrap(), graph);
    for next in [&changed, &VIEW.replace("domain", "absent"), VIEW] {
        fs::write(p.join("page.py"), next).unwrap();
        let r = scan(p, &[]);
        assert_eq!(
            r["investigation"],
            scan(p, &["--stateless"])["investigation"]
        );
        if next.contains("absent") {
            quiet(&r)
        } else if next == VIEW {
            assert_eq!(r["investigation"], fresh["investigation"])
        } else {
            assert_eq!(r["investigation"], pair["after"]["investigation"])
        }
    }
    assert!(!p.join(".weave/records.v1.json").exists());
}

#[test]
fn a_handoff_needs_live_unambiguous_calls_in_the_selected_body() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let name = p.join("page.py");
    fs::write(p.join("domain.py"), BUILD).unwrap();
    for invalid in [
        VIEW.replace("make(doc)", "other.make(doc)"),
        VIEW.replace("make(doc)", "make(doc, None)"),
        VIEW.replace("badge(doc)", "badge(doc, make)"),
        VIEW.replace("    return", "    record = other\n    return"),
        VIEW.replace("    return", "    touch(record)\n    return"),
        VIEW.replace("return record.title", "return other.title"),
        VIEW.replace("return record.title", "return lambda: record.title"),
        VIEW.replace("make(doc)", "make(doc) if doc else other"),
        VIEW.replace("make(doc)", "'make(doc)'"),
        VIEW.replace("def badge(doc):", "def badge(doc):\n    make = other"),
        format!("{VIEW}\ndef broken(\n"),
    ] {
        fs::write(&name, &invalid).unwrap();
        quiet(&scan(p, &[]));
        quiet(&scan(p, &["--anchor", "page.py#badge"]));
    }
    fs::write(&name, VIEW).unwrap();
    fs::write(
        p.join("domain.py"),
        format!("{BUILD}\npassword='PRIVATE_SENTINEL'\n"),
    )
    .unwrap();
    let r = scan(p, &[]);
    quiet(&r);
    assert!(!r.to_string().contains("domain.py") && !r.to_string().contains("PRIVATE_SENTINEL"));
}

#[test]
fn no_automatic_experiment_on_a_strong_finding_or_an_unrelated_or_empty_input() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("page.py"), VIEW).unwrap();
    fs::write(p.join("domain.py"), BUILD).unwrap();
    fs::write(
        p.join("other.py"),
        "def pick(data):return sorted(data)[0]\n",
    )
    .unwrap();
    let r = scan(p, &["--limit", "1"]);
    assert_eq!(r["findings"][0]["kind"], "demand");
    quiet(&r);
    let q = tempdir().unwrap();
    assert_eq!(run(q.path(), &["scan"], "").trim(), "No grounded match.");
    fs::write(q.path().join("empty.py"), "def one(x):return x\n").unwrap();
    quiet(&scan(q.path(), &[]));
    let plain = run(q.path(), &["scan", "--anchor", "empty.py#one"], "");
    assert!(
        plain.contains("Definition one") && !plain.contains("Trace the whole operation"),
        "{plain}"
    );
    let ask: Value = serde_json::from_str(&run(
        p,
        &[
            "ask",
            "where is badge?",
            "--anchor",
            "page.py#badge",
            "--json",
        ],
        "",
    ))
    .unwrap();
    assert!(ask.get("investigation").is_none());
}

#[test]
fn an_index_use_never_copies_its_key_or_assumes_a_computed_index_is_independent() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let code = "def rows(x): return dict(x)\ndef label(x):\n    data=rows(x)\n    return data['internal_sensitive_marker']\n";
    fs::write(p.join("read.py"), code).unwrap();
    let result = scan(p, &[]);
    assert_eq!(location(&result, "index_read")["line"], 4);
    assert!(!result.to_string().contains("internal_sensitive_marker"));
    for key in ["f(data)", "data", "1:", "other.index(data)"] {
        fs::write(
            p.join("read.py"),
            code.replace("'internal_sensitive_marker'", key),
        )
        .unwrap();
        quiet(&scan(p, &[]));
    }
}

#[test]
fn no_default_collection_assumption_for_a_shadowed_constructor() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for source in [
        "const Array={from(x){return x}};\n",
        "import { Array } from './other';\n",
        "class Array { static from(x){return x} }\n",
        "Array = replacement;\n",
    ] {
        fs::write(p.join("run.js"), format!("{source}function fetchAll(x){{return x.values()}}\nfunction show(x){{return Array.from(fetchAll(x))}}\n")).unwrap();
        quiet(&scan(p, &[]));
    }
}

#[test]
fn a_collection_boundary_has_a_specific_late_failure_control() {
    for (name, code) in [
        (
            "read.py",
            "def produce(x): return iter(x)\ndef all_items(x):return tuple(produce(x))\n",
        ),
        (
            "read.js",
            "function produce(x){return x.values()}\nfunction all_items(x){return Array.from(produce(x))}\n",
        ),
    ] {
        let tmp = tempdir().unwrap();
        let p = tmp.path();
        fs::write(p.join(name), code).unwrap();
        let r = scan(p, &[]);
        assert!(r["findings"].as_array().unwrap().is_empty(), "{r}");
        assert_eq!(location(&r, "producer")["line"], 1);
        assert_eq!(location(&r, "materialization")["line"], 2);
        let text = run(p, &["scan"], "");
        assert!(
            text.contains("first") && text.contains("late") && text.contains("produce"),
            "{text}"
        );
        fs::write(
            p.join(name),
            code.replace(
                "all_items(x)",
                if name.ends_with("py") {
                    "all_items(x,tuple)"
                } else {
                    "all_items(x,Array)"
                },
            ),
        )
        .unwrap();
        quiet(&scan(p, &[]));
    }
}

#[test]
fn a_branch_can_distinguish_the_effect_of_a_stage_from_its_return_value() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(
        p.join("part.py"),
        "def record(x):\n    if not x: raise ValueError()\n    saved.append(x)\n    return x\n",
    )
    .unwrap();
    let src = "from part import record\ndef submit(x):\n    record(x)\n    return x\n";
    fs::write(p.join("page.py"), src).unwrap();
    let s = scan(p, &[]);
    assert!(s["findings"].as_array().unwrap().is_empty(), "{s}");
    assert_eq!(location(&s, "discarded_call")["line"], 3);
    assert_eq!(location(&s, "producer_condition")["line"], 2);
    let value = src.replace("    record(x)\n    return x", "    return record(x)");
    fs::write(p.join("page.py"), &value).unwrap();
    let r = scan(p, &[]);
    assert_eq!(location(&r, "returned_call")["line"], 3);
    assert_ne!(
        r["investigation"]["follow_up"],
        s["investigation"]["follow_up"]
    );
    assert!(run(p, &["scan"], "").contains("replay"));
    fs::write(
        p.join("page.py"),
        src.replace("record(x)", "foreign.record(x)"),
    )
    .unwrap();
    quiet(&scan(p, &[]));
    fs::write(p.join("page.py"), src).unwrap();
    fs::write(p.join("part.py"), "def record(x): return x\n").unwrap();
    quiet(&scan(p, &[]));
}

#[test]
fn a_deeper_source_stays_linked_through_an_explicit_return_and_stops_on_redirection() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(p.join("page.py"), VIEW).unwrap();
    fs::write(
        p.join("real.py"),
        "def compile_model(v):\n    if v: return Ready(v)\n    return Empty()\n",
    )
    .unwrap();
    let route = "from real import compile_model as build\ndef prepare(doc): return build(doc)\n";
    fs::write(p.join("domain.py"), route).unwrap();
    let s = scan(p, &[]);
    assert_eq!(location(&s, "forward_call")["path"], "domain.py");
    assert_eq!(location(&s, "upstream")["path"], "real.py");
    assert_eq!(location(&s, "producer_condition")["path"], "real.py");
    assert!(s["investigation"]["evidence"].as_array().unwrap().len() <= 8);
    for item in [
        "page.py#badge",
        "domain.py#prepare",
        "real.py#compile_model",
        "real.py:2",
    ] {
        let r = scan(p, &["--anchor", item]);
        assert_eq!(r["investigation"], s["investigation"], "{item} {r}");
    }
    fs::write(
        p.join("domain.py"),
        route.replace("build(doc)", "other.build(doc)"),
    )
    .unwrap();
    let r = scan(p, &[]);
    assert!(!r["investigation"].to_string().contains("real.py"));
    assert_eq!(location(&r, "producer")["path"], "domain.py");
}

#[test]
fn the_optional_question_must_fit_with_complete_unambiguous_evidence() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let folder = "abcdefghij_".repeat(10);
    fs::create_dir(p.join(&folder)).unwrap();
    let name = format!("{folder}/show.py");
    let source = "def show(x):return draw(make(x))\ndef make(x):return prepare(x)\ndef prepare(x):\n    if not x:raise ValueError()\n    return x.strip()\ndef draw(x):return str(x)\ndef raw(x):return draw(x)\n";
    fs::write(p.join(&name), source).unwrap();
    quiet(&scan(p, &["--anchor", &format!("{name}#show")]));
    fs::rename(p.join(&name), p.join("show.py")).unwrap();
    let s = scan(p, &[]);
    assert_eq!(s["investigation"]["evidence"].as_array().unwrap().len(), 8);
    assert_eq!(location(&s, "direct_call")["line"], 7);
    fs::write(
        p.join("show.py"),
        source.replace("return draw(make(x))", "return draw(make(make(x)))"),
    )
    .unwrap();
    quiet(&scan(p, &["--anchor", "show.py#show"]));
}

#[test]
fn comment_siblings_cannot_hide_a_handoff_or_bridge_a_real_statement() {
    let cases = [
        (
            "entry.py",
            "def build(x): return x\ndef send(v): return v\ndef view(x):\n    v = build(x)",
            "    return ",
            "",
            "# note",
            "    touch(v)",
        ),
        (
            "entry.ts",
            "function build(x:Row){return x}\nfunction send(v:Row){return v.title}\nfunction view(x:Row){\n    const v = build(x);",
            "    return ",
            "\n}",
            "// note",
            "    touch(v);",
        ),
        (
            "entry.rs",
            "fn build(x:Row)->Row{x}\nfn send(v:Row)->u32{v.title}\nfn view(x:Row)->u32{\n    let v = build(x);",
            "    ",
            "\n}",
            "// note",
            "    touch(&v);",
        ),
    ];
    for (name, prefix, ret, end, comment, instruction) in cases {
        let tmp = tempdir().unwrap();
        let p = tmp.path();
        for (expr, role) in [("v.title", "member_read"), ("send(v)", "consumer_call")] {
            let test = |between: &str, tail: &str| {
                let src = format!("{prefix}\n{between}{ret}{expr}{tail}{end}");
                fs::write(p.join(name), src).unwrap();
                scan(p, &[])
            };
            let plain = test("", "");
            assert_eq!(location(&plain, role)["line"], 5);
            let note = format!("    {comment}\n");
            for (between, tail, line) in [
                (&note[..], "", 6),
                ("", note.as_str(), 5),
                (&note[..], &note[..], 6),
            ] {
                let r = test(between, tail);
                assert_eq!(
                    r["investigation"]["check"], plain["investigation"]["check"],
                    "{name} {expr}"
                );
                assert_eq!(location(&r, role)["line"], line);
                assert_eq!(location(&r, "producer_call")["line"], 4);
            }
            quiet(&test(&format!("{note}{instruction}\n{note}"), ""));
            quiet(&test(&note.repeat(70), ""));
            quiet(&test("", &note.repeat(70)));
        }
    }
}
