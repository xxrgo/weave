use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
const FILE: &str = "def build(x):\n    if not x: raise ValueError()\n    if x.bad: raise TypeError()\n    return x\n\ndef badge(x):\n    return build(x).title\n\ndef small(x):\n    return x\n\ndef other(x):\n    return small(x).title\n";
fn invoke(p: &Path, args: &[&str], input: &str, ok: bool) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .arg("--root")
        .arg(p)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let out = child.wait_with_output().unwrap();
    let err = String::from_utf8(out.stderr).unwrap();
    assert_eq!(out.status.success(), ok, "{args:?} {err}");
    if !ok {
        assert!(out.stdout.is_empty() && !err.contains("PRIVATE"));
    }
    String::from_utf8(out.stdout).unwrap()
}
fn scan(p: &Path) -> Value {
    serde_json::from_str(&invoke(
        p,
        &["scan", "--stateless", "--json", "--anchor", "a.py#badge"],
        "",
        true,
    ))
    .unwrap()
}
fn sample(r: &Value) -> Value {
    json!({"snapshot":r["snapshot"],"at":"a.py#build","via":"a.py:7","calls":12,"work":{"made":30,"used":1},"branch":{"line":2,"yes":0,"no":12}})
}
fn observe(p: &Path, s: &Value, ok: bool) -> Value {
    let body = invoke(
        p,
        &["scan", "--anchor", "a.py#badge", "--observe", "--json"],
        &s.to_string(),
        ok,
    );
    if ok {
        serde_json::from_str(&body).unwrap()
    } else {
        Value::Null
    }
}
#[test]
fn independent_projection_and_a_second_decision_survive_a_fixed_arm() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("a.py"), FILE).unwrap();
    let r = scan(p);
    let q = &r["investigation"];
    assert!(
        q["follow_up"].as_str().unwrap().contains("reachable"),
        "{q}"
    );
    assert!(q["check"].as_str().unwrap().contains("small"), "{q}");
    let s = sample(&r);
    let a = observe(p, &s, true);
    assert_eq!(a["findings"], r["findings"]);
    assert_eq!(a["reported"]["work"]["used"], 1);
    let question = &a["investigation"];
    assert!(
        question["check"].as_str().unwrap().contains("small"),
        "{question}"
    );
    assert!(
        question["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "next_condition" && e["line"] == 3)
    );
    assert!(!p.join(".weave").exists());
    invoke(p, &["setup"], "", true);
    assert_eq!(a["investigation"], observe(p, &s, true)["investigation"]);
    fs::write(p.join("a.py"), FILE.replace("TypeError", "OSError")).unwrap();
    observe(p, &s, false);
}
#[test]
fn a_sibling_impossible_counts_and_private_fields_fail_closed() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("a.py"), FILE).unwrap();
    let s = sample(&scan(p));
    for (key, value) in [
        ("at", json!("a.py#small")),
        ("via", json!("a.py:13")),
        ("calls", json!(0)),
        ("branch", json!({"line":4,"yes":1,"no":0})),
        ("work", json!({"made":0,"used":1})),
        ("alternative", json!("PRIVATE.py#lost")),
        ("PRIVATE", json!(1)),
    ] {
        let mut bad = s.clone();
        bad[key] = value;
        observe(p, &bad, false);
    }
}

#[test]
fn proposal_that_moves_a_call_behind_a_wrapper_requires_new_measurement() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path().join("app");
    fs::create_dir(&p).unwrap();
    fs::write(p.join("a.py"), FILE).unwrap();
    let s = sample(&scan(&p));
    let replacement = tmp.path().join("proposal");
    let compare = |code: &str| {
        fs::write(&replacement, code).unwrap();
        let r: Value = serde_json::from_str(&invoke(
            &p,
            &[
                "what-if",
                "--stateless",
                "--scan",
                "--json",
                "--anchor",
                "a.py#badge",
                "--observe",
                "--replace",
                "a.py",
                "--with",
                replacement.to_str().unwrap(),
            ],
            &s.to_string(),
            true,
        ))
        .unwrap();
        assert_eq!(r["before"]["reported"]["calls"], 12);
        assert!(r["after"].get("reported").is_none());
        assert_eq!(r["replay_experiment"]["reason"], "baseline_observation");
        r["after"]["investigation"].clone()
    };
    let moved = FILE.replace("return build(x).title", "return small(x).title");
    let direct = compare(&moved);
    assert!(!direct.to_string().contains("proposed_call"));
    let indirect = compare(&moved.replace(
        "def small(x):\n    return x",
        "def small(x):\n    return build(x)",
    ));
    assert_eq!(
        indirect["evidence"][0]["role"], "proposed_call",
        "{indirect}"
    );
    assert_eq!(indirect["evidence"][2]["line"], 10);
    assert_eq!(fs::read_to_string(p.join("a.py")).unwrap(), FILE);
    assert!(!p.join(".weave").exists());
}

#[test]
fn a_miss_partial_use_full_use_and_replay_ask_different_questions() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("a.py"), FILE).unwrap();
    let r = scan(p);
    let s = sample(&r);
    let mut zero = json!({"snapshot":r["snapshot"],"calls":0,"via":"a.py:7","at":"a.py:1-4"});
    assert!(
        observe(p, &zero, true)["investigation"]["follow_up"]
            .as_str()
            .unwrap()
            .contains("known hit")
    );
    zero["calls"] = json!(1);
    zero["alternative"] = json!("a.py#small");
    zero["branch"] = json!({"line":2,"yes":1,"no":1});
    let q = observe(p, &zero, true);
    assert!(
        q["investigation"]["follow_up"]
            .as_str()
            .unwrap()
            .contains("both observed")
    );
    for (used, term) in [(0, "Omit"), (1, "last needed"), (30, "Every reported")] {
        let mut example = s.clone();
        example["work"]["used"] = json!(used);
        assert!(
            observe(p, &example, true)["investigation"]["follow_up"]
                .as_str()
                .unwrap()
                .contains(term)
        );
    }
}

#[test]
fn observed_stage_alone_and_ambiguous_projection() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(
        p.join("a.py"),
        format!("{FILE}\ndef third(x): return x\ndef next_one(x): return third(x).title\n"),
    )
    .unwrap();
    let r = scan(p);
    assert!(!r["investigation"].to_string().contains("peer_call"));
    let sample = json!({"snapshot":r["snapshot"],"at":"a.py:1-4","calls":10});
    let args = [
        "scan",
        "--anchor",
        "a.py#build",
        "--observe",
        "--stateless",
        "--json",
    ];
    let v: Value = serde_json::from_str(&invoke(p, &args, &sample.to_string(), true)).unwrap();
    assert_eq!(v["investigation"]["evidence"][0]["end_line"], 4);
    for body in [
        "PRIVATE".repeat(4100),
        r#"{"snapshot":"PRIVATE","unknown":"PRIVATE"}"#.into(),
    ] {
        invoke(p, &args, &body, false);
    }
}

#[test]
fn a_measured_definition_does_not_require_an_inferred_signature() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(
        p.join("a.py"),
        "def badge(value=1, **kwargs):\n    if value: return kwargs\n    return None\n",
    )
    .unwrap();
    let r = scan(p);
    let s = json!({"snapshot":r["snapshot"],"at":"a.py#badge","calls":1});
    let v = observe(p, &s, true);
    assert_eq!(v["reported"]["calls"], 1);
    assert!(!v.to_string().contains("both sides"));
}
#[test]
fn a_reported_same_owner_method_keeps_the_receiver_check_with_star_imports() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    for (receiver, ok) in [("self", true), ("peer", false)] {
        fs::write(p.join("a.py"),format!("from names import *\nclass A:\n    def build(self,x): return x\n    def badge(self,peer):\n        return {receiver}.build(peer)\n")).unwrap();
        let r = scan(p);
        observe(
            p,
            &json!({"snapshot":r["snapshot"],"at":"a.py#A.build","via":"a.py:5","calls":3}),
            ok,
        );
    }
}

#[test]
fn a_zero_at_one_site_asks_for_a_separate_counter_on_a_verified_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(
        p.join("a.py"),
        format!("{FILE}\ndef second(x):\n    if x: return build(x)\n"),
    )
    .unwrap();
    fs::write(
        p.join("b.py"),
        "def build(x):return x\ndef misleading(x):return build(x)\n",
    )
    .unwrap();
    let r = scan(p);
    let s = json!({"snapshot":r["snapshot"],"via":"a.py:7","at":"a.py#build","calls":0});
    let v = observe(p, &s, true);
    let q = &v["investigation"];
    assert!(q["follow_up"].as_str().unwrap().contains("second"), "{q}");
    assert!(
        q["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "control_call" && e["path"] == "a.py" && e["line"] == 16)
    );
    assert!(!q.to_string().contains("misleading"));
}

#[test]
fn a_candidate_that_invokes_the_same_producer_needs_a_counter() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(
        p.join("a.py"),
        FILE.replace(
            "def small(x):\n    return x",
            "def small(x):\n    return build(x)",
        ),
    )
    .unwrap();
    let mut s = sample(&scan(p));
    s["alternative"] = json!("a.py#small");
    let q = &observe(p, &s, true)["investigation"];
    assert!(
        q["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "alternative_call" && e["line"] == 10),
        "{q}"
    );
    assert!(q["follow_up"].as_str().unwrap().contains("build"));
}

#[test]
fn a_discarded_result_tests_when_the_effect_occurs() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(
        p.join("a.py"),
        "def emit(x):\n    if x: print(x)\n\ndef badge(x):\n    emit(x)\n    return x\n",
    )
    .unwrap();
    let s = json!({"snapshot":scan(p)["snapshot"],"at":"a.py#emit","via":"a.py:5","calls":1});
    let v = observe(p, &s, true);
    assert!(
        v["investigation"]["follow_up"]
            .as_str()
            .unwrap()
            .contains("timing"),
        "{v}"
    );
}
#[test]
fn require_named_fields_and_one_stdin_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("a.py"), FILE).unwrap();
    let id = scan(p)["snapshot"].clone();
    let s = json!([id, "a.py#build", "a.py:7", 1, null, null, null]);
    observe(p, &s, false);
    let data = json!({"snapshot":id,"at":"a.py#badge","calls":1}).to_string();
    for extra in [["--from", "-"], ["--serial-ms", "3,2,1"]] {
        invoke(
            p,
            &[
                "scan",
                "--observe",
                "--anchor",
                "a.py#badge",
                extra[0],
                extra[1],
            ],
            &data,
            false,
        );
    }
    invoke(
        p,
        &[
            "what-if",
            "--scan",
            "--observe",
            "--anchor",
            "a.py#badge",
            "--replace",
            "a.py",
        ],
        &data,
        false,
    );
    assert!(!p.join(".weave").exists());
}

#[test]
fn a_missed_edge_should_not_privilege_the_first_possible_sibling() {
    let tmp = tempfile::tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("a.py"),format!("{FILE}\ndef first(x): return build(x)\ndef second(x): return build(x)\ndef third(x): return build(x)\n")).unwrap();
    let s = json!({"snapshot":scan(p)["snapshot"],"via":"a.py:7","at":"a.py#build","calls":0});
    let v = observe(p, &s, true);
    let q = &v["investigation"];
    assert_eq!(
        q["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["role"] == "control_call")
            .count(),
        3
    );
    assert!(q["follow_up"].as_str().unwrap().contains("third"));
}
