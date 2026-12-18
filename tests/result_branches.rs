//! A call shape alone cannot tell a reader how to use a result.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

const PAIR: &str = r#"def divide(items, mode):
    return items, items, mode

def publish(items, mode):
    keys, values, tag = divide(items, mode)
    if tag == 71:
        # A direct result, rather than an argument to a transformation.
        return keys, values
    if mode == 3:
        return project(keys, values, tag)
    return mirror(values, keys)

def preview(items):
    a, b, flag = divide(items, mode=9)
    if flag != 0:
        left, right = a, b
    else:
        left, right = merge(
            a, b, flag, keep=True
        )
    return left, right
"#;

fn run(root: &Path, args: &[&str], input: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .arg("--json")
        .args(args)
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
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn scan(root: &Path, entry: &str) -> Value {
    run(root, &["scan", "--stateless", "--anchor", entry], "")
}
fn branch(report: &Value) -> Option<&Value> {
    report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["kind"] == "result_branch")
}
fn question(r: &Value) -> &Value {
    let f = branch(r).unwrap_or_else(|| panic!("missing branch evidence in {r}"));
    assert_eq!(f["standing"], "question");
    assert!(f["evidence"].as_array().unwrap().len() <= 8);
    f
}

#[test]
fn both_consumers_show_the_test_and_two_distinct_uses_from_either_end() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("work.py"), PAIR).unwrap();
    for anchor in [
        "work.py#publish",
        "work.py#preview",
        "work.py#divide",
        "work.py:1",
        "work.py:5",
        "work.py:6",
        "work.py:8",
        "work.py:10",
        "work.py:15",
        "work.py:16",
        "work.py:18",
    ] {
        let report = scan(root, anchor);
        let hit = question(&report);
        let line = hit["summary"].as_str().unwrap();
        for part in [
            "publish",
            "preview",
            "output 3",
            "divide",
            "outputs 1 and 2",
        ] {
            assert!(line.contains(part), "{anchor}: {hit}");
        }
        let details = hit["alternative"].as_str().unwrap();
        for part in ["return", "assign", "project", "merge"] {
            assert!(details.contains(part), "{anchor}: {hit}");
        }
        let evidence = hit["evidence"].as_array().unwrap();
        let outputs = &hit["output_use"];
        assert_eq!(outputs["tested"], 3);
        assert_eq!(outputs["used"], json!([1, 2]));
        let readers = outputs["readers"].as_array().unwrap();
        assert_eq!(readers.len(), 2);
        for reader in readers {
            let i = reader["test_index"].as_u64().unwrap() as usize;
            assert_eq!(evidence[i]["role"], "unpack_test");
            let (yes, other) = match evidence[i]["symbol"].as_str().unwrap() {
                "preview" => ("assign", "merge"),
                "publish" => ("return", "project"),
                _ => panic!("unrelated use"),
            };
            assert_eq!(reader["then_use"], json!({"kind":yes}));
            assert_eq!(reader["other_use"], json!({"kind":"pass","callee":other}));
            assert_eq!(evidence[i + 1]["role"], "then_use");
            assert_eq!(evidence[i + 2]["role"], "other_use");
        }
        for (line, end) in [
            (1, 1),
            (5, 6),
            (8, 8),
            (10, 10),
            (14, 15),
            (16, 16),
            (18, 18),
        ] {
            assert!(
                evidence
                    .iter()
                    .any(|e| e["line"] == line && e["end_line"].as_u64().unwrap_or(line) == end),
                "{anchor}: {evidence:?}"
            );
        }
        assert!(hit["check"].as_str().unwrap().contains("both"));
        assert!(hit["objection"].as_str().unwrap().contains("meaning"));
    }
    for anchor in [
        "work.py#absent",
        "work.py:11",
        "work.py:12",
        "work.py:21",
        "work.py:3-10",
    ] {
        assert!(branch(&scan(root, anchor)).is_none(), "{anchor}");
    }
    let plain = run(root, &["scan", "--stateless"], "");
    question(&plain);
    assert!(
        plain["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("earlier result")
    );
    let timed = run(
        root,
        &[
            "scan",
            "--stateless",
            "--anchor",
            "work.py#publish",
            "--metric",
            "time",
        ],
        "",
    );
    question(&timed);
    assert_eq!(timed["investigation"]["metric"], "elapsed_time");
    assert_eq!(
        plain["findings"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["kind"] == "result_branch")
            .count(),
        1
    );
    assert!(!root.join(".weave").exists());
    run(root, &["setup"], "");
    let warm = run(root, &["scan", "--path", "work.py"], "");
    let cold = run(root, &["scan", "--stateless", "--path", "work.py"], "");
    assert_eq!(warm["findings"], cold["findings"]);
    question(&warm);
}

#[test]
fn one_reader_needs_no_peer_keyword_or_special_position() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    for (name, text) in [
        (
            "c.py",
            "def split(x): return x, x\ndef decide(x):\n    status, cost = split(x)\n    if not status:\n        return cost\n    return adjust(cost)\n",
        ),
        (
            "c.js",
            "function split(x) { return [x, x]; }\nfunction decide(x) {\n const [status, cost] = split(x);\n if (!status) { return cost; }\n return adjust(cost);\n}",
        ),
        (
            "c.ts",
            "function split(x: number): [number, number] { return [x, x]; }\nfunction decide(x: number) {\n const [status, cost] = split(x);\n if (status === 13) { return cost; } else { return adjust(cost); }\n}",
        ),
        (
            "c.rs",
            "fn split(x: u8) -> (u8, u8) { (x, x) }\nfn decide(x: u8) -> u8 {\n let (status, cost) = split(x);\n if status == 12 { return cost; }\n adjust(cost)\n}",
        ),
    ] {
        fs::write(root.join(name), text).unwrap();
        let report = scan(root, &format!("{name}#decide"));
        let hit = question(&report);
        assert!(
            hit["summary"].as_str().unwrap().contains("output 1"),
            "{hit}"
        );
        assert!(hit["summary"].as_str().unwrap().contains("output 2"));
        assert!(hit["alternative"].as_str().unwrap().contains("adjust"));
        assert!(!hit["summary"].as_str().unwrap().contains("both"));
    }
}

#[test]
fn a_missing_binding_or_a_branch_only_for_diagnostics_does_not_support_the_claim() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let body = "def split(x): return x,x,x\ndef offer(x):\n    a,b,c = split(x)\n    if c:\n        return a,b\n    return apply(a,b)\n";
    for text in [
        body.replace("if c:", "if x:"),
        body.replace("if c:", "if a == c:"),
        body.replace("if c:", "if c and validate(a):"),
        body.replace("if c:", "a = x\n    if c:"),
        body.replace("if c:", "if check(c):"),
        body.replace("if c:", "if c:\n        b = 2"),
        body.replace("if c:", "if c:\n        x = 2"),
        body.replace("return a,b", "log(c)"),
        body.replace("return a,b", "return apply(a,b)"),
        body.replace("return a,b", "return x"),
        body.replace("return a,b", "return a")
            .replace("apply(a,b)", "apply(b)"),
        body.replace("return apply(a,b)", "b = x\n    return apply(a,b)"),
        body.replace("return apply(a,b)", "return apply(c)"),
        body.replace("return apply(a,b)", "return apply((a for a in x))"),
        body.replace("a,b,c =", "a,b,a ="),
        body.replace("a,b,c =", "a,*b,c ="),
        body.replace("offer(x)", "offer(x,split)"),
        body.replace("split(x)\n", "split(x,x)\n"),
        body.replace("split(x)\n", "split(*x)\n"),
        body.replace("a,b,c =", "a,b,c = local ="),
        body.replace("if c:", "if 'c':"),
        body.replace("def offer", "split = other\ndef offer"),
        body.replace("def offer", "def split(x): return x,x,x\ndef offer"),
        body.replace("def split(x): return x,x,x", "from missing import split"),
        body.replace("def offer", "def broken(\ndef offer"),
    ] {
        fs::write(root.join("a.py"), &text).unwrap();
        assert!(branch(&scan(root, "a.py#offer")).is_none(), "{text}");
    }
}

#[test]
fn cross_file_renames_and_changed_evidence_follow_only_the_exact_producer() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("data.py"), "def unpack(x): return x,x,x\n").unwrap();
    fs::write(root.join("other.py"), "def unpack(x): return x,None,x\n").unwrap();
    let text = "from data import unpack as read\ndef first(x):\n    a,b,c = read(x)\n    if b: return a,c\n    return format_pair(a,c)\n";
    fs::write(root.join("a.py"), text).unwrap();
    let peer = text.replace("first", "second").replace("read", "take");
    let path = root.join("b.py");
    fs::write(&path, &peer).unwrap();
    let anchor = "data.py#unpack";
    let start = scan(root, anchor);
    for selector in ["--path", "--anchor"] {
        let by_file = run(root, &["scan", "--stateless", selector, "data.py"], "");
        assert_eq!(
            question(&by_file)["output_use"],
            question(&start)["output_use"]
        );
        let unrelated = run(root, &["scan", "--stateless", selector, "other.py"], "");
        assert!(branch(&unrelated).is_none());
    }
    assert!(
        question(&start)["summary"]
            .as_str()
            .unwrap()
            .contains("second")
    );
    run(root, &["setup"], "");
    for changed in [
        peer.replace("from data", "from other"),
        peer.replace("if b:", "if c:"),
        peer.replace("if b: return a,c", "if b: log(b)"),
        peer.replace("if b:", "b = x\n    if b:"),
    ] {
        fs::write(&path, changed).unwrap();
        let report = run(root, &["scan", "--anchor", anchor], "");
        assert_eq!(report["findings"], scan(root, anchor)["findings"]);
        let hit = question(&report);
        assert!(
            !hit["summary"].as_str().unwrap().contains("second"),
            "{hit}"
        );
        assert!(
            hit["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .all(|e| e["path"] != "b.py")
        );
    }
    fs::write(&path, &peer).unwrap();
    let restored = run(root, &["scan", "--anchor", anchor], "");
    assert_eq!(start["findings"], restored["findings"]);
}

#[test]
fn measured_alternative_keeps_the_actual_next_reader_with_its_check() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("engine.py"), "def current(x): return x\ndef proposed(x): return x\ndef total(x): return len(x)\ndef order(x): return tuple(x)\n").unwrap();
    let base = "from engine import current, total, order\n\ndef submit(x):\n    result = current(x)\n    return total(result)\n";
    for reader in ["total", "order"] {
        fs::write(
            root.join("api.py"),
            base.replace("total(result)", &format!("{reader}(result)")),
        )
        .unwrap();
        let observation = json!({"snapshot":scan(root,"api.py#submit")["snapshot"],"at":"engine.py#current","via":"api.py:4","calls":3,"alternative":"engine.py#proposed"});
        let measured = run(
            root,
            &["scan", "--stateless", "--observe"],
            &observation.to_string(),
        );
        let q = &measured["investigation"];
        let evidence = q["evidence"].as_array().unwrap();
        assert!(q["check"].as_str().unwrap().contains(reader), "{q}");
        assert!(q["check"].as_str().unwrap().contains("proposed"));
        assert!(q["follow_up"].as_str().unwrap().contains("accept"), "{q}");
        for (role, file, line) in [
            ("reported_call", "api.py", 4),
            ("reported_target", "engine.py", 1),
            ("suggested_alternative", "engine.py", 2),
            ("consumer_call", "api.py", 5),
            (
                "consumer",
                "engine.py",
                if reader == "total" { 3 } else { 4 },
            ),
        ] {
            assert!(
                evidence
                    .iter()
                    .any(|e| e["role"] == role && e["path"] == file && e["line"] == line),
                "{q}"
            );
        }
        assert_eq!(measured["reported"]["calls"], 3);
    }
}

#[test]
fn a_proposal_reopens_the_original_check_only_for_the_compared_bodies() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let source = format!("{PAIR}\ndef unrelated(): return 1\n");
    fs::write(root.join("work.py"), &source).unwrap();
    let compare = |proposal: &str| {
        run(
            root,
            &[
                "what-if",
                "--scan",
                "--stateless",
                "--anchor",
                "work.py#publish",
                "--replace",
                "work.py",
            ],
            proposal,
        )
    };
    for (change, role, name) in [
        (
            source.replace("items, items, mode", "items, items, 0"),
            "changed_producer",
            "divide",
        ),
        (
            source.replace("tag == 71", "tag == 37"),
            "changed_reader",
            "publish",
        ),
        (
            source.replace("left, right = a, b", "left, right = b, a"),
            "changed_reader",
            "preview",
        ),
    ] {
        let r = compare(&change);
        let old = question(&r["before"]);
        assert_eq!(old["summary"], question(&r["after"])["summary"]);
        let warning = &r["challenges"][0];
        assert_eq!(warning["reason"], "result_path_changed", "{warning}");
        assert_eq!(warning["check"], old["check"]);
        assert_eq!(warning["stages"][0]["role"], role);
        assert_eq!(warning["stages"][0]["symbol"], name);
    }
    for change in [
        source.replace("return 1\n", "return 3\n"),
        format!("\n{source}"),
        source.replace('\n', "\r\n"),
    ] {
        let r = compare(&change);
        assert!(r["challenges"].is_null(), "{r}");
    }
    let r = compare(&source.replace("tag == 71", "mode == 71"));
    assert!(branch(&r["after"]).is_none());
    assert_eq!(r["challenges"][0]["check"], question(&r["before"])["check"]);
    assert_eq!(fs::read_to_string(root.join("work.py")).unwrap(), source);
    assert!(!root.join(".weave").exists());
}

#[test]
fn no_reader_is_attached_to_a_different_invocation_or_unresolved_use() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    for ending in [
        "return consume(x)",
        "v = x\n    return consume(v)",
        "v = produce(x)\n    return consume(v)",
        "return consume(v, *x)",
        "return consume(v) if x else v",
        "return missing(v)",
        "return proposed(v)",
    ] {
        let source = format!(
            "def produce(x): return x\ndef proposed(x): return x\ndef consume(x): return x\ndef entry(x):\n    v = produce(x)\n    {ending}\n"
        );
        fs::write(root.join("read.py"), source).unwrap();
        let sample = json!({"snapshot":scan(root,"read.py#entry")["snapshot"],"at":"read.py#produce","via":"read.py:5","calls":1,"alternative":"read.py#proposed"});
        let r = run(
            root,
            &["scan", "--stateless", "--observe"],
            &sample.to_string(),
        );
        assert!(
            !r["investigation"]["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["role"] == "consumer"),
            "{ending}: {r}"
        );
    }
}

#[test]
fn a_helper_edit_can_change_a_result_even_if_all_the_cited_lines_are_unchanged() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let producer = "def split(x): return x, bool(x)\n";
    let read = "from primary import convert\ndef display(x):\n    data, flag = split(x)\n    if flag: return data\n    return convert(data)\n";
    let helper = "def convert(x): return x + 1\ndef spare(): return 2\n";
    let app = format!("{producer}\n{read}");
    fs::write(root.join("app.py"), &app).unwrap();
    fs::write(root.join("primary.py"), helper).unwrap();
    fs::write(root.join("other.py"), helper).unwrap();
    let compare = |name: &str, proposal: &str| {
        run(
            root,
            &[
                "what-if",
                "--scan",
                "--stateless",
                "--anchor",
                "app.py#display",
                "--replace",
                name,
            ],
            proposal,
        )
    };
    let update = helper.replace("x + 1", "x - 1");
    let r = compare("primary.py", &update);
    assert_eq!(question(&r["before"])["id"], question(&r["after"])["id"]);
    let changed = &r["challenges"][0];
    assert_eq!(changed["reason"], "result_consumer_changed", "{r}");
    assert_eq!(changed["stages"][0]["symbol"], "convert");
    assert_eq!(changed["stages"][0]["path"], "primary.py");
    assert_eq!(changed["check"], question(&r["before"])["check"]);
    for (name, replacement) in [
        ("other.py", update),
        ("primary.py", helper.replace("return 2", "return 1")),
        ("primary.py", format!("\n{helper}")),
    ] {
        let r = compare(name, &replacement);
        assert!(r["challenges"].is_null(), "{r}");
    }
    let redirected = compare("app.py", &app.replace("from primary", "from other"));
    assert_eq!(redirected["challenges"][0]["stages"][0]["path"], "other.py");
    let lost = compare("primary.py", &helper.replace("convert(x)", "convert(x,y)"));
    assert_eq!(
        lost["challenges"][0]["reason"],
        "result_consumer_unresolved"
    );
    assert_eq!(lost["challenges"][0]["stages"][0]["path"], "app.py");
    assert_eq!(fs::read_to_string(root.join("primary.py")).unwrap(), helper);
}

#[test]
fn a_discarded_rust_expression_and_shadowed_or_nonlocal_outputs_are_not_returns() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let rust = "fn make(x:i32)->(i32,bool){(x,true)}\nfn read(x:i32)->i32 {\n let (v,m)=make(x);\n if m { v } else { adj(v) }\n}";
    fs::write(p.join("f.rs"), rust).unwrap();
    question(&scan(p, "f.rs#read"));
    for (file,source) in [
        ("f.rs",rust.replace("adj(v) }", "adj(v) };\n x")),
        ("f.js","function make(x){return [x,true]}\nfunction read(x){\n const [v,m]=make(x);\n if (m) {return v; let v = 3;}\n return adj(v);\n}".into()),
        ("f.py","def make(x): return x,True\ndef read(x):\n    global v\n    v,m = make(x)\n    if m: return v\n    return adj(v)\n".into()),
    ] {
        fs::write(p.join(file),source).unwrap();
        assert!(branch(&scan(p,&format!("{file}#read"))).is_none(),"{file}");
    }
}

#[test]
fn a_multiline_consuming_call_keeps_its_actual_line_and_replay_binding() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src = "def make(): return 1,True\ndef adjust(x): return x\ndef read():\n    v,m = make()\n    if m: return v\n    return (\n        adjust(v)\n    )\n";
    fs::write(p.join("a.py"), src).unwrap();
    let result = scan(p, "a.py:7");
    assert_eq!(question(&result)["evidence"][3]["line"], 7);
    let changed = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "a.py#read",
            "--stateless",
            "--replace",
            "a.py",
        ],
        &src.replace("return x", "return x*2"),
    );
    assert_eq!(
        changed["challenges"][0]["reason"],
        "result_consumer_changed"
    );
}

#[test]
fn help_and_optional_checks_explain_the_first_run_without_installation() {
    let tmp = tempdir().unwrap();
    for (args, words) in [
        (
            vec!["--help"],
            vec!["scan --stateless", "batches.py#manifest", "--anchor"],
        ),
        (
            vec!["guide", "checks"],
            vec!["next reader", "--at batches.py:pack", "--batches"],
        ),
    ] {
        let answer = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(tmp.path())
            .env("PATH", "")
            .args(args)
            .output()
            .unwrap();
        assert!(answer.status.success());
        let text = String::from_utf8(answer.stdout).unwrap();
        for word in words {
            assert!(text.contains(word), "{word}");
        }
    }
    assert!(tmp.path().read_dir().unwrap().next().is_none());
}

#[test]
fn proposal_dispatch_stays_within_the_extractors_guard_budget() {
    // A long else-if ladder made existing records for the entire module
    // unresolvable, including operations that did not change.
    let root = tempdir().unwrap();
    fs::write(
        root.path().join("review.rs"),
        include_str!("../src/preview.rs"),
    )
    .unwrap();
    let report = scan(root.path(), "review.rs#compare");
    assert_eq!(report["coverage"]["scope"]["entry"], "syntax");
    assert_eq!(report["coverage"]["scope"]["incomplete"], 0);
}

#[test]
fn a_branch_cutoff_keeps_unrelated_operations_and_clears_after_an_edit() {
    let tmp = tempdir().unwrap();
    let root = tmp.path();
    let mut text = "def split(x): return x,x\ndef first(rows): return sorted(rows)[0]\n".to_owned();
    for i in 0..129 {
        text.push_str(&format!(
            "def read{i}(x):\n    v,flag=split(x)\n    if flag: return v\n    return adapt(v)\n"
        ));
    }
    fs::write(root.join("many.py"), &text).unwrap();
    run(root, &["setup"], "");
    let current = run(root, &["scan", "--anchor", "many.py#first"], "");
    assert_eq!(current["findings"][0]["kind"], "demand");
    assert_eq!(current["coverage"]["scope"]["entry"], "syntax");
    assert_eq!(current["status"], "partial");
    assert!(
        current["coverage"]["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r == "result branch comparison limit")
    );
    question(&scan(root, "many.py#read0"));
    let beyond = scan(root, "many.py#read128");
    assert!(branch(&beyond).is_none());
    assert_eq!(beyond["status"], "partial");
    fs::write(root.join("many.py"), text.replacen("if flag:", "if x:", 1)).unwrap();
    let refreshed = run(root, &["scan", "--anchor", "many.py#read128"], "");
    question(&refreshed);
    assert_eq!(refreshed["status"], "found");
    assert_eq!(
        refreshed["findings"],
        scan(root, "many.py#read128")["findings"]
    );
}

#[test]
fn identical_readers_share_one_slot_and_do_not_displace_a_different_check() {
    let root = tempdir().unwrap();
    let p = root.path();
    fs::write(p.join("quotes.py"),"def charge(x, priority):\n    if x <= 0: raise ValueError()\n    return x+2 if priority else x\ndef estimate(x): return charge(x,False)\ndef book(x,verified):\n    if not verified: raise PermissionError()\n    return charge(x,True)\n").unwrap();
    fs::write(
        p.join("data.py"),
        "def get(x): return x, bool(x)\ndef alternative(x): return []\n",
    )
    .unwrap();
    for i in 0..7 {
        fs::write(p.join(format!("part{i}.py")),format!("from data import get, alternative\ndef view{i}(x):\n    rows, ready = get(x)\n    if ready: return rows\n    return alternative(rows)\n")).unwrap();
    }
    let report = run(p, &["scan", "--stateless"], "");
    let hits = report["findings"].as_array().unwrap();
    assert_eq!(hits[0]["kind"], "reuse");
    assert_eq!(
        hits.iter().filter(|h| h["kind"] == "result_branch").count(),
        1
    );
    for i in 0..7 {
        let selected = scan(p, &format!("part{i}.py#view{i}"));
        assert!(
            question(&selected)["summary"]
                .as_str()
                .unwrap()
                .contains(&format!("view{i}"))
        );
    }
    // A later, different use is more informative than seven copies.
    fs::write(p.join("z.py"),"from data import get\ndef export(x):\n    rows, ready = get(x)\n    if ready: return send(rows)\n    return queue(rows)\n").unwrap();
    let selected = scan(p, "part0.py#view0");
    assert!(
        question(&selected)["summary"]
            .as_str()
            .unwrap()
            .contains("export")
    );
    let mixed = run(p, &["scan", "--stateless"], "");
    assert_eq!(mixed["findings"][0]["kind"], "result_branch");
    assert!(
        question(&mixed)["summary"]
            .as_str()
            .unwrap()
            .contains("export")
    );
}

#[test]
fn different_gates_or_producers_keep_their_own_comparisons() {
    let root = tempdir().unwrap();
    let p = root.path();
    let src = "def get(x): return x, x, x\ndef first(x):\n    a,b,c = get(x)\n    if b: return a\n    return encode(a)\ndef second(x):\n    a,b,c = get(x)\n    if c: return a\n    return encode(a)\n";
    fs::write(p.join("a.py"), src).unwrap();
    fs::write(p.join("b.py"), src).unwrap();
    let report = run(p, &["scan", "--stateless", "--limit", "5"], "");
    let hits = report["findings"].as_array().unwrap();
    assert_eq!(
        hits.iter().filter(|f| f["kind"] == "result_branch").count(),
        4
    );
}
