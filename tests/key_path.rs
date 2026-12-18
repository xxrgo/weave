//! Compare short-circuiting one check with avoiding a repeated pass.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
const QUEUE: &str = "import { accepts } from './catalog';\nexport function retain(packets, rules, mode) {\n    return packets.filter(p => accepts(p.type, rules, mode));\n}\n";
const RULES: &str = "export function accepts(tag, source, mode) {\n    return source.filter(r => r.tag === tag && r.enabled && r.mode === mode).length > 0;\n}\n";
fn scan(p: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(["scan", "--stateless", "--json"])
        .args(args)
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(output.status.success());
    serde_json::from_slice(&output.stdout).unwrap()
}
fn linked(r: &Value) -> bool {
    let v = &r["findings"][0];
    v["evidence"].as_array().is_some_and(|ev| {
        [
            "outer_loop",
            "per_item_call",
            "per_item_definition",
            "key_match",
            "demand",
        ]
        .into_iter()
        .all(|role| ev.iter().any(|e| e["role"] == role))
    })
}
#[test]
fn the_caller_can_change_the_first_plan_without_losing_the_inner_requirement() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("queue.js"), QUEUE).unwrap();
    fs::write(p.join("catalog.js"), RULES).unwrap();
    for args in [
        vec![],
        vec!["--path", "queue.js"],
        vec!["--anchor", "queue.js#retain"],
        vec!["--anchor", "catalog.js#accepts"],
        vec!["--anchor", "catalog.js:2"],
        vec!["--anchor", "queue.js:3"],
        vec!["--metric", "time", "--anchor", "catalog.js#accepts"],
    ] {
        let r = scan(p, &args);
        assert!(linked(&r), "{args:?} {r}");
        let h = &r["findings"][0];
        assert_eq!(h["standing"], "question");
        let alt = h["alternative"].as_str().unwrap();
        assert!(alt.contains("group") && alt.contains("short-circuit"));
        assert!(h["objection"].as_str().unwrap().contains("effect"));
        assert!(h["check"].as_str().unwrap().contains("duplicates"));
    }
    fs::remove_file(p.join("queue.js")).unwrap();
    let local = scan(p, &["--anchor", "catalog.js#accepts"]);
    assert_eq!(local["findings"][0]["kind"], "demand");
    assert!(!linked(&local));
}

#[test]
fn filtering_owned_by_the_item_or_deferred_by_another_operation_is_not_a_join() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("catalog.js"), RULES).unwrap();
    for source in [
        QUEUE.replace("p.type, rules", "p.type, p.rules"),
        QUEUE.replace("p.type, rules", "rules, p.type"),
        QUEUE.replace("packets.filter", "packets.subscribe"),
        QUEUE
            .replace("p => accepts", "accepts => accepts")
            .replace("p.type", "accepts.type"),
        QUEUE.replace("p => accepts", "p => () => accepts"),
        QUEUE.replace("./catalog", "./unknown"),
        QUEUE.replace("p => accepts", "p => ext.accepts"),
        QUEUE.replace("p.type, rules, mode", "p.type, rules, p.mode"),
    ] {
        fs::write(p.join("queue.js"), source).unwrap();
        assert!(!linked(&scan(p, &[])));
    }
    fs::write(p.join("queue.js"), QUEUE).unwrap();
    for source in [
        RULES.replace("===", "!=="),
        RULES.replace("&&", "||"),
        RULES.replace("=== tag", "=== 'x'"),
        RULES.replace("source.filter", "tag.filter"),
        RULES.replace("> 0", "> 1"),
        RULES.replace("r.tag", "other.tag"),
    ] {
        fs::write(p.join("catalog.js"), source).unwrap();
        assert!(!linked(&scan(p, &[])));
    }
}
