//! Source context is a separate, explicitly requested part of a local report.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn query(root: &Path, options: &[&str]) -> String {
    let output = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(["scan", "--anchor", "checkout.py#book_shipping"])
        .args(options)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn payload(html: &str) -> Value {
    let data = html
        .split_once(r#"<script id="weave-data" type="application/json">"#)
        .unwrap()
        .1;
    let raw = data.split_once("</script>").unwrap().0;
    assert!(!raw.contains('<'));
    serde_json::from_str(raw).unwrap()
}

#[test]
fn excerpts_follow_the_validated_scan_and_leave_default_output_alone() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path();
    let source = include_str!("../examples/parcels/checkout.py").replace(
        "ACCOUNT_REQUIRED",
        "NEARBY </script><script>unsafe()</script>",
    );
    fs::write(root.join("checkout.py"), &source).unwrap();
    fs::write(
        root.join("rates.py"),
        include_str!("../examples/parcels/rates.py"),
    )
    .unwrap();
    fs::write(root.join("uncited.py"), "# unrelated input").unwrap();
    fs::write(root.join(".env"), "NEVER_SHARE=excluded").unwrap();
    let bare = payload(&query(root, &["--stateless", "--html"]));
    assert!(bare.get("excerpts").is_none());
    let report: Value = serde_json::from_str(&query(root, &["--stateless", "--json"])).unwrap();
    assert_eq!(bare["reports"][0]["report"], report);
    let checked = payload(&query(root, &["--stateless", "--html", "--include-source"]));
    assert_eq!(bare["reports"], checked["reports"]);
    let lines = checked["excerpts"].as_array().unwrap();
    assert!(!lines.is_empty() && lines.len() <= 64);
    assert!(checked["excerpts"].to_string().contains("NEARBY </script>"));
    assert!(!checked["excerpts"].to_string().contains("unrelated input"));
    assert!(!checked["excerpts"].to_string().contains("NEVER_SHARE"));
    for excerpt in lines {
        assert_eq!(excerpt["snapshot"], report["snapshot"]);
        let text = fs::read_to_string(root.join(excerpt["path"].as_str().unwrap())).unwrap();
        assert_eq!(
            excerpt["digest"],
            blake3::hash(text.as_bytes()).to_hex().as_str()
        );
        let start = excerpt["start"].as_u64().unwrap() as usize;
        let values = excerpt["lines"].as_array().unwrap();
        assert!((1..=7).contains(&values.len()));
        for (i, line) in values.iter().enumerate() {
            assert_eq!(line, text.lines().nth(start - 1 + i).unwrap());
        }
    }
    assert!(!root.join(".weave").exists());
    assert!(
        Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(root)
            .arg("setup")
            .output()
            .unwrap()
            .status
            .success()
    );
    let prepared = payload(&query(root, &["--html", "--include-source"]));
    assert_eq!(prepared["excerpts"], checked["excerpts"]);
    fs::write(
        root.join("checkout.py"),
        source.replace("NEARBY", "AFTER_EDIT"),
    )
    .unwrap();
    let latest = payload(&query(root, &["--html", "--include-source"]));
    assert!(latest["excerpts"].to_string().contains("AFTER_EDIT"));
    assert!(!latest["excerpts"].to_string().contains("NEARBY"));
}

#[test]
fn unsupported_outputs_reject_source_inclusion() {
    let work = tempfile::tempdir().unwrap();
    for args in [
        vec!["scan", "--json"],
        vec!["scan"],
        vec!["map", "--html"],
        vec!["setup"],
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(work.path())
            .args(args)
            .arg("--include-source")
            .output()
            .unwrap();
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
    }
    assert!(!work.path().join(".weave").exists());
}
