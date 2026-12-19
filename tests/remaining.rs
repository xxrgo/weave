//! The next decision must be useful without a speed target or a prompt.
mod support;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Output, Stdio},
};
use tempfile::{TempDir, tempdir};

const CODE: &str = "def prepare(rows):\n    return list(rows)\n\ndef render(items):\n    return items[0]\n\ndef report(rows):\n    items = prepare(rows)\n    return render(items)\n";
const AT: &str = "batch.py#prepare";

#[test]
fn unreadable_history_cannot_resurrect_a_failed_measurement() {
    let d = project();
    let p = d.path();
    let s = get(p, &["setup"], "");
    let id = get(
        p,
        &[
            "remember",
            "failed split",
            "--at",
            AT,
            "--test",
            "scenario.txt",
            "--split-ms",
            "4,3",
        ],
        "",
    )["id"]
        .clone();
    get(
        p,
        &[
            "recheck",
            id.as_str().unwrap(),
            "--failed",
            "clock failed",
            "--snapshot",
            s["snapshot"].as_str().unwrap(),
        ],
        "",
    );
    let read = || get(p, &["ask", "--anchor", id.as_str().unwrap()], "");
    assert!(!read().to_string().contains("floor_us"));
    let path = p.join(".weave/rechecks.v1.json");
    fs::write(&path, "incomplete").unwrap();
    for report in [read(), get(p, &["scan", "--anchor", AT], "")] {
        assert_eq!(report["status"], "partial");
        assert!(!report.to_string().contains("floor_us"), "{report}");
    }
    assert_eq!(fs::read_to_string(path).unwrap(), "incomplete");
}

#[test]
fn two_calls_on_the_same_input_do_not_prove_a_returned_result_or_a_shared_cost() {
    let d = tempdir().unwrap();
    let p = d.path();
    let code = "def persist(batch): return list(batch)\ndef confirm(batch): return len(batch)\ndef save(batch):\n    persist(batch)\n    return confirm(batch)\n";
    fs::write(p.join("out.py"), code).unwrap();
    let read = |name| {
        get(
            p,
            &[
                "scan",
                "--stateless",
                "--anchor",
                name,
                "--split-ms",
                "4,0.7",
            ],
            "",
        )
    };
    let initial = read("out.py#persist");
    for report in [
        &initial,
        &read("out.py:4"),
        &read("out.py#confirm"),
        &get(p, &["scan", "--stateless", "--anchor", "out.py#save"], ""),
    ] {
        assert_eq!(role(report, "first_stage").unwrap()["symbol"], "persist");
        assert_eq!(role(report, "second_stage").unwrap()["symbol"], "confirm");
        assert!(role(report, "consumer").is_none());
        assert!(
            report["investigation"]["follow_up"]
                .as_str()
                .unwrap()
                .contains("effects")
        );
    }
    for replacement in [
        code.replace("confirm(batch)\n", "confirm(other)\n"),
        code.replace("    persist(batch)", "    if batch: persist(batch)"),
        code.replace("    persist(batch)", "    persist(batch)\n    batch = []"),
        code.replace("    persist(batch)", "    persist(batch)\n    extra(batch)"),
        code.replace("    persist(batch)", "    store.persist(batch)"),
    ] {
        fs::write(p.join("out.py"), replacement).unwrap();
        assert!(role(&read("out.py#persist"), "second_stage").is_none());
    }
    fs::write(p.join("out.py"), code).unwrap();
    get(p, &["setup"], "");
    assert!(
        !invoke(
            p,
            &[
                "remember",
                "count",
                "--at",
                "out.py#save",
                "--watch-handoff",
                "out.py#save",
                "--test",
                "out.py:1"
            ],
            ""
        )
        .status
        .success()
    );
}

#[test]
fn an_ambiguous_watch_cannot_silently_follow_a_different_pair() {
    let d = project();
    let p = d.path();
    let code = format!(
        "{CODE}\ndef tag(x, info): return x\ndef audit(x):\n    view = prepare(x)\n    tagged = tag(x, view)\n    return render(prepare(tagged))\n"
    );
    fs::write(p.join("batch.py"), code).unwrap();
    get(p, &["setup"], "");
    let out = invoke(
        p,
        &[
            "remember",
            "order",
            "--at",
            "batch.py#audit",
            "--watch-handoff",
            "batch.py#audit",
            "--test",
            "scenario.txt",
        ],
        "",
    );
    assert!(!out.status.success());
    assert!(!p.join(".weave/records.v1.json").exists());
}

#[test]
fn a_proposal_cannot_inherit_measured_times_even_if_the_timed_function_is_intact() {
    let d = project();
    let p = d.path();
    chain(p);
    let draft = tempdir().unwrap();
    let replacement = draft.path().join("edit.py");
    fs::write(&replacement, "def receive(rows): return rows[-1]\n").unwrap();
    let snap = get(p, &["scan", "--stateless"], "")["snapshot"].clone();
    let sample = json!({"snapshot":snap,"at":"job.py#transform","via":"job.py:6","calls":2,"serial":{"total_us":255,"part_us":22}});
    let report = get(
        p,
        &[
            "what-if",
            "--stateless",
            "--scan",
            "--observe",
            "--replace",
            "display.py",
            "--with",
            replacement.to_str().unwrap(),
        ],
        &sample.to_string(),
    );
    assert_eq!(
        report["before"]["findings"][0]["time_bound"]["floor_us"],
        233
    );
    assert_eq!(report["before"]["reported"]["calls"], 2);
    assert_eq!(
        report["before"]["investigation"]["evidence"][0]["role"],
        "reported_call"
    );
    assert!(!report["after"].to_string().contains("floor_us"));
    assert!(report["after"].get("reported").is_none());
    assert_eq!(
        report["replay_experiment"]["reason"],
        "baseline_observation"
    );
    let pair = get(
        p,
        &[
            "what-if",
            "--stateless",
            "--scan",
            "--anchor",
            "job.py#preview",
            "--replace",
            "display.py",
            "--with",
            replacement.to_str().unwrap(),
        ],
        "",
    );
    assert_eq!(pair["replay_experiment"]["reason"], "shared_path_changed");
    let other = get(
        p,
        &[
            "what-if",
            "--stateless",
            "--scan",
            "--anchor",
            "job.py#preview",
            "--replace",
            "other.py",
        ],
        "def choose(x): return x\n",
    );
    assert!(other.get("replay_experiment").is_none());
    get(p, &["setup"], "");
    let id = get(
        p,
        &[
            "remember",
            "previous timing",
            "--at",
            AT,
            "--test",
            "scenario.txt",
            "--split-ms",
            "2,1",
        ],
        "",
    )["id"]
        .clone();
    let previous = get(
        p,
        &[
            "what-if",
            "--anchor",
            id.as_str().unwrap(),
            "--replace",
            "other.py",
        ],
        "def choose(x): return x\n",
    );
    assert_eq!(
        previous["before"]["findings"][0]["time_bound"]["floor_us"],
        1000
    );
    assert!(!previous["after"].to_string().contains("floor_us"));
    let linked = get(
        p,
        &["what-if", "--scan", "--anchor", AT, "--replace", "other.py"],
        "def choose(x): return x\n",
    );
    assert!(linked["before"].to_string().contains("floor_us"));
    assert!(!linked["after"].to_string().contains("floor_us"));
    assert_eq!(
        get(p, &["ask", "--anchor", id.as_str().unwrap()], "")["findings"][0]["time_bound"]["floor_us"],
        1000
    );
}

fn project() -> TempDir {
    let d = tempdir().unwrap();
    fs::write(d.path().join("batch.py"), CODE).unwrap();
    fs::write(d.path().join("scenario.txt"), "nightly, release A\n").unwrap();
    d
}
fn invoke(p: &Path, args: &[&str], input: &str) -> Output {
    let mut child = support::authorized()
        .current_dir(p)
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
    child.wait_with_output().unwrap()
}
fn get(p: &Path, args: &[&str], input: &str) -> Value {
    let mut flags = args.to_vec();
    flags.push("--json");
    let out = invoke(p, &flags, input);
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn exact_conditional_floor_needs_no_target_and_never_predicts_infinite_gain() {
    let d = project();
    let p = d.path();
    for op in ["scan", "ask"] {
        for (split, floor, ceiling) in [
            ("0.255,0.022", 233, "1.095"),
            ("0.255,0", 255, "1×"),
            ("1,1", 0, "no finite"),
            ("9007199254740.991,9007199254740.990", 1, "9007199254740991"),
        ] {
            let args = [
                op,
                "--stateless",
                "--anchor",
                AT,
                "--split-ms",
                split,
                "--limit",
                "1",
            ];
            let r = get(p, &args, "");
            assert_eq!(r["findings"].as_array().unwrap().len(), 1);
            let h = &r["findings"][0];
            let b = &h["time_bound"];
            assert_eq!(h["standing"], "reported");
            assert_eq!(b["floor_us"], floor);
            for key in ["target_us", "outside_needed_us"] {
                assert!(b.get(key).is_none(), "{b}");
            }
            assert_eq!(h["evidence"][0]["role"], "timed_source");
            assert!(h["objection"].as_str().unwrap().contains("overlap"));
            assert!(h["summary"].as_str().unwrap().contains(ceiling), "{h}");
            if floor == 0 {
                assert!(b.get("max_speedup").is_none())
            } else {
                assert_eq!(b["max_speedup"]["numerator"], b["total_us"]);
                assert_eq!(b["max_speedup"]["denominator"], floor);
            }
        }
    }
    let plain = get(p, &["scan", "--stateless", "--anchor", AT], "");
    assert!(!plain.to_string().contains("floor_us"));
    assert!(!p.join(".weave").exists());
}

#[test]
fn invalid_measurements_do_not_echo_values_or_change_the_checkout() {
    let d = project();
    let p = d.path();
    for split in [
        "0,0",
        "0.001,0.002",
        "1,0,1",
        "1,",
        "1,-1",
        "1,0.0001",
        "1,private_payload",
        "9007199254740.992,0",
        "18446744073709552,0",
        "99e3,0",
    ] {
        let out = invoke(
            p,
            &["scan", "--stateless", "--anchor", AT, "--split-ms", split],
            "",
        );
        assert!(!out.status.success() && out.stdout.is_empty(), "{split}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private_payload"));
    }
    for extra in [
        &["--serial-ms", "2,1,1"][..],
        &["--observe"],
        &["--serve", "--once"],
    ] {
        let mut args = vec!["scan", "--stateless", "--anchor", AT, "--split-ms", "2,1"];
        args.extend_from_slice(extra);
        assert!(!invoke(p, &args, "").status.success());
    }
    assert!(!p.join(".weave").exists());
}

#[test]
fn saved_split_keeps_the_workload_history_and_ignores_unrelated_edits() {
    let d = project();
    let p = d.path();
    let snapshot = get(p, &["setup"], "")["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    let args = [
        "remember",
        "batch report",
        "--at",
        AT,
        "--test",
        "scenario.txt",
        "--check",
        "repeat on nightly",
    ];
    let save = |flag, value| {
        let mut a = args.to_vec();
        a.extend([flag, value]);
        get(p, &a, "")
    };
    let older = save("--serial-ms", "3,1,1");
    let latest = save("--split-ms", "3,1");
    assert_ne!(older["id"], latest["id"]);
    let read = |id| get(p, &["ask", "--anchor", id], "");
    let h = read(older["id"].as_str().unwrap());
    assert_eq!(h["findings"][0]["time_bound"]["target_us"], 1000);
    let current = || read(AT);
    let fresh = current();
    assert_eq!(fresh["findings"][0]["record_id"], latest["id"]);
    assert_eq!(fresh["findings"][0]["time_bound"]["floor_us"], 2000);
    assert!(!fresh.to_string().contains("target_us"));
    let file = p.join("scenario.txt");
    fs::write(p.join("decoy.py"), "def render(items): return 42\n").unwrap();
    assert_eq!(current()["findings"][0]["time_bound"]["floor_us"], 2000);
    let obsolete = invoke(
        p,
        &[
            "remember",
            "new",
            "--at",
            AT,
            "--test",
            "scenario.txt",
            "--split-ms",
            "3,1",
            "--snapshot",
            &snapshot,
        ],
        "",
    );
    assert!(!obsolete.status.success());
    let proposal = get(
        p,
        &["what-if", "--anchor", AT, "--replace", "scenario.txt"],
        "nightly, release B\n",
    );
    assert_eq!(
        proposal["before"]["findings"][0]["time_bound"]["floor_us"],
        2000
    );
    assert!(!proposal["after"].to_string().contains("floor_us"));
    fs::write(&file, "nightly, release B\n").unwrap();
    assert!(!current().to_string().contains("floor_us"));
    fs::write(&file, "nightly, release A\n").unwrap();
    assert_eq!(current()["findings"][0]["time_bound"]["floor_us"], 2000);
    fs::write(
        p.join("batch.py"),
        CODE.replace("list(rows)", "tuple(rows)"),
    )
    .unwrap();
    assert!(!current().to_string().contains("floor_us"));
}

#[test]
fn a_reported_split_binds_to_the_target_and_keeps_the_caller_distinct() {
    let d = project();
    let p = d.path();
    let snap = get(p, &["scan", "--stateless"], "")["snapshot"].clone();
    let sample = json!({"snapshot":snap,"via":"batch.py:8","at":AT,"calls":1,"serial":{"total_us":255,"part_us":22}});
    let args = ["scan", "--observe", "--stateless", "--limit", "1"];
    let r = get(p, &args, &sample.to_string());
    assert_eq!(r["reported"]["calls"], 1);
    assert_eq!(r["findings"][0]["time_bound"]["floor_us"], 233);
    assert_eq!(r["findings"][0]["evidence"][0]["line"], 1);
    assert!(
        r["investigation"]["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "reported_call" && e["line"] == 8)
    );
    for invalid in [
        json!([255, 22]),
        json!({"total_us":255,"part_us":22,"target_us":0}),
        json!({"total_us":1,"part_us":2}),
        json!({"total_us":5,"part_us":1,"private_name":true}),
    ] {
        let mut bad = sample.clone();
        bad["serial"] = invalid;
        let out = invoke(p, &args, &bad.to_string());
        assert!(!out.status.success());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("private_name"));
    }
    let mut missed = sample.clone();
    missed["calls"] = json!(0);
    assert!(!invoke(p, &args, &missed.to_string()).status.success());
    fs::write(p.join("batch.py"), CODE.replace("items[0]", "items[-1]")).unwrap();
    assert!(!invoke(p, &args, &sample.to_string()).status.success());
}

fn chain(p: &Path) {
    fs::write(p.join("rules.py"), "def choose(x): return x[:3]\n").unwrap();
    fs::write(p.join("other.py"), "def choose(x): return x[-3:]\n").unwrap();
    fs::write(p.join("display.py"), "def receive(rows): return rows[0]\n").unwrap();
    fs::write(p.join("job.py"), JOB).unwrap();
}
const JOB: &str = "from rules import choose\nfrom display import receive\ndef transform(x): return list(x)\ndef preview(x):\n    a = choose(x)\n    b = transform(a)\n    return receive(b)\n";

fn role<'a>(report: &'a Value, key: &str) -> Option<&'a Value> {
    report["investigation"]["evidence"]
        .as_array()?
        .iter()
        .find(|e| e["role"] == key)
}

#[test]
fn a_remaining_reader_is_a_hypothesis_with_a_discriminating_check() {
    let d = project();
    let p = d.path();
    chain(p);
    for anchor in [
        "job.py#preview",
        "rules.py#choose",
        "job.py:5-6",
        "job.py#transform",
        "display.py#receive",
    ] {
        let source = get(p, &["scan", "--stateless", "--anchor", anchor], "");
        for (key, file, line) in [
            ("input_call", "job.py", 5),
            ("upstream", "rules.py", 1),
            ("producer_call", "job.py", 6),
            ("producer", "job.py", 3),
            ("consumer_call", "job.py", 7),
            ("consumer", "display.py", 1),
        ] {
            let e = role(&source, key).unwrap_or_else(|| panic!("{anchor} {key} {source}"));
            assert_eq!(
                (e["path"].as_str(), e["line"].as_u64()),
                (Some(file), Some(line))
            );
        }
        assert!(!source.to_string().contains("floor_us"));
    }
    for command in ["ask", "scan"] {
        let r = get(
            p,
            &[
                command,
                "--anchor",
                "rules.py#choose",
                "--split-ms",
                "0.255,0.022",
                "--limit",
                "1",
                "--stateless",
            ],
            "",
        );
        assert_eq!(r["findings"][0]["time_bound"]["floor_us"], 233);
        let q = &r["investigation"];
        assert_eq!(role(&r, "consumer").unwrap()["symbol"], "receive");
        assert_eq!(role(&r, "producer").unwrap()["symbol"], "transform");
        let text = q.to_string();
        for needed in [
            "receive",
            "transform",
            "choose",
            "first check",
            "retest",
            "?",
        ] {
            assert!(text.contains(needed), "{text}");
        }
        assert!(!text.contains("bottleneck"));
        let pair = get(
            p,
            &[
                command,
                "--anchor",
                AT,
                "--split-ms",
                "1,0.3",
                "--stateless",
            ],
            "",
        );
        assert_eq!(role(&pair, "consumer").unwrap()["symbol"], "render");
    }
    let snapshot = get(p, &["scan", "--stateless"], "")["snapshot"].clone();
    let input = json!({"snapshot":snapshot,"via":"job.py:5","at":"rules.py#choose","calls":1,"serial":{"total_us":255,"part_us":22}});
    let q = get(p, &["scan", "--observe", "--stateless"], &input.to_string());
    assert_eq!(role(&q, "consumer").unwrap()["symbol"], "receive");
    assert_eq!(role(&q, "reported_call").unwrap()["line"], 5);
    assert_eq!(role(&q, "reported_target").unwrap()["path"], "rules.py");
    assert!(!p.join(".weave").exists());
}

#[test]
fn an_aggregate_never_assigns_its_remainder_to_an_arbitrary_path() {
    let d = project();
    let p = d.path();
    let query = |split| {
        get(
            p,
            &["scan", "--stateless", "--anchor", AT, "--split-ms", split],
            "",
        )
    };
    let near = query("1,1");
    assert!(role(&near, "consumer").is_none());
    for change in [
        CODE.replace("render(items)\n", "external(items)\n"),
        CODE.replace(
            "return render(items)",
            "items = []\n    return render(items)",
        ),
        CODE.replace(
            "return render(items)",
            "return render(items) if rows else None",
        ),
        format!("{CODE}\ndef another(x): return render(prepare(x))\n"),
    ] {
        fs::write(p.join("batch.py"), change).unwrap();
        let r = query("1,0.1");
        assert!(role(&r, "consumer").is_none(), "{r}");
        assert!(
            r["findings"][0]["check"]
                .as_str()
                .unwrap()
                .contains("Trace")
        );
    }
}

#[test]
fn the_decision_depends_on_the_live_producer_and_reader_even_across_imports() {
    let d = project();
    let p = d.path();
    chain(p);
    let snap = || {
        get(p, &["scan"], "")["snapshot"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let source = || get(p, &["scan", "--anchor", "job.py#preview"], "");
    let initial = source();
    get(p, &["setup"], "");
    assert_eq!(source()["investigation"], initial["investigation"]);
    let save = |name, watched| {
        let mut args = vec![
            "remember",
            name,
            "--at",
            "job.py#preview",
            "--test",
            "scenario.txt",
            "--check",
            "try equal sizes and compare the actual choice",
        ];
        if watched {
            args.extend(["--watch-handoff", "job.py#preview"]);
        }
        get(p, &args, "")["id"].as_str().unwrap().to_owned()
    };
    let plain = save("basic", false);
    let watched = save("endpoint", true);
    let report = |id| get(p, &["ask", "--anchor", id], "")["findings"][0].clone();
    for id in [&watched, &plain] {
        get(
            p,
            &[
                "recheck",
                id,
                "--snapshot",
                &snap(),
                "--passed",
                "tested the selected item",
            ],
            "",
        );
    }
    let state = |id| report(id)["recheck"]["state"].clone();
    assert_eq!(state(&watched), "current");
    fs::write(p.join("other.py"), "def choose(x): return x[-1:]\n").unwrap();
    assert_eq!(state(&watched), "current");
    let redirected = JOB.replace("from rules", "from other");
    let preview = get(
        p,
        &["what-if", "--anchor", &watched, "--replace", "job.py"],
        &redirected,
    );
    assert_eq!(preview["after"]["findings"][0]["kind"], "reopen");
    assert_eq!(state(&watched), "current");
    fs::write(p.join("job.py"), &redirected).unwrap();
    assert_eq!(state(&plain), "current");
    assert_eq!(state(&watched), "changed");
    assert!(
        report(&watched)["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "changed_upstream" && e["path"] == "other.py")
    );
    fs::write(p.join("job.py"), JOB).unwrap();
    assert_eq!(state(&watched), "current");
    fs::write(p.join("display.py"), "def receive(rows): return rows[-1]\n").unwrap();
    assert_eq!(state(&watched), "changed");
    assert_eq!(state(&plain), "current");
    fs::write(p.join("display.py"), "def other(rows): return rows[0]\n").unwrap();
    let records = get(p, &["memories"], "");
    let lost = records["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["record"]["id"] == watched)
        .unwrap();
    assert_eq!(lost["state"], "unresolved");
    assert!(
        !invoke(
            p,
            &[
                "recheck",
                &watched,
                "--snapshot",
                &snap(),
                "--passed",
                "smoke"
            ],
            ""
        )
        .status
        .success()
    );
    chain(p);
    assert_eq!(state(&watched), "current");
}

#[test]
fn the_reader_can_require_more_of_the_input_than_the_first_result_does() {
    let project = tempdir().unwrap();
    let p = project.path();
    let code = "def run(raw, depth, *, strict=False):\n    head = infer(\n        raw, depth, strict=strict,\n    )\n    # The next consumer has a separate policy.\n    result = annotate(raw, head)\n    return result\n";
    fs::write(p.join("pipe.py"), code).unwrap();
    let read = |anchor| get(p, &["scan", "--anchor", anchor, "--stateless"], "");
    for anchor in ["pipe.py#run", "pipe.py:2", "pipe.py:6", "pipe.py"] {
        let r = read(anchor);
        assert_eq!(
            role(&r, "first_use").unwrap_or_else(|| panic!("{r}"))["line"],
            2
        );
        assert_eq!(role(&r, "input_again").unwrap()["line"], 6);
        for key in ["producer", "consumer"] {
            assert!(role(&r, key).is_none());
        }
        let q = &r["investigation"];
        for word in ["raw", "infer", "annotate", "first result", "binding"] {
            assert!(q.to_string().contains(word), "{q}");
        }
    }
    assert!(role(&read("pipe.py:7"), "input_again").is_none());
    let fresh = get(p, &["scan", "--stateless"], "");
    get(p, &["setup"], "");
    assert_eq!(
        fresh["investigation"],
        get(p, &["scan"], "")["investigation"]
    );
    let invalid = [
        "annotate(copy, head)",
        "annotate(raw, copy)",
        "annotate(raw, raw)",
        "reader.annotate(raw, head)",
        "annotate(raw, head) if raw else head",
    ];
    for expr in invalid {
        fs::write(p.join("pipe.py"), code.replace("annotate(raw, head)", expr)).unwrap();
        assert!(
            role(&read("pipe.py#run"), "input_again").is_none(),
            "{expr}"
        );
    }
    for edit in [
        code.replace("# The next consumer has a separate policy.", "raw = other"),
        code.replace("raw, depth, strict=strict,", "*raw, depth, strict=strict,"),
        code.replace("head = infer", "raw = infer"),
        code.replace("head = infer", "head = factory.infer"),
    ] {
        fs::write(p.join("pipe.py"), edit).unwrap();
        assert!(role(&read("pipe.py#run"), "input_again").is_none());
    }
    assert!(
        !invoke(
            p,
            &[
                "remember",
                "scope",
                "--at",
                "pipe.py#run",
                "--test",
                "pipe.py:1",
                "--watch-handoff",
                "pipe.py#run"
            ],
            ""
        )
        .status
        .success()
    );
}

#[test]
fn a_line_measurement_and_a_recalled_split_keep_the_source_question() {
    let d = project();
    let p = d.path();
    let r = get(
        p,
        &[
            "scan",
            "--stateless",
            "--anchor",
            "batch.py:8",
            "--split-ms",
            "1,0.2",
        ],
        "",
    );
    assert_eq!(role(&r, "consumer").unwrap()["symbol"], "render");
    get(p, &["setup"], "");
    let note = get(
        p,
        &[
            "remember",
            "preserve output",
            "--at",
            AT,
            "--test",
            "scenario.txt",
            "--split-ms",
            "1,0.2",
            "--watch-handoff",
            "batch.py#report",
        ],
        "",
    );
    let read = || get(p, &["ask", "--anchor", note["id"].as_str().unwrap()], "");
    assert_eq!(role(&read(), "consumer").unwrap()["symbol"], "render");
    fs::write(p.join("batch.py"), CODE.replace("items[0]", "items[-1]")).unwrap();
    let stale = read();
    assert!(!stale.to_string().contains("floor_us"));
    assert!(role(&stale, "consumer").is_none());
}

#[test]
fn keyword_slots_retain_declaration_order_at_the_parameter_limit() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let optional = (0..28)
        .map(|i| format!("opt{i}=0"))
        .collect::<Vec<_>>()
        .join(", ");
    let src = format!(
        "from output import decorate\ndef measure(buf, n): return buf[:n]\ndef run(buf, size, *, {optional}, z):\n    result = measure(buf, size)\n    result = decorate(buf, result)\n    return result\n"
    );
    let api = "from source import run as step\ndef preview(data):\n    value = step(data, 3, z=1, opt22=8, opt10=0, opt9=8)\n    return value\n";
    fs::write(
        p.join("output.py"),
        "def decorate(buf, result): return len(buf), result\n",
    )
    .unwrap();
    fs::write(p.join("source.py"), &src).unwrap();
    let read = |body: &str| {
        fs::write(p.join("app.py"), body).unwrap();
        role(
            &get(p, &["scan", "--anchor", "app.py#preview"], ""),
            "input_again",
        )
        .is_some()
    };
    assert!(read(api));
    get(p, &["setup"], "");
    assert!(read(&api.replace("data, 3,", "size=3, buf=data,")));
    assert!(!read(&api.replace("z=1", "opt27=7")));
    assert!(!read(&api.replace("opt22=8", "size=4")));
    assert!(!read(&api.replace("opt10=0", "opt22=1")));
    // A duplicated parameter is invalid even when the caller omits both defaults.
    fs::write(p.join("source.py"), src.replace("opt27=0", "opt11=0")).unwrap();
    assert!(!read(api));
    fs::write(p.join("source.py"), src.replace("opt27=0", "opt27")).unwrap();
    assert!(!read(api));
    assert!(read(&api.replace("opt22=8", "opt27=8")));
}

#[test]
fn a_keyword_only_entry_reaches_the_second_input_use_without_relaxing_binding_checks() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let api = "from source import run as process\ndef preview(data, *, a=False):\n    value = process(data, 3, a=a, b=a, c=a, d=a, e=a, f=a)\n    return value\n";
    let source = "from output import decorate\ndef measure(buf, n, *, a, b, c, d, e, f): return buf[:n]\ndef run(buf, size, *, a, b, c, d, e, f=False):\n    result = measure(buf, size, f=f, e=e, d=d, c=c, b=b, a=a)\n    result = decorate(buf, result)\n    return result\n";
    fs::write(p.join("app.py"), api).unwrap();
    fs::write(p.join("source.py"), source).unwrap();
    fs::write(
        p.join("output.py"),
        "def decorate(buf, result): return len(buf), result\n",
    )
    .unwrap();
    let read = |at| get(p, &["scan", "--stateless", "--anchor", at], "");
    for at in ["app.py#preview", "app.py:3"] {
        let q = read(at);
        for (role_name, file) in [
            ("entry_call", "app.py"),
            ("entry_definition", "source.py"),
            ("first_use", "source.py"),
            ("input_again", "source.py"),
            ("producer", "source.py"),
            ("consumer", "output.py"),
        ] {
            assert_eq!(
                role(&q, role_name).unwrap_or_else(|| panic!("{q}"))["path"],
                file
            );
        }
    }
    let snapshot = read("app.py#preview")["snapshot"].clone();
    let sample = json!({"snapshot":snapshot,"at":"source.py#run","via":"app.py:3","calls":3});
    let seen = get(
        p,
        &["scan", "--observe", "--stateless"],
        &sample.to_string(),
    );
    assert_eq!(role(&seen, "reported_call").unwrap()["line"], 3);
    assert_eq!(role(&seen, "reported_target").unwrap()["path"], "source.py");
    assert_eq!(role(&seen, "input_again").unwrap()["line"], 5);
    assert!(
        seen["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("3 calls")
    );
    assert!(role(&read("app.py:4"), "input_again").is_none());
    for name in [
        api.replace("f=a", "z=a"),
        api.replace("a=a", "a"),
        api.replace("b=a", "a=a"),
        api.replace("a=a, ", ""),
        api.replace("f=a", "**opts"),
        api.replace("    value", "    process = other\n    value"),
        api.replace("from source", "from unknown"),
        format!("from output import decorate as process\n{api}"),
    ] {
        fs::write(p.join("app.py"), &name).unwrap();
        assert!(
            role(&read("app.py#preview"), "input_again").is_none(),
            "{name}"
        );
    }
    fs::write(p.join("app.py"), api).unwrap();
    fs::write(
        p.join("source.py"),
        source.replace("def run", "@wrap\ndef run"),
    )
    .unwrap();
    assert!(role(&read("app.py#preview"), "input_again").is_none());
    fs::write(p.join("source.py"), source).unwrap();
    get(p, &["setup"], "");
    let id = get(
        p,
        &[
            "remember",
            "match consumers",
            "--at",
            "app.py#preview",
            "--watch-handoff",
            "source.py#run",
            "--test",
            "app.py:1",
        ],
        "",
    )["id"]
        .clone();
    fs::write(
        p.join("output.py"),
        "def decorate(buf, result): return len(result), result\n",
    )
    .unwrap();
    let r = get(p, &["ask", "--anchor", id.as_str().unwrap()], "");
    assert_eq!(r["findings"][0]["kind"], "reopen");
    assert!(
        r["findings"][0]["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "changed_consumer" && e["path"] == "output.py")
    );
}
