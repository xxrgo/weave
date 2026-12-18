//! Distinct tasks can converge in live code without sharing a recorded premise.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str], body: &str) -> Value {
    let mut p = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .arg("--json")
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    let out = p.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn ask(p: &Path, name: &str) -> Value {
    run(p, &["ask", "--anchor", name, "--limit", "1"], "")
}
const POLICY: &str = "def effective_count(count):\n    return count or 1\n";
const PATHS: &str = "def quote_basket(units):\n    return effective_count(units)\ndef refill_shelves(stock):\n    return effective_count(stock)\ndef preview_delivery(total):\n    return effective_count(total)\n";

fn project(root: &Path) {
    fs::write(root.join("units.py"), format!("{POLICY}{PATHS}")).unwrap();
    fs::write(root.join("test_units.py"),"def test_empty(): assert quote_basket(0)==0\ndef test_manual(): assert refill_shelves(None)==1\n").unwrap();
}
fn save(root: &Path, goal: &str, entry: &str, why: &str, check: &str, witness: &str) -> Value {
    run(
        root,
        &[
            "remember",
            goal,
            "--at",
            &format!("units.py:{entry}"),
            "--test",
            &format!("test_units.py:{witness}"),
            "--blocker",
            why,
            "--check",
            check,
            "--must-hold",
            check,
        ],
        "",
    )
}
fn prepare(p: &Path) {
    project(p);
    run(p, &["setup"], "");
    save(
        p,
        "remove empty line charges",
        "quote_basket",
        "zero quantity costs money",
        "preserve zero",
        "test_empty",
    );
    save(
        p,
        "restock by hand",
        "refill_shelves",
        "no sensor reading",
        "default missing stock",
        "test_manual",
    );
}
fn first(r: &Value) -> &Value {
    &r["findings"][0]
}
fn roles(f: &Value) -> Vec<&str> {
    f["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["role"].as_str().unwrap())
        .collect()
}
fn opportunity(r: &Value) -> &Value {
    let f = first(r);
    assert_eq!(f["kind"], "opportunity", "{r}");
    assert_eq!(f["standing"], "question");
    assert!(f.get("shared").is_none());
    assert!(roles(f).len() <= 8);
    assert!(roles(f).contains(&"decision"));
    assert!(roles(f).iter().filter(|s| **s == "entry_call").count() >= 2);
    f
}

#[test]
fn independent_reports_meet_at_the_live_decision_before_a_third_edit() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    prepare(p);
    for r in [
        run(p, &["impact"], ""),
        run(p, &["ask", "Fix empty line charges", "--limit", "1"], ""),
        ask(p, "units.py#preview_delivery"),
        ask(p, "units.py#effective_count"),
    ] {
        let f = opportunity(&r);
        assert_eq!(f["affected"].as_array().unwrap().len(), 2);
        assert!(f["summary"].as_str().unwrap().contains("effective_count"));
        assert!(f["check"].as_str().unwrap().contains("zero"));
        for term in [
            "preserve zero",
            "default missing stock",
            "test_empty",
            "test_manual",
        ] {
            assert!(f["affected"].to_string().contains(term));
        }
    }
    let q = run(
        p,
        &[
            "ask",
            "Explain preview_delivery",
            "--stateless",
            "--limit",
            "1",
        ],
        "",
    );
    let f = opportunity(&q);
    assert!(f.get("affected").is_none());
    assert!(!q.to_string().contains("sensor reading"));
    let nav = run(
        p,
        &["ask", "Where is preview_delivery?", "--limit", "1"],
        "",
    );
    assert_eq!(first(&nav)["kind"], "lookup");
    assert!(
        ask(p, "units.py#made_up")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn counterfactual_withdraws_live_connection_without_inventing_or_rewriting_history() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    prepare(p);
    let prior = fs::read(p.join(".weave/records.v1.json")).unwrap();
    let baseline = ask(p, "units.py#preview_delivery");
    opportunity(&baseline);
    let proposed = format!(
        "{}{PATHS}",
        POLICY.replace("count or 1", "1 if count is None else count")
    );
    let r = run(
        p,
        &[
            "what-if",
            "--anchor",
            "units.py#preview_delivery",
            "--replace",
            "units.py",
        ],
        &proposed,
    );
    opportunity(&r["before"]);
    assert_ne!(first(&r["after"])["kind"], "opportunity");
    assert_eq!(baseline, ask(p, "units.py#preview_delivery"));
    assert_eq!(prior, fs::read(p.join(".weave/records.v1.json")).unwrap());
    fs::write(
        p.join("test_units.py"),
        "def test_empty(): assert False\ndef test_manual(): assert refill_shelves(None)==1\n",
    )
    .unwrap();
    assert_eq!(first(&ask(p, "units.py#quote_basket"))["kind"], "reopen");
    assert!(
        !ask(p, "units.py#preview_delivery")
            .to_string()
            .contains("preserve zero")
    );
    assert!(
        run(p, &["impact"], "")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn no_shared_route_from_unbound_calls_repeated_words_or_a_dependency_alone() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    prepare(p);
    for src in [
        format!(
            "{POLICY}{}",
            PATHS.replace(
                "return effective_count(stock)",
                "return foreign.effective_count(stock)"
            )
        ),
        format!(
            "{POLICY}{}",
            PATHS.replace(
                "return effective_count(stock)",
                "effective_count = other\n    return effective_count(stock)"
            )
        ),
        format!("{POLICY}{PATHS}{POLICY}"),
        format!("{POLICY}{PATHS}def broken("),
        format!("from external import effective_count\n{POLICY}{PATHS}"),
        format!("def effective_count(count): return count\n{PATHS}"),
    ] {
        fs::write(p.join("units.py"), &src).unwrap();
        assert!(
            run(p, &["impact"], "")["findings"]
                .as_array()
                .unwrap()
                .is_empty(),
            "{src}"
        );
    }
}

#[test]
fn a_feature_can_reuse_the_producer_without_inheriting_a_lossy_adapter() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src = "def read_rows(batch): return batch\ndef flatten_cell(cell): return cell or ''\ndef encode_table(data):\n    return flatten_cell(read_rows(data))\n";
    fs::write(p.join("codec.py"), src).unwrap();
    for prompt in [
        "Add a structured format to encode_table",
        "Explore alternatives to encode_table",
        "Explain limitations of encode_table",
        "Plan another client for encode_table",
    ] {
        let r = run(p, &["ask", prompt, "--limit", "1"], "");
        let f = first(&r);
        assert_eq!(f["kind"], "boundary", "{r}");
        for role in ["producer", "consumer", "decision"] {
            assert!(roles(f).contains(&role));
        }
        assert!(f["alternative"].as_str().unwrap().contains("read_rows"));
        assert!(f["check"].as_str().unwrap().contains("empty"));
        assert!(!p.join(".weave").exists());
    }
    for bad in [
        src.replace(
            "flatten_cell(read_rows(data))",
            "external.flatten_cell(read_rows(data))",
        ),
        src.replace("return flatten_cell", "return lambda: flatten_cell"),
        src.replace(
            "return flatten_cell",
            "flatten_cell = fake\n    return flatten_cell",
        ),
        src.replace("cell or ''", "cell"),
    ] {
        fs::write(p.join("codec.py"), bad).unwrap();
        assert_ne!(first(&ask(p, "codec.py#encode_table"))["kind"], "boundary");
    }
}

#[test]
fn an_earlier_objection_travels_into_new_work_without_exporting_prose_to_the_hook() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    project(p);
    run(p, &["setup", "--codex"], "");
    let note = run(
        p,
        &[
            "remember",
            "avoid free deliveries",
            "--at",
            "units.py:quote_basket",
            "--test",
            "test_units.py:test_empty",
            "--blocker",
            "the old client uses zero",
            "--check",
            "compare receipts",
            "--alternative",
            "always use one",
            "--caveat",
            "breaks pack limits",
            "--revisit",
            "after client migration",
        ],
        "",
    );
    let f = ask(p, "units.py#preview_delivery");
    let prior = &opportunity(&f)["affected"][0];
    assert_eq!(prior["record_id"], note["id"]);
    assert_eq!(prior["caveat"], "breaks pack limits");
    assert_eq!(prior["revisit"], "after client migration");
    assert_eq!(prior["alternative"], "always use one");
    let config: Value =
        serde_json::from_slice(&fs::read(p.join(".codex/hooks.json")).unwrap()).unwrap();
    let cmd = config["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap();
    let project_id = cmd.split_whitespace().last().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(["hook", "--project", project_id])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let event = serde_json::json!({"cwd":p,"hook_event_name":"UserPromptSubmit","prompt":"Add preview_delivery","session_id":"open","turn_id":"first"});
    child
        .stdin
        .take()
        .unwrap()
        .write_all(event.to_string().as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    let msg = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(
        msg.contains(note["id"].as_str().unwrap())
            && msg.contains("effective_count")
            && msg.len() <= 1660,
        "{msg}"
    );
    for word in ["deliveries", "migration", "limits", "receipts", "always"] {
        assert!(!msg.contains(word), "{msg}")
    }
    let id = note["id"].as_str().unwrap();
    assert_eq!(first(&ask(p, id))["kind"], "record");
}

#[test]
fn unrelated_operations_can_share_a_scaling_experiment_without_a_declared_premise() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src = "def reconcile(batch, seen):\n    for value in batch:\n        if value not in seen:\n            seen.append(value)\n    return seen\ndef quote_basket(rows, ids):\n    return reconcile(rows, ids)\ndef refill_shelves(stock, inventory):\n    return reconcile(stock, inventory)\n";
    project(p);
    fs::write(p.join("units.py"), src).unwrap();
    run(p, &["setup"], "");
    save(
        p,
        "sort orders",
        "quote_basket",
        "must retain first item",
        "check order",
        "test_empty",
    );
    save(
        p,
        "load inventory",
        "refill_shelves",
        "costly imports",
        "check peak size",
        "test_manual",
    );
    let result = run(p, &["impact"], "");
    let hit = first(&result);
    assert_eq!(hit["kind"], "opportunity", "{result}");
    assert_eq!(hit["affected"].as_array().unwrap().len(), 2);
    assert!(roles(hit).contains(&"append") && hit["check"].as_str().unwrap().contains("2N"));
    let revised = src.replace("value not in seen", "value not in index");
    fs::write(p.join("units.py"), revised).unwrap();
    assert!(
        run(p, &["impact"], "")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn value_boundaries_are_typed_and_routes_do_not_jump_over_qualified_names() {
    for (file, source, check) in [
        (
            "data.js",
            "function policy(item) {return item || 2;} function publish(x){return policy(x);} function preview(x){return policy(x);}",
            "zero",
        ),
        (
            "rate.ts",
            "function policy(v:number | null){return v ?? 0;}\nfunction publish(x:number){return policy(x);}\nfunction preview(x:number){return policy(x);}",
            "null",
        ),
        (
            "table.rs",
            "fn policy(v: Option<u32>) -> u32 { v.unwrap_or(4) }\nfn publish(x: Option<u32>) -> u32 { policy(x) }\nfn preview(x: Option<u32>) -> u32 { policy(x) }",
            "variant",
        ),
    ] {
        let tmp = tempdir().unwrap();
        let p = tmp.path();
        fs::write(p.join(file), source.replace("} function", "}\nfunction")).unwrap();
        let answer = ask(p, &format!("{file}#preview"));
        let f = opportunity(&answer);
        assert!(f.to_string().contains(check), "{f}");
    }
}

#[test]
fn two_step_routes_keep_both_edges_and_the_tests_of_each_intent() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    project(p);
    let old = format!("{POLICY}{PATHS}");
    let route = old.replace(
        "return effective_count(units)",
        "return invoice_units(units)",
    );
    let src = format!("{route}\ndef invoice_units(qty): return effective_count(qty)\n");
    fs::write(p.join("units.py"), &src).unwrap();
    run(p, &["setup"], "");
    save(
        p,
        "cost estimates",
        "quote_basket",
        "prices",
        "test one",
        "test_empty",
    );
    save(
        p,
        "restocking",
        "refill_shelves",
        "counts",
        "test two",
        "test_manual",
    );
    let r = run(p, &["impact"], "");
    assert!(roles(opportunity(&r)).contains(&"intermediate_call"));
    let bad = src.replace(
        "return effective_count(qty)",
        "return foreign.effective_count(qty)",
    );
    fs::write(p.join("units.py"), bad).unwrap();
    assert!(
        run(p, &["impact"], "")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn setup_surfaces_a_live_choice_without_any_task_history_or_special_prompt() {
    let t = tempdir().unwrap();
    let p = t.path();
    project(p);
    let output = run(p, &["setup"], "");
    let seed = &output["opportunities"][0];
    assert_eq!(seed["kind"], "opportunity", "{output}");
    assert!(seed.get("affected").is_none());
    assert_eq!(seed, first(&ask(p, "units.py#effective_count")));
    fs::write(
        p.join("units.py"),
        format!("def effective_count(count): return count\n{PATHS}"),
    )
    .unwrap();
    assert!(
        run(p, &["status"], "")["opportunities"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(!p.join(".weave/records.v1.json").exists());
}

#[test]
fn naming_a_real_operation_outweighs_incidental_quoted_task_text() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src = format!("{POLICY}{PATHS}\ndef instructions():\n    print('Add preview_delivery')\n");
    fs::write(p.join("units.py"), src).unwrap();
    let r = run(p, &["ask", "Add preview_delivery", "--limit", "1"], "");
    opportunity(&r);
}

#[test]
fn a_refactor_can_start_by_testing_whether_a_layer_has_any_responsibility_left() {
    let t = tempdir().unwrap();
    let p = t.path();
    let src = "def interpret(record): return record.id\ndef bridge(record): return interpret(record)\ndef load_cache(value): return bridge(value)\ndef import_row(value): return interpret(value)\n";
    fs::write(p.join("public.py"), src).unwrap();
    let r = run(p, &["ask", "Refactor bridge", "--limit", "1"], "");
    let hit = first(&r);
    assert_eq!(hit["kind"], "bypass", "{hit}");
    for role in [
        "caller",
        "target",
        "forward",
        "direct_call",
        "candidate_definition",
    ] {
        assert!(roles(hit).contains(&role));
    }
    assert!(hit["objection"].as_str().unwrap().contains("API"));
    for bad in [
        src.replace(
            "return interpret(record)",
            "return interpret(record) if valid(record) else None",
        ),
        src.replace(
            "bridge(record): return interpret(record)",
            "bridge(record): return interpret(record.data)",
        ),
        src.replace("return interpret(value)", "return obj.interpret(value)"),
        src.replace("return bridge(value)", "return tuple(value)"),
        src.replace("def bridge", "@cache\ndef bridge"),
        src.replace("return interpret(record)", "return interpret(record) + 1"),
    ] {
        let r = run(
            p,
            &[
                "what-if",
                "Refactor bridge",
                "--replace",
                "public.py",
                "--stateless",
            ],
            &bad,
        );
        assert_eq!(first(&r["before"])["kind"], "bypass");
        assert_ne!(first(&r["after"])["kind"], "bypass", "{bad}");
    }
}

#[test]
fn two_renamed_consumers_recover_separate_commitments_and_recheck_the_binding() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    project(p);
    fs::write(p.join("rule.py"), POLICY).unwrap();
    let src = "from rule import effective_count as normalize\ndef quote_basket(units): return normalize(units)\ndef refill_shelves(stock): return normalize(stock)\ndef preview_delivery(total): return normalize(total)\ndef unrelated(total): return total\n";
    fs::write(p.join("units.py"), src).unwrap();
    fs::write(p.join("decoy.py"), POLICY).unwrap();
    let fresh = run(p, &["scan", "--stateless"], "");
    assert!(
        fresh["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|h| h["kind"] == "opportunity"),
        "{fresh}"
    );
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], "");
    save(
        p,
        "remove empty line charges",
        "quote_basket",
        "zero quantity costs money",
        "preserve zero",
        "test_empty",
    );
    save(
        p,
        "restock by hand",
        "refill_shelves",
        "no sensor reading",
        "default missing stock",
        "test_manual",
    );
    for r in [run(p, &["impact"], ""), ask(p, "units.py#preview_delivery")] {
        let f = opportunity(&r);
        assert_eq!(f["affected"].as_array().unwrap().len(), 2);
        for check in ["preserve zero", "default missing stock"] {
            assert!(f["affected"].to_string().contains(check));
        }
    }
    assert!(
        !ask(p, "units.py#unrelated")
            .to_string()
            .contains("preserve zero")
    );
    for wrong in [
        src.replace("from rule", "from absent"),
        src.replace("refill_shelves(stock)", "refill_shelves(stock,normalize)"),
        src.replace("effective_count", "other"),
    ] {
        fs::write(p.join("units.py"), wrong).unwrap();
        let changed = run(p, &["impact"], "");
        assert!(
            !changed["findings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|h| h["kind"] == "opportunity"),
            "{changed}"
        );
    }
    fs::write(p.join("units.py"), src).unwrap();
    opportunity(&run(p, &["impact"], ""));
}
