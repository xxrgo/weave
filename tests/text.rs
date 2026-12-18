//! Language coverage only claimed at the precision the source can support.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn files(root: &Path, source: &str, test: &str, ext: &str) {
    fs::create_dir_all(root.join("src")).unwrap();
    fs::create_dir_all(root.join("tests")).unwrap();
    fs::write(root.join(format!("src/write.{ext}")), source).unwrap();
    fs::write(root.join(format!("tests/write_test.{ext}")), test).unwrap();
}

#[test]
fn unknown_extension_anchor_includes_test_occurrence_and_refreshes_without_grammar() {
    let d = tempdir().unwrap();
    let root = d.path();
    files(
        root,
        "send SAVE_CONFLICT\n",
        "expect SAVE_CONFLICT\n",
        "birch",
    );
    let task = [
        "ask",
        "Find SAVE_CONFLICT",
        "--anchor",
        "SAVE_CONFLICT",
        "--limit",
        "1",
    ];
    let first = run(root, &task);
    assert_eq!(first["coverage"]["files"], 2);
    assert_eq!(first["coverage"]["text_files"], 2);
    assert_eq!(first["coverage"]["syntax_files"], 0);
    assert_eq!(first["status"], "partial");
    let f = &first["findings"][0];
    assert_eq!(f["kind"], "text");
    assert_eq!(f["standing"], "observed");
    let ev = f["evidence"].as_array().unwrap();
    assert_eq!(ev.len(), 2);
    assert_eq!(ev[0]["path"], "src/write.birch");
    assert_eq!(ev[0]["line"], 1);
    assert_eq!(ev[0]["column"], 6);
    assert_eq!(ev[1]["path"], "tests/write_test.birch");
    assert_eq!(ev[1]["line"], 1);
    assert!(ev.iter().all(|e| e["basis"] == "text"
        && e["symbol"] == ""
        && e["role"].as_str().unwrap().contains("occurrence")));
    assert!(f["objection"].as_str().unwrap().contains("execution"));
    assert_eq!(run(root, &["setup"])["snapshot"], first["snapshot"]);
    let fresh = run(root, &task);
    assert_eq!(first["findings"], fresh["findings"]);
    fs::write(root.join("src/write.birch"), "send SAVE_OVERFLOW\n").unwrap();
    let changed = run(root, &task);
    assert_ne!(changed["snapshot"], fresh["snapshot"]);
    assert_eq!(
        changed["findings"][0]["evidence"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        run(root, &["ask", "Find SAVE_CONFLICT", "--stateless"])["findings"],
        changed["findings"]
    );
    fs::write(root.join("src/probe.py"), "def cue(): pass\n").unwrap();
    let mixed = run(root, &task);
    assert_eq!(mixed["coverage"]["syntax_files"], 1);
    assert_eq!(mixed["coverage"]["text_files"], 2);
    assert_eq!(
        mixed["findings"][0]["evidence"][0]["path"],
        "tests/write_test.birch"
    );
    assert_eq!(
        run(root, &["ask", "where is cue"])["findings"][0]["evidence"][0]["symbol"],
        "cue"
    );
}

#[test]
fn cpp_sources_and_headers_supply_exact_paths_labels_and_literal_contrasts() {
    let d = tempdir().unwrap();
    let root = d.path();
    files(
        root,
        "#include \"write.hpp\"\n// @label commit-boundary\nthrow \"quota exhausted\";\n",
        "expect(\"quota exhausted\");\n",
        "cpp",
    );
    fs::write(root.join("src/write.hpp"), "int store_data();\n").unwrap();
    let path = run(root, &["ask", "Where is src/write.hpp?"]);
    assert_eq!(path["findings"][0]["evidence"][0]["path"], "src/write.hpp");
    assert_eq!(path["findings"][0]["evidence"][0]["role"], "file");
    let label = run(root, &["ask", "inspect", "--anchor", "commit-boundary"]);
    assert_eq!(label["findings"][0]["evidence"][0]["line"], 2);
    assert_eq!(label["findings"][0]["evidence"][0]["role"], "label");
    let literal = run(root, &["ask", "Why do I see 'quota exhausted'?"]);
    assert_eq!(
        literal["findings"][0]["evidence"].as_array().unwrap().len(),
        2
    );
    assert_eq!(literal["status"], "partial");
    assert_eq!(literal["coverage"]["files"], 3);
    let none = run(root, &["ask", "unrelated", "--anchor", "not_a_match"]);
    assert!(none["findings"].as_array().unwrap().is_empty());
    assert_eq!(none["status"], "partial");
    fs::write(root.join("src/write.cpp"), "void convert() {}").unwrap();
    assert!(
        run(root, &["ask", "Find convertor", "--anchor", "convertor"])["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn unknown_inputs_cannot_expose_ignored_binary_secret_or_incidental_text() {
    let d = tempdir().unwrap();
    let r = d.path();
    fs::write(r.join(".gitignore"), "hidden/\n").unwrap();
    for rel in [
        "hidden/fixture.juniper",
        "vendor/a.juniper",
        "generated/index.juniper",
        "secrets.txt",
        "private.key",
        "api.env",
        "credentials.json",
        ".env",
        "vault.pem",
        "items.zip",
        "unrelated.log",
        "dump.bak",
        "backup/file.old",
    ] {
        let p = r.join(rel);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, "ONLY_IN_PRIVATE_INPUT").unwrap();
    }
    fs::write(r.join("binary.weird"), b"ONLY_IN_PRIVATE_INPUT\0x").unwrap();
    fs::write(
        r.join("settings.weird"),
        "api_key = ONLY_IN_PRIVATE_INPUT\n",
    )
    .unwrap();
    fs::write(
        r.join("ordinary.weird"),
        "log SAFE_SIGNAL DO_NOT_ECHO_THIS_LINE\n",
    )
    .unwrap();
    let v = run(
        r,
        &[
            "ask",
            "Find ONLY_IN_PRIVATE_INPUT",
            "--anchor",
            "ONLY_IN_PRIVATE_INPUT",
        ],
    );
    assert!(v["findings"].as_array().unwrap().is_empty(), "{v}");
    let v = run(r, &["ask", "Find SAFE_SIGNAL"]);
    assert_eq!(v["findings"][0]["evidence"][0]["path"], "ordinary.weird");
    assert!(!v.to_string().contains("DO_NOT_ECHO"));
    run(r, &["setup"]);
    let cache = fs::read(r.join(".weave/graph.v1")).unwrap();
    assert!(!String::from_utf8_lossy(&cache).contains("DO_NOT_ECHO"));
}
