//! A compelling local fix need not be the only experiment. Check the
//! actual uses rather than relying on a particular prompt or metric.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(p: &Path, args: &[&str], input: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env("PATH", "")
        .args(args)
        .arg("--json")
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
        "{args:?} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn scan(p: &Path, key: &str) -> Value {
    run(p, &["scan", "--anchor", key], "")
}
fn role(v: &Value, key: &str) -> Option<u64> {
    v["investigation"]["evidence"]
        .as_array()?
        .iter()
        .find(|e| e["role"] == key)?["line"]
        .as_u64()
}

#[test]
fn a_computed_choice_that_stops_at_a_parameter_can_expose_another_design() {
    let d = tempdir().unwrap();
    let p = d.path();
    for (file, source, used) in [
        (
            "queue.py",
            "def allowance(n):\n    if n < 0: raise ValueError()\n    return n // 2\ndef offer(n, portion): return [n]\ndef release(n):\n    amount = allowance(n)\n    return offer(n, amount)\n",
            "[n][:portion]",
        ),
        (
            "queue.ts",
            "function allowance(n:number){return n/2;}\nfunction offer(n:number, portion:number){return [n];}\nexport function release(n:number){\n    const amount = allowance(n);\n    return offer(n, amount);\n}\n",
            "[n].slice(0,portion)",
        ),
        (
            "queue.rs",
            "fn allowance(n:i32)->Result<i32,()>{Ok(n/2)}\nfn offer(n:i32, portion:i32)->Result<(),()>{flush([n])}\nfn release(n:i32)->Result<(),()>{\n    let amount = allowance(n)?;\n    offer(n, amount)?;\n    Ok(())\n}\n",
            "[n+portion]",
        ),
    ] {
        let folder = p.join(file.replace('.', "_"));
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join(file), source).unwrap();
        let key = format!("{file}#release");
        let selected = scan(&folder, &key);
        let q = &selected["investigation"];
        assert!(
            role(&selected, "unread_parameter").is_some(),
            "{file} {selected}"
        );
        for term in ["portion", "offer", "allowance"] {
            assert!(q["check"].as_str().unwrap().contains(term), "{q}");
        }
        assert!(q["follow_up"].as_str().unwrap().contains("error"));
        for r in [
            run(&folder, &["scan", "--stateless"], ""),
            run(&folder, &["scan", "--path", file], ""),
            scan(&folder, &format!("{file}#offer")),
            scan(
                &folder,
                &format!("{file}:{}", role(&selected, "choice_call").unwrap()),
            ),
        ] {
            assert_eq!(r["investigation"]["evidence"], q["evidence"], "{r}");
        }
        run(&folder, &["setup"], "");
        assert_eq!(scan(&folder, &key)["investigation"], *q);
        let implemented = source.replace("[n]", used);
        let review = run(
            &folder,
            &["what-if", "--scan", "--anchor", &key, "--replace", file],
            &implemented,
        );
        assert!(role(&review["after"], "unread_parameter").is_none());
        assert!(review.get("replay_experiment").is_some());
        fs::write(folder.join(file), implemented).unwrap();
        assert!(role(&scan(&folder, &key), "unread_parameter").is_none());
        fs::write(folder.join(file), source).unwrap();
        assert_eq!(scan(&folder, &key)["investigation"], *q);
    }
}

#[test]
fn a_possible_parameter_read_or_a_different_binding_withholds_the_lead() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let code = "def select(n): return n // 2\ndef emit(n, capacity): return emit_raw(n)\ndef submit(n):\n    count = select(n)\n    return emit(n, count)\n";
    for changed in [
        code.replace("emit_raw(n)", "emit_raw(n, capacity)"),
        code.replace("emit_raw(n)", "emit_raw(locals())"),
        code.replace("emit_raw(n)", "eval(n)"),
        code.replace(
            "    return emit(n, count)",
            "    count = 10\n    return emit(n, count)",
        ),
        code.replace("emit(n, count)", "emit(count, n)"),
        code.replace("emit(n, count)", "emit(n, *count)"),
        code.replace(
            "    return emit(n, count)",
            "    if n:\n        return emit(n, count)",
        ),
        code.replace("def submit(n)", "def submit(n, emit)"),
        code.replace(
            "def emit(n, capacity)",
            "def emit(n, capacity):return capacity\ndef emit(n, capacity)",
        ),
    ] {
        fs::write(p.join("job.py"), &changed).unwrap();
        assert!(
            role(&scan(p, "job.py#submit"), "unread_parameter").is_none(),
            "{changed}"
        );
    }
    fs::write(
        p.join("job.py"),
        code.replace("    count =", "    log(n)\n    count ="),
    )
    .unwrap();
    assert_eq!(role(&scan(p, "job.py:3"), "unread_parameter"), Some(2));
    assert!(role(&scan(p, "job.py:4"), "unread_parameter").is_none());
    assert_eq!(role(&scan(p, "job.py#submit"), "unread_parameter"), Some(2));
    let selected = scan(p, "job.py#submit");
    for (name, line) in [("select", 5), ("emit", 6)] {
        for calls in [0, 4] {
            let report = run(
                p,
                &["scan", "--observe"],
                &json!({
                    "snapshot":selected["snapshot"],"at":format!("job.py#{name}"),
                    "via":format!("job.py:{line}"),"calls":calls
                })
                .to_string(),
            );
            assert_eq!(report["reported"]["calls"], calls);
            assert_eq!(
                report["investigation"]["check"]
                    .as_str()
                    .unwrap()
                    .contains("capacity"),
                calls != 0
            );
        }
    }
}

#[test]
fn a_fallible_boundary_can_cross_modules_without_assuming_the_argument_is_disposable() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("main.rs"),"mod ticket;\nmod stage;\nfn submit(batch:u32)->Result<(),()>{\n    let limit=ticket::reserve(batch)?;\n    let count=inspect(batch)?;\n    stage::prepare(count,limit)?;\n    Ok(())\n}\nfn inspect(n:u32)->Result<u32,()>{Ok(n+1)}\n").unwrap();
    fs::write(
        p.join("ticket.rs"),
        "pub fn reserve(n:u32)->Result<u32,()>{if n>100 {return Err(())} Ok(n/2)}\n",
    )
    .unwrap();
    fs::write(
        p.join("stage.rs"),
        "pub fn prepare(n:u32, slots:u32)->Result<(),()>{work(n)}\n",
    )
    .unwrap();
    let broad = run(p, &["scan", "--stateless"], "");
    let selected = scan(p, "main.rs#submit");
    assert_eq!(selected["investigation"], broad["investigation"]);
    assert_eq!(role(&broad, "unread_parameter"), Some(1), "{broad}");
    let output = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "main.rs#submit",
            "--replace",
            "ticket.rs",
        ],
        "pub fn reserve(n:u32)->Result<u32,()>{Ok(n/2)}\n",
    );
    assert_eq!(role(&output["after"], "unread_parameter"), Some(1));
    assert!(output.get("replay_experiment").is_some());
    fs::write(
        p.join("stage.rs"),
        "pub fn prepare(n:u32, slots:u32)->Result<(),()>{work(n.min(slots))}\n",
    )
    .unwrap();
    assert!(role(&scan(p, "main.rs#submit"), "unread_parameter").is_none());
}

#[test]
fn a_validation_before_an_exit_does_not_open_a_later_path() {
    let d = tempdir().unwrap();
    let p = d.path();
    for (file, source) in [
        (
            "bill.py",
            "def build(row, final):\n    if final:\n        row.validate()\n        return row\n    if row.expired: raise LookupError()\n    return row\ndef invoice(row): return build(row, True).total\n",
        ),
        (
            "bill.ts",
            "function build(x:Row,final:boolean){\n    if(final){\n        audit(x);\n        return x;\n    }\n    if(x.expired) reject();\n    return x;\n}\nfunction invoice(x:Row){return build(x,true).total;}\n",
        ),
        (
            "bill.rs",
            "fn build(x:Row,last:bool)->Row {\n    if last {\n        audit();\n        return x;\n    }\n    if x.expired { reject(); }\n    x\n}\nfn invoice(x:Row)->i32 {build(x,true).total}\n",
        ),
    ] {
        fs::write(p.join(file), source).unwrap();
        let key = format!("{file}#invoice");
        let r = scan(p, &key);
        assert_eq!(role(&r, "producer_condition"), Some(2), "{r}");
        assert_eq!(role(&r, "next_condition"), None, "{r}");
        fs::write(
            p.join(file),
            source
                .replace("return row\n    if", "row.audit()\n    if")
                .replace("return x;", "audit(x);"),
        )
        .unwrap();
        assert!(role(&scan(p, &key), "next_condition").is_some(), "{file}");
    }
}

#[test]
fn a_measured_nested_arm_never_sends_the_reader_into_its_sibling() {
    let d = tempdir().unwrap();
    let p = d.path();
    for (file, source, next) in [
        (
            "ledger.py",
            "def price(n, bulk):\n    if bulk:\n        if n < 0: return 0\n    else:\n        if n > 0: return n\n    if n == 0: return 0\n    return n * 2\n",
            6,
        ),
        (
            "ledger.ts",
            "function price(n:number, bulk:boolean){\n    if(bulk){\n        if(n<0) return 0;\n    } else {\n        if(n>0) return n;\n    }\n    if(n===0) return 0;\n    return n*2;\n}\n",
            7,
        ),
        (
            "ledger.rs",
            "fn price(n:i32, bulk:bool)->i32 {\n    if bulk {\n        if n<0 {return 0;}\n    } else {\n        if n>0 {return n;}\n    }\n    if n==0 {return 0;}\n    n*2\n}\n",
            7,
        ),
    ] {
        fs::write(p.join(file), source).unwrap();
        let at = format!("{file}#price");
        let snap = scan(p, &at);
        for (yes, no, want) in [(1, 0, None), (0, 1, Some(next))] {
            let sample = json!({"snapshot":snap["snapshot"],"at":at,"calls":1,
                "branch":{"line":3,"yes":yes,"no":no}});
            let r = run(p, &["scan", "--observe"], &sample.to_string());
            assert_eq!(role(&r, "reported_condition"), Some(3), "{r}");
            assert_eq!(role(&r, "next_condition"), want, "{file} {r}");
        }
    }
}

const CHECK: &str = "def prepare(row, strict):\n    if strict:\n        if not row.valid: raise ValueError()\n    if row.deleted: raise LookupError()\n    return row\ndef preview(row):\n    return prepare(row, False).total\n";

#[test]
fn imports_can_rebind_a_parameter_before_a_condition() {
    let d = tempdir().unwrap();
    let p = d.path();
    for binding in [
        "from policy import forced as strict",
        "from policy import strict",
        "import settings as strict",
        "import strict.flag",
        "strict = True",
    ] {
        fs::write(
            p.join("bill.py"),
            CHECK.replace("    if strict:", &format!("    {binding}\n    if strict:")),
        )
        .unwrap();
        let r = scan(p, "bill.py#preview");
        assert_eq!(role(&r, "next_condition"), Some(4), "{binding} {r}");
        let data = json!({"snapshot":r["snapshot"],"at":"bill.py#prepare","via":"bill.py:8",
            "calls":1,"branch":{"line":3,"yes":1,"no":0}});
        let seen = run(p, &["scan", "--observe"], &data.to_string());
        assert_eq!(role(&seen, "next_condition"), Some(4), "{seen}");
        assert!(
            !seen["investigation"]["follow_up"]
                .as_str()
                .unwrap()
                .contains("disagree")
        );
    }
    fs::write(
        p.join("bill.py"),
        CHECK.replace(
            "    if strict:",
            "    from strict import other\n    if strict:",
        ),
    )
    .unwrap();
    assert_eq!(role(&scan(p, "bill.py#preview"), "next_condition"), Some(5));
}

#[test]
fn flipping_a_guard_or_the_callers_literal_changes_the_experiment() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("bill.py"), CHECK).unwrap();
    for (code, changed) in [
        (format!("\n{CHECK}"), false),
        (format!("{CHECK}\ndef unrelated():return 2\n"), false),
        (CHECK.replace("if strict:", "if not strict:"), true),
        (CHECK.replace("False", "True"), true),
        (
            CHECK
                .replace("if strict:", "if not strict:")
                .replace("False", "True"),
            true,
        ),
    ] {
        let r = run(
            p,
            &[
                "what-if",
                "--scan",
                "--anchor",
                "bill.py#preview",
                "--replace",
                "bill.py",
            ],
            &code,
        );
        assert_eq!(role(&r["before"], "next_condition"), Some(4));
        assert_eq!(
            r["before"]["investigation"]["check"],
            r["after"]["investigation"]["check"]
        );
        assert_eq!(r.get("replay_experiment").is_some(), changed, "{code}");
    }
}

const BRANCH: &str = "def arrange(data):\n    return sorted(data)\ndef inspect(rows):\n    for item in rows:\n        verify(item)\ndef publish(rows):\n    return [v for v in rows]\ndef run(data):\n    ready = arrange(data)\n    inspect(ready)\n    return publish(ready)\n";

#[test]
fn a_result_feeds_two_readers_before_and_after_setup_and_in_a_trial() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("dispatch.py"), BRANCH).unwrap();
    let before = scan(p, "dispatch.py#run");
    for q in [
        before.clone(),
        scan(p, "dispatch.py#arrange"),
        scan(p, "dispatch.py:9"),
        scan(p, "dispatch.py:10-11"),
        scan(p, "dispatch.py#publish"),
        run(p, &["scan", "--path", "dispatch.py", "--stateless"], ""),
    ] {
        assert_eq!(role(&q, "result_call"), Some(9), "{q}");
        assert_eq!(role(&q, "reader_call"), Some(10));
        assert_eq!(role(&q, "other_reader_call"), Some(11));
        assert_eq!(role(&q, "other_reader"), Some(6));
        assert!(
            q["investigation"]["check"]
                .as_str()
                .unwrap()
                .contains("publish")
        );
    }
    let via = json!({"snapshot":before["snapshot"],"via":"dispatch.py:9","at":"dispatch.py#arrange","calls":4});
    let sample = run(p, &["scan", "--observe", "--stateless"], &via.to_string());
    assert_eq!(sample["reported"]["calls"], 4);
    assert_eq!(role(&sample, "reported_call"), Some(9));
    assert_eq!(role(&sample, "other_reader_call"), Some(11));
    for (field, detail) in [
        ("serial", json!({"total_us": 900, "part_us": 12})),
        ("work", json!({"made":350,"used":4})),
    ] {
        let mut input = via.clone();
        input[field] = detail;
        let q = run(p, &["scan", "--observe", "--stateless"], &input.to_string());
        assert_eq!(role(&q, "other_reader_call"), Some(11), "{field} {q}");
        assert_eq!(role(&q, "reported_call"), Some(9));
        assert_eq!(role(&q, "reported_target"), Some(1));
        if field == "work" {
            assert_eq!(q["reported"]["work"], input["work"]);
        } else {
            assert_eq!(q["findings"][0]["time_bound"]["floor_us"], 888);
        }
    }
    let miss = run(
        p,
        &["scan", "--observe", "--stateless"],
        &via.to_string().replace("\"calls\":4", "\"calls\":0"),
    );
    assert!(role(&miss, "other_reader_call").is_none());
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], "");
    assert_eq!(
        scan(p, "dispatch.py#run")["investigation"],
        before["investigation"]
    );
    let changed = BRANCH.replace("return publish(ready)", "return publish(data)");
    let pair = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "dispatch.py#run",
            "--replace",
            "dispatch.py",
        ],
        &changed,
    );
    assert!(role(&pair["after"], "other_reader_call").is_none());
    assert!(pair["replay_experiment"]["next"].is_string());
    assert_eq!(fs::read_to_string(p.join("dispatch.py")).unwrap(), BRANCH);
    fs::write(p.join("dispatch.py"), changed).unwrap();
    assert!(role(&scan(p, "dispatch.py#run"), "other_reader_call").is_none());
}

#[test]
fn a_selection_and_a_chain_are_about_actual_bindings_in_each_language() {
    for (file, body) in [
        (
            "pipe.rs",
            "fn a(n:u32)->u32{n}\nfn b(n:u32)->u32{n+1}\nfn c(n:u32)->u32{n}\nfn d(n:u32)->u32{\n let x = a(n);\n let y = b(x);\n c(y)\n}\n",
        ),
        (
            "pipe.ts",
            "function a(n:number){return n}\nfunction b(n:number){return n+1}\nfunction c(n:number){return n}\nfunction d(n:number){\n const x = a(n);\n const y = b(x);\n return c(y);\n}\n",
        ),
        (
            "pipe.py",
            "def a(n): return n\ndef b(n): return n+1\ndef c(n): return n\ndef d(n):\n x = a(n)\n y = b(x)\n return c(y)\n",
        ),
    ] {
        let dir = tempdir().unwrap();
        let p = dir.path();
        fs::write(p.join(file), body).unwrap();
        let v = scan(p, &format!("{file}#d"));
        assert_eq!(role(&v, "consumer_call"), Some(7), "{file} {v}");
        assert_eq!(role(&v, "input_call"), Some(5));
        assert_eq!(role(&v, "producer_call"), Some(6));
        assert!(
            v["investigation"]["check"]
                .as_str()
                .unwrap()
                .contains("together")
        );
        assert!(v["investigation"]["evidence"].as_array().unwrap().len() <= 8);
        let disconnected = body.replace("b(x)", "b(n)");
        fs::write(p.join(file), disconnected).unwrap();
        assert!(role(&scan(p, &format!("{file}#d")), "input_call").is_none());
    }
}

#[test]
fn rebinding_disjoint_branches_and_wrong_selectors_do_not_create_a_joint_design() {
    let d = tempdir().unwrap();
    let p = d.path();
    let file = p.join("dispatch.py");
    for code in [
        BRANCH.replace(
            "    return publish(ready)",
            "    ready = data\n    return publish(ready)",
        ),
        BRANCH.replace("def run(data)", "def run(data, inspect)"),
        BRANCH.replace("    inspect(ready)", "    if data:\n        inspect(ready)"),
        BRANCH.replace("ready = arrange", "box.ready = arrange"),
        BRANCH.replace("inspect(ready)", "inspect(data)"),
        BRANCH.replace("return publish(ready)", "return publish(ready[1:])"),
        format!("{BRANCH}\ndef inspect(rows): return rows\n"),
    ] {
        fs::write(&file, &code).unwrap();
        assert!(
            role(&scan(p, "dispatch.py#run"), "other_reader_call").is_none(),
            "{code}"
        );
    }
    fs::write(&file, BRANCH).unwrap();
    for key in [
        "dispatch.py#wrong",
        "dispatch.py:2-6",
        "dispatch.py:5",
        "dispatch.py:90",
    ] {
        assert!(role(&scan(p, key), "other_reader_call").is_none(), "{key}");
    }
}

#[test]
fn a_single_reader_can_itself_impose_two_demands_across_a_module_boundary() {
    let d = tempdir().unwrap();
    let p = d.path();
    let entry = "import { route } from './reader';\nfunction prepare(xs:number[]){ return xs.slice(); }\nexport function run(xs:number[]){\n  const batch=prepare(xs);\n  return route(batch);\n}\n";
    let read = "function inspect(xs:number[]){return xs[0]}\nfunction finish(xs:number[]){return xs.length}\nexport function route(data:number[]){\n  inspect(data);\n  return finish(data);\n}\n";
    fs::write(p.join("main.ts"), entry).unwrap();
    fs::write(p.join("reader.ts"), read).unwrap();
    let direct = scan(p, "main.ts#run");
    for q in [
        &direct,
        &scan(p, "main.ts:4"),
        &scan(p, "main.ts#prepare"),
        &scan(p, "reader.ts#route"),
    ] {
        assert_eq!(role(q, "result_call"), Some(4), "{q}");
        assert_eq!(role(q, "via_reader"), Some(5));
        assert_eq!(role(q, "reader_call"), Some(4));
        assert_eq!(role(q, "other_reader_call"), Some(5));
        assert_eq!(q["investigation"]["evidence"].as_array().unwrap().len(), 8);
    }
    let m =
        json!({"snapshot":direct["snapshot"],"via":"main.ts:4","at":"main.ts#prepare","calls":25});
    let query = run(p, &["scan", "--stateless", "--observe"], &m.to_string());
    assert_eq!(role(&query, "via_reader"), Some(5));
    assert_eq!(role(&query, "reported_call"), Some(4));
    assert_eq!(role(&query, "reported_target"), Some(2));
    let after = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "main.ts#run",
            "--replace",
            "reader.ts",
        ],
        &read.replace("xs[0]", "xs[1]"),
    );
    assert_eq!(after["replay_experiment"]["reason"], "shared_path_changed");
    for bad in [
        read.replace("  inspect(data);", "  if (data.length) inspect(data);"),
        read.replace("return finish(data);", "data=[];\n return finish(data);"),
        read.replace("return finish(data);", "return finish([]);"),
        read.replace("return finish(data);", "return finish(data.slice());"),
        read.replace("function finish", "function elsewhere"),
    ] {
        fs::write(p.join("reader.ts"), bad).unwrap();
        assert!(role(&scan(p, "main.ts#run"), "via_reader").is_none());
    }
}

#[test]
fn a_matching_note_cannot_replace_the_live_question_about_a_cited_operation() {
    let d = tempdir().unwrap();
    let p = d.path();
    let input = "def pull(s): return list(s)\ndef visit(items): return len(items)\ndef run(x):\n    v=pull(x)\n    return visit(v)\n";
    fs::write(p.join("main.py"), input).unwrap();
    fs::write(p.join("proof.txt"), "late failure\n").unwrap();
    let active = || scan(p, "main.py#run");
    let baseline = active();
    assert_eq!(role(&baseline, "consumer_call"), Some(5));
    let snap = run(p, &["setup"], "")["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    let note = run(
        p,
        &[
            "remember",
            "preserve order",
            "--at",
            "main.py#run",
            "--test",
            "proof.txt:1",
        ],
        "",
    );
    let id = note["id"].as_str().unwrap();
    for state in ["", "--passed", "--failed"] {
        if !state.is_empty() {
            run(
                p,
                &[
                    "recheck",
                    id,
                    "--snapshot",
                    &snap,
                    state,
                    "measured separately",
                ],
                "",
            );
        }
        let v = active();
        assert_eq!(
            v["investigation"], baseline["investigation"],
            "before {state}"
        );
        assert_eq!(v["findings"][0]["connections"][0]["record_id"], id);
    }
    fs::write(
        p.join("main.py"),
        input.replace("return visit(v)", "return visit(x)"),
    )
    .unwrap();
    let current = active();
    assert_eq!(
        current["findings"][0]["connections"][0]["standing"],
        "recheck"
    );
    assert!(role(&current, "consumer_call").is_none());
    assert_eq!(
        current["investigation"],
        run(p, &["scan", "--stateless", "--anchor", "main.py#run"], "")["investigation"]
    );
}

#[test]
fn an_independent_route_competes_with_local_growth_but_never_proves_equivalence() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let code = "def merge(xs, saved):\n    for x in xs:\n        if x not in saved:\n            saved.append(x)\n    return saved\ndef read(data):\n    return len(data)\ndef count(xs, saved):\n    rows = merge(xs, saved)\n    return read(rows)\ndef prepared(xs):\n    return read(xs)\n";
    fs::write(p.join("lib.py"), code).unwrap();
    let scan1 = || scan(p, "lib.py#merge");
    let r = scan1();
    assert_eq!(r["findings"][0]["kind"], "growth", "{r}");
    assert_eq!(role(&r, "direct_call"), Some(12), "{r}");
    assert_eq!(role(&r, "consumer_call"), Some(10));
    assert_eq!(role(&r, "producer_call"), Some(9));
    assert!(
        r["investigation"]["follow_up"]
            .as_str()
            .unwrap()
            .contains("effects")
    );
    assert!(role(&scan(p, "lib.py:4"), "direct_call").is_none());
    let measured = json!({"snapshot":r["snapshot"],"calls":3,"at":"lib.py#merge","via":"lib.py:9"});
    let m = run(
        p,
        &["scan", "--stateless", "--observe"],
        &measured.to_string(),
    );
    assert_eq!(role(&m, "direct_call"), Some(12));
    assert_eq!(role(&m, "reported_call"), Some(9));
    for misleading in [
        code.replace("def prepared(xs)", "def prepared(xs,read)"),
        code.replace("return read(xs)", "return read(merge(xs, []))"),
        code.replace("return read(xs)", "return other(xs)"),
        code.replace("return read(xs)", "return read(xs[:1])"),
    ] {
        fs::write(p.join("lib.py"), misleading).unwrap();
        let next = scan1();
        assert_eq!(next["findings"][0]["kind"], "growth");
        assert!(role(&next, "direct_call").is_none());
    }
}
