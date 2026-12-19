mod support;
use std::{fs, path::Path};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str], success: bool) -> String {
    let out = support::authorized()
        .current_dir(root)
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{args:?} {out:?}");
    String::from_utf8(out.stdout).unwrap()
}

#[test]
fn ordinary_scan_reopens_only_live_checks() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let ok = |a: &[&str]| run(p, a, true);
    let store = |body: &str| {
        fs::write(
            p.join("store.py"),
            format!("def batch(keys): return {body}\n"),
        )
        .unwrap()
    };
    store("sorted(set(keys))");
    fs::write(
        p.join("export.py"),
        "def export(keys): return [read(k) for k in keys]\n",
    )
    .unwrap();
    fs::write(p.join("oracle.py"), "assert export([2,1,2]) == [2,1,2]\n").unwrap();
    let scan = ["scan", "--anchor", "export.py#export", "--revisit"];
    let stateless = ["scan", "--anchor", "export.py#export", "--stateless"];
    ok(&stateless);
    assert!(!p.join(".weave").exists());
    ok(&["setup", "--instructions"]);
    let save = |option: &str| {
        let receipt: serde_json::Value = serde_json::from_str(&ok(&[
            "remember",
            "reduce reads",
            "--intent-id",
            "export",
            "--at",
            "export.py:export",
            "--alternative",
            option,
            "--alternative-at",
            "store.py:batch",
            "--blocker",
            "drops duplicates",
            "--revisit",
            "preserves order and duplicates",
            "--test",
            "oracle.py",
            "--check",
            "compare exact output",
            "--json",
        ]))
        .unwrap();
        receipt["id"].as_str().unwrap().to_owned()
    };
    let old = save("old idea");
    let id = save("batch reads");
    assert_eq!(id, save("batch reads"));
    assert!(ok(&scan[..3]).contains("batch reads"));
    let graph = p.join(".weave/graph.v1");
    let before = fs::read(&graph).unwrap();
    fs::write(p.join("prefs.py"), "mode=1").unwrap();
    assert!(!ok(&stateless).contains("batch reads"));
    assert_eq!(before, fs::read(graph).unwrap());
    run(
        p,
        &[
            "scan",
            "--stateless",
            "--revisit",
            "--anchor",
            "export.py#export",
        ],
        false,
    );
    assert!(!ok(&scan).contains("batch reads"));
    fs::write(p.join("theme.py"), "color='red'").unwrap();
    assert!(!ok(&scan).contains("batch reads"));
    store("sorted(keys)");
    let out = ok(&scan);
    assert!(
        out.contains("batch reads") && out.contains("store.py") && !out.contains("old idea"),
        "{out}"
    );
    assert_eq!(out, ok(&scan));
    assert!(!ok(&["scan", "--revisit", "--anchor", "theme.py:1"]).contains("batch reads"));
    let snapshot = || {
        serde_json::from_str::<serde_json::Value>(&ok(&[
            "scan",
            "--anchor",
            "export.py#export",
            "--revisit",
            "--json",
        ]))
        .unwrap()["snapshot"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let before = snapshot();
    ok(&[
        "recheck",
        &id,
        "--snapshot",
        &before,
        "--failed",
        "order differs",
    ]);
    assert!(ok(&scan).contains("batch reads"));
    store("list(keys)");
    run(
        p,
        &[
            "recheck",
            &id,
            "--snapshot",
            &before,
            "--passed",
            "outputs equal",
        ],
        false,
    );
    assert!(ok(&scan).contains("batch reads"));
    ok(&[
        "recheck",
        &id,
        "--snapshot",
        &snapshot(),
        "--passed",
        "outputs equal",
    ]);
    assert!(!ok(&scan).contains("batch reads"));
    store("list(set(keys))");
    assert!(ok(&scan).contains("batch reads"));
    fs::remove_file(p.join("store.py")).unwrap();
    let partial = ok(&scan);
    assert!(
        partial.contains("unresolved") && !partial.contains("batch reads"),
        "{partial}"
    );
    ok(&["forget", &old]);
    ok(&["forget", &id]);
    assert!(!ok(&["memories", "--json"]).contains("batch reads"));
    assert!(
        !fs::read_to_string(p.join(".weave/rechecks.v1.json"))
            .unwrap()
            .contains(&id)
    );
}
