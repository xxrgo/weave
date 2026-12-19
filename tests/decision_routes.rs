//! An architecture export can identify a past rejection and a remote
//! obligation even if no source language can prove that the calls bind.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn query(p: &Path, args: &[&str], data: &str) -> Value {
    let mut command = Command::new(env!("CARGO_BIN_EXE_weave"));
    let mut child = command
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
        .write_all(data.as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(
        result.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}
fn project(p: &Path) -> Value {
    for (file, value) in [
        ("desk/work.sql", "SELECT code FROM runs ORDER BY ordinal;"),
        ("rules/commit.policy", "durable after validation"),
        ("tables/schema.lumen", "input -> ordered updates"),
        (
            "edge/reader.ts",
            "export function openBatch(n:number){ return n; }",
        ),
        ("index/view.rs", "pub fn restore(n:u32)->u32 { n }"),
        ("checks/retry.txt", "reject a bad last update"),
        ("checks/view.txt", "do not show incomplete results"),
    ] {
        let path = p.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value).unwrap();
    }
    json!({"components":[],"contracts":[
        {"kind":"decision","id":"batch","statement":"Build before opening.","alternatives":["streaming loses rollback"],"relations":[{"kind":"governs","to":"open"}]},
        {"kind":"operation","id":"open","statement":"Read a batch.","at":["edge/reader.ts#openBatch"],"relations":[{"kind":"calls","to":"load"}]},
        {"kind":"operation","id":"load","statement":"Load in order.","at":["desk/work.sql:1"],"relations":[{"kind":"reads","to":"layout"}]},
        {"kind":"state","id":"layout","statement":"Ordered data.","at":["tables/schema.lumen:1"],"relations":[{"kind":"depends_on","to":"commit"}]},
        {"kind":"operation","id":"commit","statement":"Validate effects.","at":["rules/commit.policy:1"],"tests":["checks/retry.txt:1"]},
        {"kind":"operation","id":"recover","statement":"Read a revision.","at":["index/view.rs#restore"],"tests":["checks/view.txt:1"],"relations":[{"kind":"calls","to":"commit"}]},
        {"kind":"decision","id":"other","statement":"Unrelated service.","alternatives":["unrelated marker"],"relations":[{"kind":"governs","to":"elsewhere"}]}
    ]})
}

#[test]
fn native_export_keeps_a_long_contract_while_still_checking_the_whole_description() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("client.ts"),
        "export function dispatch(n:number){return n}\n",
    )
    .unwrap();
    let detail = format!(
        "{}A retry must still be visible.",
        "Trace both readers. ".repeat(46)
    );
    let export = json!({"view":"query","query":"","matches":[
        {"entity":{"key":{"kind":"operation","id":"client::send"},"statement":"Send one update.","description":detail},
          "impl_binding":{"code":[{"kind":"symbol","file":"client.ts","name":"dispatch"}]}},
        {"entity":{"key":{"kind":"decision","id":"order"},"statement":"Preserve ordering.",
           "body":{"Decision":{"rejected_alternatives":{"combine":"readers need independent retries"}}}},
           "outgoing":[{"rel":"governs","dst":{"kind":"operation","id":"client::send"}}]}
    ]});
    let ask = || query(p, &["scan", "--anchor", "client.ts#dispatch"], "");
    let args = [
        "scan",
        "--anchor",
        "client.ts#dispatch",
        "--stateless",
        "--from",
        "-",
    ];
    let result = query(p, &args, &export.to_string());
    assert_eq!(
        result["context"]["reconsider"]["decision"],
        "decision.order"
    );
    assert!(
        result["context"]["contracts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["description"] == detail)
    );
    let snapshot = query(p, &["setup"], "")["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    query(
        p,
        &["map", "--from", "-", "--save", "--snapshot", &snapshot],
        &export.to_string(),
    );
    assert_eq!(
        ask()["context"]["contracts"],
        result["context"]["contracts"]
    );
    let original = fs::read(p.join(".weave/architecture.v1.json")).unwrap();
    for tail in [
        "\nwrong".to_owned(),
        " password=SENSITIVE_VALUE".to_owned(),
        "x".repeat(4097),
    ] {
        let mut bad = export.clone();
        bad["matches"][0]["entity"]["description"] = json!(format!("{detail}{tail}"));
        let output = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(p)
            .args(["map", "--from", "-", "--save", "--snapshot", &snapshot])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut child = output;
        child
            .stdin
            .take()
            .unwrap()
            .write_all(bad.to_string().as_bytes())
            .unwrap();
        let v = child.wait_with_output().unwrap();
        assert!(!v.status.success() && v.stdout.is_empty());
        let err = String::from_utf8_lossy(&v.stderr);
        assert!(
            err.contains("invalid") && !err.contains("SENSITIVE_VALUE"),
            "{err}"
        );
        assert_eq!(
            fs::read(p.join(".weave/architecture.v1.json")).unwrap(),
            original
        );
    }
}

#[test]
fn a_declared_rejection_keeps_the_route_and_the_other_obligation_across_edits() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let map = project(p).to_string();
    let entry = "edge/reader.ts#openBatch";
    let scan = || query(p, &["scan", "--anchor", entry], "");
    assert!(scan()["context"]["reconsider"].is_null());
    let fresh = query(
        p,
        &["scan", "--anchor", entry, "--stateless", "--from", "-"],
        &map,
    );
    let q = &fresh["context"]["reconsider"];
    assert_eq!(q["decision"], "batch", "{fresh}");
    assert_eq!(q["alternative"], "streaming loses rollback");
    assert_eq!(
        q["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["open", "load", "layout", "commit"]
    );
    assert_eq!(q["steps"][3]["test"], "checks/retry.txt:1");
    assert_eq!(q["peer"]["id"], "recover");
    assert_eq!(q["peer"]["test"], "checks/view.txt:1");
    assert_eq!(q["peer"]["relation"], "calls");
    assert!(fresh["context"]["routes"].is_null());
    assert!(!fresh.to_string().contains("unrelated marker"));
    assert!(!p.join(".weave").exists());
    let snap = query(p, &["setup"], "")["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    query(
        p,
        &["map", "--from", "-", "--save", "--snapshot", &snap],
        &map,
    );
    assert_eq!(scan()["context"]["reconsider"], *q);
    for key in ["edge/reader.ts:1", "edge/reader.ts"] {
        assert_eq!(
            query(p, &["scan", "--anchor", key], "")["context"]["reconsider"],
            *q
        );
    }
    assert!(query(p, &["scan", "--anchor", "edge/reader.ts#missing"], "")["context"].is_null());
    let change = query(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            entry,
            "--replace",
            "rules/commit.policy",
        ],
        "incremental",
    );
    assert_eq!(
        change["after"]["context"]["reconsider"]["steps"][3]["state"],
        "changed"
    );
    assert_eq!(scan()["context"]["reconsider"], *q);
    fs::write(p.join("elsewhere.txt"), "unrelated").unwrap();
    assert_eq!(scan()["context"]["reconsider"], *q);
    fs::write(p.join("checks/view.txt"), "check durable data").unwrap();
    assert_eq!(scan()["context"]["reconsider"]["peer"]["state"], "changed");
    fs::remove_file(p.join("rules/commit.policy")).unwrap();
    let missing = scan();
    assert_eq!(missing["status"], "partial");
    assert_eq!(
        missing["context"]["reconsider"]["steps"][3]["state"],
        "unresolved"
    );
    assert!(!missing.to_string().contains("rules/commit.policy"));
}

#[test]
fn distant_mapped_references_get_a_turn_at_capacity_without_relaxing_admission() {
    let d = tempdir().unwrap();
    let p = d.path();
    let map = project(p).to_string();
    for i in 0..20 {
        fs::write(
            p.join(format!("edge/neighbor_{i}.ts")),
            "export const openBatch = 0;",
        )
        .unwrap();
    }
    let ask = || {
        query(
            p,
            &[
                "ask",
                "--stateless",
                "--anchor",
                "edge/reader.ts#openBatch",
                "--from",
                "-",
                "--max-files",
                "7",
            ],
            &map,
        )
    };
    let get = ask();
    assert_eq!(get["status"], "partial");
    assert_eq!(get["coverage"]["files"], 7);
    assert_eq!(
        get["context"]["reconsider"]["peer"]["test"], "checks/view.txt:1",
        "{get}"
    );
    for step in get["context"]["reconsider"]["steps"].as_array().unwrap() {
        assert_eq!(step["state"], "reported");
    }
    fs::write(p.join("checks/.weaveignore"), "view.txt\n").unwrap();
    assert!(ask()["context"]["reconsider"]["peer"]["test"].is_null());
    fs::create_dir_all(p.join("index/.git")).unwrap();
    let missing = ask();
    assert!(missing["context"]["reconsider"]["peer"]["at"].is_null());
    assert!(!missing.to_string().contains("index/view.rs"));
    assert!(!p.join(".weave").exists());
}

#[test]
fn an_exact_operation_can_reach_its_declared_check_and_real_import_without_a_rejected_option() {
    let d = tempdir().unwrap();
    let p = d.path();
    for folder in ["entry", "tests", "zengine"] {
        fs::create_dir(p.join(folder)).unwrap();
    }
    for i in 0..7 {
        fs::write(
            p.join(format!("entry/other{i}.ts")),
            "export function unrelated(){return 0;}",
        )
        .unwrap();
    }
    fs::write(p.join("entry/main.ts"),"import { crop } from '../zengine/area';\nexport function bill(xs:number[]){return crop(xs);}\nexport function preview(){return 1;}\n").unwrap();
    fs::write(
        p.join("zengine/area.ts"),
        "export function crop(values:number[]){return values[0];}\n",
    )
    .unwrap();
    fs::write(p.join("tests/invoice.txt"), "bill even a zero item").unwrap();
    fs::write(p.join("tests/unrelated.txt"), "preview a form").unwrap();
    let supplied=json!({"components":[],"contracts":[
        {"id":"a","kind":"operation","statement":"Preview","at":["entry/main.ts#preview"],"tests":["tests/unrelated.txt"]},
        {"id":"bill","kind":"operation","statement":"Invoice","at":["entry/main.ts#bill"],"tests":["tests/invoice.txt"],"relations":[{"kind":"calls","to":"lookup"}]},
        {"id":"lookup","kind":"operation","statement":"Read","at":["zengine/area.ts#crop"]}
    ]}).to_string();
    let plain = ["scan", "--max-files", "3", "--anchor", "entry/main.ts#bill"];
    let cold = query(p, &plain, "");
    let linked = query(
        p,
        &[&plain[..], &["--from", "-", "--stateless"]].concat(),
        &supplied,
    );
    assert_eq!(linked["coverage"]["files"], 3);
    assert_eq!(linked["status"], "partial");
    assert!(linked["context"]["reconsider"].is_null());
    assert_eq!(
        linked["context"]["contracts"][0]["tests"],
        json!(["tests/invoice.txt"]),
        "{linked}"
    );
    assert!(!linked.to_string().contains("unrelated.txt"));
    let has_link = |v: &Value| {
        v["follow"]
            .as_array()
            .is_some_and(|a| a.iter().any(|e| e["anchor"] == "zengine/area.ts#crop"))
    };
    assert!(!has_link(&cold));
    assert!(has_link(&linked), "{linked}");
    let snapshot = query(p, &["setup"], "")["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    query(
        p,
        &["map", "--from", "-", "--save", "--snapshot", &snapshot],
        &supplied,
    );
    assert!(has_link(&query(p, &plain, "")));
    // Resolving the range to the second declaration must happen before
    // the other declaration's test spends the last file slot.
    let range = ["scan", "--max-files", "3", "--anchor", "entry/main.ts:2"];
    let line = query(p, &range, "");
    assert_eq!(line["snapshot"], linked["snapshot"]);
    assert!(has_link(&line));
    let observation = json!({"snapshot":linked["snapshot"], "at":"zengine/area.ts#crop",
        "via":"entry/main.ts:2", "calls":4});
    let replay = query(
        p,
        &["scan", "--max-files", "3", "--observe"],
        &observation.to_string(),
    );
    assert_eq!(replay["reported"]["calls"], 4);
    assert_eq!(replay["snapshot"], linked["snapshot"]);
    fs::write(
        p.join("entry/main.ts"),
        "export function bill(xs:number[]){return 0;}\n",
    )
    .unwrap();
    let edited = query(p, &plain, "");
    assert!(!has_link(&edited));
    assert_eq!(edited["context"]["contracts"][0]["changed"], 1);
}

#[test]
fn a_complete_declared_route_survives_broad_inputs_and_stale_alternatives() {
    let d = tempdir().unwrap();
    let p = d.path();
    let mut map = project(p);
    let contracts = map["contracts"].as_array_mut().unwrap();
    for i in 0..40 {
        let file = format!("desk/region{i}.sql");
        fs::write(p.join(&file), "select 1;").unwrap();
        let id = format!("region{i}");
        contracts.push(json!({"id":id,"kind":"state","statement":"Regional context","at":[file]}));
        contracts[1]["relations"]
            .as_array_mut()
            .unwrap()
            .push(json!({"kind":"reads","to":id}));
    }
    contracts[0]["when"] = json!([{"config":"mode","any_of":["online"]}]);
    contracts[0]["bounds"] = json!([{"measure":"delay","op":"<=","limit":12,"unit":"ms"}]);
    contracts.push(json!({"id":"mode","kind":"config","statement":"Operating mode"}));
    contracts.push(json!({"id":"inv","kind":"invariant","statement":"Preserve order.","at":["edge/reader.ts#openBatch"]}));
    let fetch = |map: &Value| {
        query(
            p,
            &[
                "scan",
                "--stateless",
                "--max-files",
                "7",
                "--anchor",
                "edge/reader.ts#openBatch",
                "--from",
                "-",
            ],
            &map.to_string(),
        )
    };
    let report = fetch(&map);
    let route = &report["context"]["reconsider"];
    for step in route["steps"].as_array().unwrap() {
        assert_eq!(step["state"], "reported", "{route}");
    }
    assert_eq!(route["peer"]["test"], "checks/view.txt:1", "{route}");
    assert_eq!(route["when"], map["contracts"][0]["when"]);
    assert_eq!(route["bounds"], map["contracts"][0]["bounds"]);
    // The previous copy of an independent reader is no longer present.
    let contracts = map["contracts"].as_array_mut().unwrap();
    contracts.push(
        json!({"id":"zzz","kind":"operation","statement":"Legacy reader",
        "at":["gone/old.rs#old"],"tests":["gone/test.txt:1"],
        "relations":[{"kind":"calls","to":"commit"}]}),
    );
    let stale = fetch(&map);
    let q = &stale["context"]["reconsider"];
    assert_eq!(q["peer"]["id"], "recover", "{q}");
    assert_eq!(q["peer"]["state"], "reported");
    assert_eq!(q["limited"], true);
    assert!(!stale.to_string().contains("gone/old.rs"));
}

#[test]
fn wider_and_tighter_structured_queries_replay_their_own_selection_without_publishing_it() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("a.txt"), "a".repeat(640 * 1024)).unwrap();
    fs::write(p.join("b.txt"), "b".repeat(640 * 1024)).unwrap();
    fs::write(
        p.join("work.ts"),
        "export function choose(x:number){return x+1}\n",
    )
    .unwrap();
    query(p, &["setup"], "");
    let graph = fs::read(p.join(".weave/graph.v1")).unwrap();
    let limited = query(
        p,
        &["scan", "--max-mib", "1", "--anchor", "work.ts#choose"],
        "",
    );
    assert_eq!(limited["coverage"]["scope"]["entry"], "syntax");
    assert_eq!(limited["coverage"]["files"], 2);
    assert_eq!(limited["status"], "partial");
    assert!(
        !limited["coverage"]["reasons"]
            .to_string()
            .contains("sources changed")
    );
    let one = query(
        p,
        &["scan", "--max-files", "1", "--anchor", "work.ts#choose"],
        "",
    );
    assert_eq!(one["coverage"]["files"], 1);
    let current = query(
        p,
        &[
            "scan",
            "--max-mib",
            "128",
            "--max-files",
            "10000",
            "--anchor",
            "work.ts#choose",
        ],
        "",
    );
    assert_eq!(current["coverage"]["files"], 3);
    let sample = json!({"at":"work.ts#choose","calls":3,"snapshot":one["snapshot"]});
    assert_eq!(
        query(
            p,
            &["scan", "--observe", "--max-files", "1"],
            &sample.to_string()
        )["reported"]["calls"],
        3
    );
    let compare = query(
        p,
        &[
            "what-if",
            "--scan",
            "--max-mib",
            "1",
            "--anchor",
            "work.ts#choose",
            "--replace",
            "work.ts",
        ],
        "export function choose(x:number){return x-1}\n",
    );
    assert_eq!(compare["before"]["snapshot"], limited["snapshot"]);
    assert_eq!(compare["after"]["status"], "partial");
    assert_eq!(fs::read(p.join(".weave/graph.v1")).unwrap(), graph);
}

#[test]
fn multiple_objections_keep_their_change_and_order_at_the_display_limit() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let mut map = project(p);
    for i in 0..4 {
        map["contracts"].as_array_mut().unwrap().push(
            json!({"id":format!("rule{i}"),"kind":"decision","statement":"Keep all effects.",
            "alternatives":["a partial record loses the rollback"],
            "relations":[{"kind":"governs","to":"commit"}]}),
        );
    }
    let snap = query(p, &["setup"], "");
    query(
        p,
        &[
            "map",
            "--save",
            "--snapshot",
            snap["snapshot"].as_str().unwrap(),
            "--from",
            "-",
        ],
        &map.to_string(),
    );
    let design = json!({"focus":"alpha","changes":[
        {"id":"alpha","at":"rules/commit.policy:1","needs":["beta"]},
        {"id":"beta","at":"rules/commit.policy:1"}
    ]});
    let review = query(p, &["what-if", "--design", "-"], &design.to_string());
    let items = review["design"]["objections"].as_array().unwrap();
    assert_eq!(items.len(), 8);
    assert_eq!(review["design"]["limited"], true);
    assert!(items[..5].iter().all(|v| v["change"] == "alpha"));
    assert!(items[5..].iter().all(|v| v["change"] == "beta"));
    for (a, b) in items.iter().zip(&items[5..]) {
        assert_eq!(a["decision"], b["decision"]);
        assert_eq!(a["steps"], b["steps"]);
    }
}

#[test]
fn an_upstream_change_reopens_dependent_choices_even_for_an_unwritten_design() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let mut map = project(p);
    let contracts = map["contracts"].as_array_mut().unwrap();
    contracts.push(
        json!({"id":"second","kind":"decision","statement":"Do not serve incomplete views.",
        "alternatives":["rebuild on demand can miss a late write"],
        "when":[{"config":"mode","any_of":["offline"]}],
        "relations":[{"kind":"governs","to":"recover"}]}),
    );
    contracts.push(json!({"id":"mode","kind":"config","statement":"Mode"}));
    // A cycle must not invent extra dependencies. A descriptive relation
    // in the opposite direction does not make a rejection conditional.
    contracts[4]["relations"] =
        json!([{"kind":"reads","to":"layout"},{"kind":"documents","to":"other"}]);
    for i in 0..14 {
        fs::write(p.join(format!("rules/close{i}.txt")), "also here").unwrap();
    }
    let key = "rules/commit.policy:1";
    let report = query(
        p,
        &[
            "scan",
            "--stateless",
            "--max-files",
            "7",
            "--from",
            "-",
            "--anchor",
            key,
        ],
        &map.to_string(),
    );
    let q = &report["context"]["reconsider"];
    assert_eq!(q["decision"], "second", "{report}");
    assert_eq!(q["steps"][0]["at"], "index/view.rs#restore");
    assert_eq!(q["steps"][0]["test"], "checks/view.txt:1");
    assert_eq!(q["steps"][1]["at"], key);
    assert_eq!(q["when"][0]["any_of"][0], "offline");
    assert_eq!(q["limited"], true);
    let snap = query(p, &["setup"], "")["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    query(
        p,
        &["map", "--save", "--snapshot", &snap, "--from", "-"],
        &map.to_string(),
    );
    let run = |target: &str| {
        query(
            p,
            &["what-if", "--max-files", "7", "--design", "-"],
            &json!({"focus":"new_ledger","changes":[
            {"id":"new_ledger","needs":["split"]},{"id":"split","needs":["publish"]},
            {"id":"publish","at":target}]})
            .to_string(),
        )
    };
    let r = run(key);
    let items = r["design"]["objections"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{r}");
    assert_eq!(items[0]["decision"], "second");
    assert_eq!(items[1]["decision"], "batch");
    for item in items {
        assert_eq!(item["change"], "publish");
        let path = item["steps"].as_array().unwrap();
        assert_eq!(path.last().unwrap()["at"], key);
        assert!(path.iter().all(|v| v["state"] == "reported"), "{item}");
    }
    assert!(run("rules/close1.txt:1")["design"]["objections"].is_null());
    fs::write(p.join("rules/commit.policy"), "different guarantee").unwrap();
    assert_eq!(
        run(key)["design"]["objections"][0]["steps"][1]["state"],
        "changed"
    );
    fs::remove_file(p.join("rules/commit.policy")).unwrap();
    let gone = run(key);
    assert!(gone["design"]["objections"].is_null());
    assert_eq!(gone["design"]["unresolved"], json!(["publish"]));
}

#[test]
fn a_changed_policy_and_a_separate_reader_can_each_keep_a_rejection_in_force() {
    let d = tempdir().unwrap();
    let p = d.path();
    let mut doc = project(p);
    let nodes = doc["contracts"].as_array_mut().unwrap();
    nodes[1]["relations"]
        .as_array_mut()
        .unwrap()
        .push(json!({"kind":"reads","to":"limits"}));
    nodes.push(
        json!({"id":"limits","kind":"config","statement":"Current dispatch window.",
        "at":["cutoff.txt:1"],"tests":["checks/limits.txt:1"]}),
    );
    fs::write(p.join("cutoff.txt"), "floor").unwrap();
    fs::write(p.join("checks/limits.txt"), "late dispatch").unwrap();
    let snapshot = query(p, &["setup"], "")["snapshot"]
        .as_str()
        .unwrap()
        .to_owned();
    query(
        p,
        &["map", "--from", "-", "--save", "--snapshot", &snapshot],
        &doc.to_string(),
    );
    let args = [
        "scan",
        "--anchor",
        "edge/reader.ts#openBatch",
        "--max-files",
        "9",
    ];
    fs::write(p.join("cutoff.txt"), "ceiling").unwrap();
    let report = query(p, &args, "");
    let q = &report["context"]["reconsider"];
    assert_eq!(q["peer"]["test"], "checks/view.txt:1");
    let other = q["other"]["steps"].as_array().unwrap().last().unwrap();
    assert_eq!(other["at"], "cutoff.txt:1");
    assert_eq!(other["state"], "changed");
    assert_eq!(other["test"], "checks/limits.txt:1");
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(args)
        .output()
        .unwrap();
    let body = String::from_utf8(out.stdout).unwrap();
    assert!(
        out.status.success()
            && body.contains("checks/view.txt:1")
            && body.contains("checks/limits.txt:1")
            && body.contains("changed"),
        "{body}"
    );
    // Removing the proof must not leave two apparently grounded branches.
    fs::remove_file(p.join("checks/limits.txt")).unwrap();
    let without = query(p, &args, "");
    let q = &without["context"]["reconsider"];
    assert!(q["other"].is_null());
    assert_eq!(q["limited"], true);
    assert!(!q.to_string().contains("checks/limits.txt"));
}

#[test]
fn proposed_ranges_recover_the_same_governing_question_without_broadening_a_missing_symbol() {
    let d = tempdir().unwrap();
    let p = d.path();
    let mut map = project(p);
    let contracts = map["contracts"].as_array_mut().unwrap();
    contracts[0]["when"] = json!([{"config":"transport","any_of":["online"]}]);
    contracts[0]["bounds"] = json!([{"measure":"delay","op":"<=","limit":12,"unit":"ms"}]);
    for (name, kind) in [("transport", "config"), ("delay", "measure")] {
        let path = format!("rules/{name}.txt");
        fs::write(p.join(&path), "active").unwrap();
        contracts.push(
            json!({"id":name,"kind":kind,"statement":"Current setting","at":[format!("{path}:1")]}),
        );
    }
    fs::write(p.join("edge/reader.ts"),
        "export function unused(){return 1;}\nexport function openBatch(n:number){\n    return n;\n}").unwrap();
    let file = p.join("known.json");
    fs::write(&file, map.to_string()).unwrap();
    let review = |at: &str| {
        query(
            p,
            &[
                "what-if",
                "--design",
                "-",
                "--from",
                "known.json",
                "--stateless",
            ],
            &json!({"focus":"change","changes":[{"id":"change","at":at}]}).to_string(),
        )
    };
    let symbol = review("edge/reader.ts#openBatch");
    let q = &symbol["design"]["objections"];
    assert_eq!(q[0]["decision"], "batch");
    for at in [
        "edge/reader.ts:3",
        "edge/reader.ts:3:5",
        "edge/reader.ts#L2-L4",
    ] {
        assert_eq!(review(at)["design"]["objections"], *q, "{at}");
    }
    for at in [
        "edge/reader.ts:1",
        "edge/reader.ts:1-4",
        "edge/reader.ts#unknown",
    ] {
        assert!(review(at)["design"]["objections"].is_null(), "{at}");
    }
    for (at, kind) in [
        ("rules/transport.txt:1", "when"),
        ("rules/delay.txt:1", "bounds"),
    ] {
        let from_scan = query(
            p,
            &[
                "scan",
                "--stateless",
                "--anchor",
                at,
                "--from",
                "known.json",
            ],
            "",
        );
        let question = &from_scan["context"]["reconsider"];
        assert_eq!(question["decision"], "batch");
        assert_eq!(question["steps"][0]["relation"], kind);
        assert_eq!(
            review(at)["design"]["objections"][0]["steps"],
            question["steps"]
        );
    }
}

#[test]
fn a_distant_requirement_can_be_followed_in_either_direction_without_a_six_step_cutoff() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let mut nodes = vec![
        json!({"kind":"decision","id":"choose","statement":"Keep the ledger.",
        "alternatives":["merge would lose audit"],"relations":[{"kind":"governs","to":"stage0"}]}),
    ];
    for i in 0..13 {
        let file = format!("part{i}.sql");
        fs::write(root.join(&file), "select revision").unwrap();
        let rel = if i == 12 {
            json!([])
        } else {
            json!([{"kind":"depends_on","to":format!("stage{}",i+1)}])
        };
        nodes.push(
            json!({"kind":"operation","id":format!("stage{i}"),"at":[format!("{file}:1")],
            "statement":"Check revision","relations":rel}),
        );
    }
    let map = json!({"components":[],"contracts":nodes}).to_string();
    for anchor in ["part0.sql:1", "part12.sql:1"] {
        let r = query(
            root,
            &["scan", "--anchor", anchor, "--from", "-", "--stateless"],
            &map,
        );
        let q = &r["context"]["reconsider"];
        assert_eq!(q["steps"].as_array().unwrap().len(), 13, "{r}");
        assert_eq!(q["steps"][0]["id"], "stage0");
        assert_eq!(q["steps"][12]["at"], "part12.sql:1");
    }
}

#[test]
fn cycles_and_dangling_declarations_do_not_invent_reachable_callers() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let m = project(p)
        .to_string()
        .replace("\"to\":\"commit\"", "\"to\":\"open\"");
    let result = query(
        p,
        &[
            "scan",
            "--anchor",
            "edge/reader.ts#openBatch",
            "--from",
            "-",
            "--stateless",
        ],
        &m,
    );
    assert!(result["context"]["routes"].is_null());
    let q = &result["context"]["reconsider"];
    assert!(q["steps"].as_array().unwrap().len() <= 3);
    assert!(q["peer"].is_null());
    let bad = m.replace("\"to\":\"open\"", "\"to\":\"gone\"");
    assert!(
        query(
            p,
            &[
                "scan",
                "--anchor",
                "edge/reader.ts#openBatch",
                "--from",
                "-",
                "--stateless"
            ],
            &bad
        )["context"]["reconsider"]
            .is_null()
    );
}
