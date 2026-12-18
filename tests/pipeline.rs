//! Follow a decision across scans without task wording or application names.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(p: &Path, args: &[&str], body: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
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
        .write_all(body.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

const SRC: &str = r#"
void Jobs::prioritize() {
    std::stable_sort(tasks.begin(), tasks.end());
}
void Jobs::prepare() {
    prioritize();
}
void Jobs::deliver() {
    prepare();
    std::vector<Event> all;
    for (const auto& job : tasks) {
        all.push_back(job);
    }
    for (const auto& notice : changes) {
        all.push_back(notice);
    }
    std::stable_sort(all.begin(), all.end());
    send(all);
}
"#;

fn scan(p: &Path, key: &str) -> Value {
    run(p, &["scan", "--anchor", key], "")
}
fn lead(r: &Value) -> bool {
    r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["kind"] == "ordering")
}
fn edge<'a>(r: &'a Value, key: &str) -> &'a Value {
    r["follow"]
        .as_array()
        .unwrap_or_else(|| panic!("{r}"))
        .iter()
        .find(|e| e["anchor"] == key)
        .unwrap_or_else(|| panic!("missing {key} in {r}"))
}
#[test]
fn follow_the_producer_and_return_to_its_consumer_without_a_prompt() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(p.join("jobs.cpp"), SRC).unwrap();
    let whole = run(p, &["scan", "--metric", "time"], "");
    assert!(lead(&whole), "{whole}");
    let first = scan(p, "jobs.cpp#Jobs::deliver");
    assert!(lead(&first), "{first}");
    let f = &first["findings"][0];
    assert_eq!(f["standing"], "question");
    assert!(f["objection"].as_str().unwrap().contains("order"));
    assert!(f["alternative"].as_str().unwrap().contains("merge"));
    let ev = f["evidence"].as_array().unwrap();
    assert!(ev.len() <= 8);
    for role in [
        "producer_order",
        "projection",
        "second_input",
        "ordering",
        "via_call",
    ] {
        assert!(ev.iter().any(|e| e["role"] == role), "{f}");
    }
    let step = edge(&first, "jobs.cpp#Jobs::prepare");
    let second = scan(p, step["anchor"].as_str().unwrap());
    edge(&second, "jobs.cpp#Jobs::prioritize");
    edge(&second, "jobs.cpp#Jobs::deliver");
    let last = scan(p, "jobs.cpp#Jobs::prioritize");
    edge(&last, "jobs.cpp#Jobs::prepare");
    let sort = SRC
        .lines()
        .position(|line| line.contains("stable_sort(all"))
        .unwrap()
        + 1;
    assert!(lead(&scan(p, &format!("jobs.cpp:{sort}"))));
    assert!(!lead(&scan(p, &format!("jobs.cpp:{}", sort + 1))));
    run(p, &["setup"], "");
    assert_eq!(first["follow"], scan(p, "jobs.cpp#Jobs::deliver")["follow"]);
    let proposal = SRC.replace("std::stable_sort(all.begin(), all.end());", "output(all);");
    let diff = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "jobs.cpp#Jobs::deliver",
            "--replace",
            "jobs.cpp",
        ],
        &proposal,
    );
    assert!(lead(&diff["before"]));
    assert!(!lead(&diff["after"]));
    assert!(lead(&scan(p, "jobs.cpp#Jobs::deliver")));
}

#[test]
fn ordering_is_a_question_only_for_connected_inputs() {
    let t = tempdir().unwrap();
    let p = t.path();
    for bad in [
        SRC.replace("tasks.end()", "unrelated.end()"),
        SRC.replace("job : tasks", "job : other"),
        SRC.replace("all.push_back(job)", "all.push_back(config)"),
        SRC.replace("Jobs::prioritize", "Elsewhere::prioritize"),
        SRC.replace("    prepare();", "    service.prepare();"),
        SRC.replace("    prepare();", "    auto later = [&]{prepare();};"),
        SRC.replace("    prepare();", "    auto prepare = external; prepare();"),
        SRC.replace("    prepare();", "    prepare(2);"),
        SRC.replace("    prepare();", "    /* prepare(); */"),
        SRC.replace("    prepare();", "    tasks.clear();")
            .replace("    send(all);", "    send(all); prepare();"),
        SRC.replace(
            "std::stable_sort(tasks",
            "std::vector<Job> tasks; std::stable_sort(tasks",
        ),
        SRC.replace("    prepare();", "    prepare(); tasks.clear();"),
        format!("{SRC}\nvoid Jobs::prepare(int flag){{}}"),
    ] {
        fs::write(p.join("jobs.cpp"), &bad).unwrap();
        assert!(!lead(&scan(p, "jobs.cpp#Jobs::deliver")), "{bad}");
    }
}
#[test]
fn intact_functions_survive_recovery_but_damaged_functions_do_not_supply_facts() {
    let t = tempdir().unwrap();
    let p = t.path();
    let damaged =
        "void bad() {\n#if ENABLE\n if (available) apply(); else\n#endif\n { other(); }\n}\n";
    fs::write(p.join("jobs.cpp"), format!("{damaged}{SRC}")).unwrap();
    assert!(lead(&scan(p, "jobs.cpp#Jobs::deliver")));
    fs::write(
        p.join("jobs.cpp"),
        SRC.replace("prioritize();", "prioritize( ;"),
    )
    .unwrap();
    assert!(!lead(&scan(p, "jobs.cpp#Jobs::deliver")));
}
#[test]
fn follow_a_real_binding_even_if_no_transformation_matches() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(
        p.join("view.py"),
        "from data import read_value\ndef show(record):\n    return read_value(record)\n",
    )
    .unwrap();
    fs::write(
        p.join("data.py"),
        "def read_value(record): return record.payload\n",
    )
    .unwrap();
    let a = scan(p, "view.py#show");
    let b = scan(
        p,
        edge(&a, "data.py#read_value")["anchor"].as_str().unwrap(),
    );
    edge(&b, "view.py#show");
    fs::write(
        p.join("view.py"),
        "from foreign import read_value\ndef show(record):\n    return read_value(record)\n",
    )
    .unwrap();
    assert!(
        !scan(p, "view.py#show")["follow"]
            .to_string()
            .contains("data.py")
    );
}

#[test]
fn sorting_only_when_out_of_order_is_not_repeated_work() {
    let t = tempdir().unwrap();
    fs::write(t.path().join("conditional.cpp"),"void order(){\n if(!std::is_sorted(data.begin(),data.end())){\n for(const auto& x:data) tmp.push_back(x);\n std::sort(tmp.begin(),tmp.end());\n }\n}\n").unwrap();
    assert!(!lead(&run(t.path(), &["scan"], "")));
}

#[test]
fn follow_and_recheck_a_named_cpp_method_after_its_pattern_disappears() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(p.join("jobs.cpp"), SRC).unwrap();
    fs::write(p.join("rules.md"), "Keep every tie stable.\n").unwrap();
    run(p, &["setup"], "");
    run(
        p,
        &[
            "remember",
            "preserve chronological events",
            "--at",
            "jobs.cpp#Jobs::deliver",
            "--must-hold",
            "stable ties",
            "--intent-at",
            "rules.md:1",
            "--blocker",
            "ordering across inputs",
            "--check",
            "compare complete streams",
        ],
        "",
    );
    let r = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "jobs.cpp#Jobs::deliver",
            "--replace",
            "jobs.cpp",
        ],
        &SRC.replace(
            "std::stable_sort(all.begin(), all.end());",
            "stream_in_order();",
        ),
    );
    assert!(lead(&r["before"]));
    assert!(!lead(&r["after"]));
    let current = &r["after"]["findings"][0]["connections"][0];
    assert_eq!(current["standing"], "recheck", "{r}");
    assert_eq!(current["foundations"]["intent"]["state"], "unchanged");
    edge(&r["after"], "rules.md:1");
    assert_eq!(
        scan(p, "jobs.cpp#Jobs::deliver")["findings"][0]["connections"][0]["standing"],
        "reported"
    );
}
#[test]
fn a_project_with_no_known_shortcut_still_exposes_a_shared_boundary() {
    let t = tempdir().unwrap();
    let p = t.path();
    let src = "void Engine::present(int x) { output(x); }\nvoid Engine::first(int a) {present(a);}\nvoid Engine::second(int b) {present(b);}\n";
    fs::write(p.join("worker.cpp"), src).unwrap();
    let r = run(p, &["scan", "--path", "worker.cpp"], "");
    let next = edge(&r, "worker.cpp#Engine::present");
    assert_eq!(next["relation"], "shared_callee");
    let inspect = scan(p, next["anchor"].as_str().unwrap());
    edge(&inspect, "worker.cpp#Engine::first");
    edge(&inspect, "worker.cpp#Engine::second");
    fs::write(
        p.join("worker.cpp"),
        src.replace("present(a)", "foreign.present(a)"),
    )
    .unwrap();
    assert!(
        !run(p, &["scan", "--path", "worker.cpp"], "")["follow"]
            .to_string()
            .contains("shared_callee")
    );
}

#[test]
fn scope_distinguishes_an_intact_entry_from_gaps_elsewhere_without_leaking_exclusions() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("a.py"), "def choose(x): return x\n").unwrap();
    fs::write(p.join("bad.py"), "def bad(\n").unwrap();
    fs::write(p.join("foreign.moss"), "rule apply()").unwrap();
    fs::write(
        p.join("local_fixture.py"),
        "api_key = 'example-long-private-test-key-abcde'\n",
    )
    .unwrap();
    fs::write(p.join("rules.md"), "Keep the original order.").unwrap();
    fs::write(
        p.join("jobs.cpp"),
        format!("void bad() {{\n#if X\nif(flag) use(); else\n#endif\n {{ finish(); }}\n}}\n{SRC}"),
    )
    .unwrap();
    let r = run(p, &["scan"], "");
    let scope = &r["coverage"]["scope"];
    assert_eq!(scope["unparsed"], 1, "{scope}");
    assert_eq!(scope["incomplete"], 2, "{scope}");
    assert_eq!(scope["documents"], 1);
    assert_eq!(
        r["coverage"]["excluded"]["sensitive input excluded"], 1,
        "{r}"
    );
    assert!(!r.to_string().contains("local_fixture.py") && !r.to_string().contains("example-long"));
    assert!(scope["gaps"].to_string().contains("foreign.moss"));
    let one = scan(p, "a.py#choose");
    assert_eq!(one["status"], "partial");
    assert_eq!(one["coverage"]["scope"]["intact"], 1);
    assert_eq!(one["coverage"]["scope"]["incomplete"], 0);
    let member = scan(p, "jobs.cpp#Jobs::deliver");
    assert_eq!(member["coverage"]["scope"]["entry"], "local_cpp");
    assert_eq!(member["coverage"]["scope"]["incomplete"], 1);
    let missing = scan(p, "jobs.cpp#absent");
    assert_eq!(missing["coverage"]["scope"]["entry"], "unresolved");
    let overlay = run(
        p,
        &[
            "what-if",
            "--scan",
            "--path",
            "bad.py",
            "--replace",
            "bad.py",
        ],
        "def now_ok(): return True\n",
    );
    assert_eq!(overlay["before"]["coverage"]["scope"]["incomplete"], 1);
    assert_eq!(overlay["after"]["coverage"]["scope"]["incomplete"], 0);
}

#[test]
fn unrelated_sort_keys_direction_and_tuple_precedence_defeat_reuse() {
    let t = tempdir().unwrap();
    let p = t.path();
    let cmp = "[](const auto& a,const auto& b){return a.cost < b.cost;}";
    let ordered = SRC.replace("tasks.end());", &format!("tasks.end(), {cmp});"));
    for (test, keep) in [
        (cmp.to_owned(), true),
        (cmp.replace("cost", "rank"), false),
        (cmp.replace("<", ">"), false),
        (
            "[](auto a,auto b){return std::tie(a.rank,a.cost)<std::tie(b.rank,b.cost);}".into(),
            false,
        ),
        ("custom_compare".into(), false),
    ] {
        fs::write(
            p.join("jobs.cpp"),
            ordered.replace("all.end());", &format!("all.end(), {test});")),
        )
        .unwrap();
        assert_eq!(lead(&scan(p, "jobs.cpp#Jobs::deliver")), keep, "{test}");
    }
    fs::write(p.join("jobs.cpp"), ordered).unwrap();
    assert!(!lead(&scan(p, "jobs.cpp#Jobs::deliver")));
}
