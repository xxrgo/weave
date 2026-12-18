//! Structured inputs, no executable search path or external project services.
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
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn scan(p: &Path, entry: &str) -> Value {
    run(p, &["scan", "--anchor", entry, "--limit", "1"], "")["findings"][0].clone()
}

fn has(hit: &Value, role: &str) -> bool {
    hit["evidence"]
        .as_array()
        .is_some_and(|e| e.iter().any(|item| item["role"] == role))
}
fn question(p: &Path, a: &str) -> Value {
    run(p, &["scan", "--stateless", "--anchor", a], "")["findings"][0].clone()
}

#[test]
fn final_operations_across_files() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let a = "a.ts#first";
    let src = "export function first(v: Box) {\n const b=copy(v);\n b.pack(10, 20);\n return b;\n}";
    let other =
        "export function second(v: Box) {\n const c=copy(v);\n c.pack(10, 20);\n return c;\n}";
    fs::write(p.join("a.ts"), src).unwrap();
    fs::write(p.join("b.ts"), other.replace("return c", "return v")).unwrap();
    assert_ne!(question(p, a)["kind"], "parallel_result");
    fs::write(p.join("b.ts"), other).unwrap();
    let hit = question(p, a);
    assert_eq!(hit["kind"], "parallel_result", "{hit}");
    assert!(has(&hit, "peer_call"));
    assert_eq!(hit, scan(p, a));
    assert_eq!(question(p, "a.ts:3")["kind"], "parallel_result");
    let change = src.replace("10, 20", "10, 21");
    let preview = run(
        p,
        &["what-if", "--scan", "--anchor", a, "--replace", "a.ts"],
        &change,
    );
    assert_eq!(
        preview["challenges"][0]["reason"], "other_result",
        "{preview}"
    );
    fs::write(p.join("a.ts"), change).unwrap();
    assert_ne!(scan(p, a)["kind"], "parallel_result");
}
#[test]
fn distinct_passes() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let src = "fn verify(set: &Set, y: i32) -> bool {\n for x in &set.items { if !valid(x,y) {return false;} }\n if y==0 {return true;}\n for x in &set.items { if accepts(x,y) {return true;} }\n false\n}";
    let a = "a.rs#verify";
    fs::write(p.join("a.rs"), src).unwrap();
    let hit = question(p, a);
    assert_eq!(hit["kind"], "separate_passes", "{hit}");
    assert_eq!(hit, scan(p, a));
    fs::write(p.join("a.rs"), src.replacen("items", "others", 1)).unwrap();
    assert_ne!(scan(p, a)["kind"], "separate_passes");
}

#[test]
fn broad_scan_compares_producers_before_ranking() {
    let d = tempdir().unwrap();
    let p = d.path();
    let src = "class Catalog {
 collect(q) {
 const rows=[]
 this.items.forEach(x=>rows.push(score(x,q)))
 return rows
 }
 other(q) { return [] }
 list(q,k) {
 let rows = q ? this.collect(q) : this.other(q)
 weight(rows)
 rows.sort(compare)
 return rows.slice(0,k)
 }
 }";
    fs::write(p.join("catalog.js"), src).unwrap();
    let first = run(p, &["scan", "--stateless"], "")["findings"][0].clone();
    assert_eq!(first["kind"], "ranked_prefix", "{first}");
    assert!(
        has(&first, "producer_call") && has(&first, "materialization"),
        "{first}"
    );
    assert_eq!(scan(p, "catalog.js#Catalog::list")["kind"], first["kind"]);
    let limited = src.replace("rows.sort(compare)", "bounded(rows,k)");
    let compare = |text: &str| {
        run(
            p,
            &[
                "what-if",
                "--scan",
                "--anchor",
                "catalog.js#Catalog::list",
                "--replace",
                "catalog.js",
            ],
            text,
        )
    };
    let proposal = compare(&limited);
    assert_eq!(
        proposal["challenges"][0]["reason"], "producer_remains",
        "{proposal}"
    );
    assert_eq!(
        compare(&limited.replace("\n", "\r\n"))["challenges"][0]["reason"],
        "producer_remains"
    );
    for changed in [
        limited.replace("this.collect(q)", "this.other(q)"),
        limited.replace("score(x,q)", "fast(x,q)"),
        limited.replace("class Catalog", "class Another"),
    ] {
        assert_ne!(
            compare(&changed)["challenges"][0]["reason"],
            "producer_remains"
        );
    }
    for edit in ["different.slice(0,k)", "rows.slice(1,k)", "rows.slice(0)"] {
        fs::write(p.join("catalog.js"), src.replace("rows.slice(0,k)", edit)).unwrap();
        assert_ne!(run(p, &["scan"], "")["findings"][0]["kind"], first["kind"]);
    }
}
