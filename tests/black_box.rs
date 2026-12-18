//! Black-box tests for `weave ask` driven only through the public CLI contract.

use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use tempfile::TempDir;

const STATUSES: [&str; 3] = ["found", "no_match", "partial"];

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

fn fixture(files: &[(&str, &str)]) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    for (rel, body) in files {
        write(dir.path(), rel, body);
    }
    dir
}

fn run(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .output()
        .expect("spawn weave")
}

fn ask_raw(root: &Path, task: &str, extra: &[&str]) -> Output {
    let root = root.to_str().unwrap();
    let mut args = vec!["ask", task, "--root", root, "--stateless", "--json"];
    args.extend_from_slice(extra);
    run(&args)
}

/// Runs a request that must succeed, checks the envelope and groundedness of
/// every evidence item, and returns the parsed object.
fn ask(root: &Path, task: &str, extra: &[&str]) -> Value {
    let out = ask_raw(root, task, extra);
    assert!(
        out.status.success(),
        "expected success, got {:?}; stderr: {}",
        out.status,
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8(out.stdout).expect("utf8 stdout");
    let v: Value = serde_json::from_str(text.trim()).expect("stdout is a single JSON value");
    assert!(v.is_object(), "stdout must be a JSON object");
    assert_eq!(v["schema"], 1);
    let status = v["status"].as_str().expect("status string");
    assert!(STATUSES.contains(&status), "unexpected status {status}");
    assert!(v["coverage"]["files"].is_number());
    assert!(v["coverage"]["reasons"].is_array());
    let findings = v["findings"].as_array().expect("findings array");
    if status == "no_match" {
        assert!(findings.is_empty(), "no_match must have no findings");
    }
    for f in findings {
        assert!(f["kind"].is_string());
        for key in ["summary", "alternative", "objection", "check"] {
            assert!(f[key].is_string(), "finding field {key} must be a string");
        }
        for e in f["evidence"].as_array().expect("evidence array") {
            let path = e["path"].as_str().expect("evidence path");
            assert!(
                !path.contains('\\') && !path.starts_with('/') && !path.contains(':'),
                "path must be relative with forward slashes: {path}"
            );
            assert!(
                !path.split('/').any(|c| c == ".."),
                "path escapes root: {path}"
            );
            let file = root.join(path);
            assert!(file.is_file(), "evidence path does not exist: {path}");
            let line = e["line"].as_u64().expect("evidence line");
            let count = fs::read_to_string(&file).unwrap().lines().count() as u64;
            assert!(
                line >= 1 && line <= count,
                "line {line} out of range in {path}"
            );
            assert!(e["role"].is_string());
        }
    }
    v
}

fn line_of(root: &Path, rel: &str, needle: &str) -> u64 {
    let text = fs::read_to_string(root.join(rel)).unwrap();
    text.lines()
        .position(|l| l.contains(needle))
        .map(|i| i as u64 + 1)
        .unwrap_or_else(|| panic!("{needle} not in {rel}"))
}

fn findings(v: &Value) -> &Vec<Value> {
    v["findings"].as_array().unwrap()
}

fn evidence(v: &Value) -> Vec<(String, u64)> {
    findings(v)
        .iter()
        .flat_map(|f| f["evidence"].as_array().unwrap().iter())
        .map(|e| {
            (
                e["path"].as_str().unwrap().to_string(),
                e["line"].as_u64().unwrap(),
            )
        })
        .collect()
}

fn reuse_with(v: &Value, path: &str, line: u64) -> Option<Value> {
    findings(v)
        .iter()
        .find(|f| {
            f["kind"] == "reuse"
                && f["evidence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["path"] == path && e["line"] == line)
        })
        .cloned()
}

fn snapshot(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        for entry in fs::read_dir(&dir).unwrap() {
            let p = entry.unwrap().path();
            if p.is_dir() {
                stack.push(p);
            } else {
                let rel = p.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                out.insert(rel, fs::read(&p).unwrap());
            }
        }
    }
    out
}

const RUST_PRICING: &str = "pub fn clamp_discount(amount: i64, ceiling: i64) -> i64 {
    let mut value = amount * 3 / 4;
    if value > ceiling {
        value = ceiling;
    }
    if value < 0 {
        value = 0;
    }
    value
}
";
const RUST_CART: &str = "use crate::pricing::clamp_discount;

pub fn apply_member_discount(total: i64) -> i64 {
    if total > 1000 {
        return total - clamp_discount(total, 250);
    }
    total
}
";
const RUST_CHECKOUT: &str = "use crate::pricing::clamp_discount;

pub fn finalize_order(total: i64) -> i64 {
    total - clamp_discount(total, 90)
}
";

fn rust_fixture() -> TempDir {
    fixture(&[
        ("src/pricing.rs", RUST_PRICING),
        ("src/cart.rs", RUST_CART),
        ("src/checkout.rs", RUST_CHECKOUT),
    ])
}

#[test]
fn rust_reuse_links_other_caller_with_contrast() {
    let dir = rust_fixture();
    write(
        dir.path(),
        "src/notes.rs",
        "// finalize later via clamp_discount(total, 5)\n\
         pub const HINT: &str = \"clamp_discount(total, 1) is handy\";\n\
         pub fn unrelated() -> u8 { 1 }\n",
    );
    let root = dir.path();
    let v = ask(
        root,
        "big carts get too small a member discount",
        &["--anchor", "apply_member_discount"],
    );
    assert_eq!(v["status"], "found");
    let other = line_of(root, "src/checkout.rs", "clamp_discount(total, 90)");
    let own = line_of(root, "src/cart.rs", "clamp_discount(total, 250)");
    let f = reuse_with(&v, "src/checkout.rs", other).expect("reuse cites the other callsite");
    let cites_own = f["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["path"] == "src/cart.rs" && e["line"] == own);
    assert!(cites_own, "reuse should cite the anchor's own callsite too");
    // Guard (`total > 1000`) and argument (250 vs 90) differ: a concrete objection is due.
    assert!(!f["objection"].as_str().unwrap().trim().is_empty());
    assert!(!f["check"].as_str().unwrap().trim().is_empty());
    assert!(
        evidence(&v).iter().all(|(p, _)| p != "src/notes.rs"),
        "comments/strings must not count as callsites"
    );
}

#[test]
fn python_reuse_points_to_relevant_assertion() {
    let dir = fixture(&[
        (
            "pkg/slugs.py",
            "import re\n\n\ndef make_slug(title, max_len):\n    cleaned = re.sub(r\"[^a-z0-9]+\", \"-\", title.lower())\n    cleaned = cleaned.strip(\"-\")\n    return cleaned[:max_len]\n",
        ),
        (
            "pkg/posts.py",
            "from pkg.slugs import make_slug\n\n\ndef publish_post(title):\n    return make_slug(title, 40)\n",
        ),
        (
            "pkg/tags.py",
            "from pkg.slugs import make_slug\n\n\ndef register_tag(name):\n    if not name:\n        return None\n    return make_slug(name, 12)\n",
        ),
        (
            "tests/test_slugs.py",
            "from pkg.slugs import make_slug\n\n\ndef test_short_tag():\n    assert make_slug(\"Hello World\", 5) == \"hello\"\n",
        ),
    ]);
    let root = dir.path();
    let v = ask(
        root,
        "post slugs are cut off too early",
        &["--anchor", "publish_post"],
    );
    assert_eq!(v["status"], "found");
    let other = line_of(root, "pkg/tags.py", "make_slug(name, 12)");
    let f = reuse_with(&v, "pkg/tags.py", other).expect("reuse cites register_tag callsite");
    assert!(!f["objection"].as_str().unwrap().trim().is_empty());
    let assertion = line_of(root, "tests/test_slugs.py", "assert make_slug");
    let cites_assert = f["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["path"] == "tests/test_slugs.py" && e["line"] == assertion)
        || f["check"].as_str().unwrap().contains("tests/test_slugs.py");
    assert!(cites_assert, "check should point at the existing assertion");
}

#[test]
fn typescript_ignores_methods_comments_and_strings() {
    let dir = fixture(&[
        (
            "src/format.ts",
            "export function renderBadge(label: string, color: string): string {\n  const safe = label.replace(/</g, \"&lt;\");\n  const tone = color.length > 0 ? color : \"gray\";\n  return `<span class=\"${tone}\">${safe}</span>`;\n}\n",
        ),
        (
            "src/header.ts",
            "import { renderBadge } from \"./format\";\n\nexport function drawHeader(user: string): string {\n  return renderBadge(user, \"blue\");\n}\n",
        ),
        (
            "src/widget.ts",
            "class Widget {\n  renderBadge(label: string, color: string): string {\n    return label + color;\n  }\n}\n\nexport function drawWidget(w: Widget): string {\n  return w.renderBadge(\"x\", \"red\");\n}\n",
        ),
        (
            "src/doc.js",
            "// call renderBadge(user, \"green\") to draw a badge\nexport const HELP = \"renderBadge(name, color) renders\";\n",
        ),
    ]);
    let v = ask(
        dir.path(),
        "header badge colour",
        &["--anchor", "drawHeader"],
    );
    for (path, line) in evidence(&v) {
        assert!(
            path != "src/widget.ts" && path != "src/doc.js",
            "decoy cited as evidence: {path}:{line}"
        );
    }
    assert!(
        findings(&v).iter().all(|f| f["kind"] != "reuse"),
        "no genuine second caller exists, so no reuse hypothesis"
    );
}

#[test]
fn javascript_reuse_across_files() {
    let dir = fixture(&[
        (
            "lib/retry.js",
            "export function withRetry(fn, attempts) {\n  let last;\n  for (let i = 0; i < attempts; i++) {\n    try { return fn(); } catch (e) { last = e; }\n  }\n  throw last;\n}\n",
        ),
        (
            "lib/upload.js",
            "import { withRetry } from \"./retry.js\";\n\nexport function uploadChunk(send) {\n  return withRetry(send, 3);\n}\n",
        ),
        (
            "lib/sync.js",
            "import { withRetry } from \"./retry.js\";\n\nexport function syncState(push, online) {\n  if (!online) return null;\n  return withRetry(push, 8);\n}\n",
        ),
    ]);
    let root = dir.path();
    let v = ask(
        root,
        "uploads give up too fast",
        &["--anchor", "uploadChunk"],
    );
    assert_eq!(v["status"], "found");
    let other = line_of(root, "lib/sync.js", "withRetry(push, 8)");
    assert!(reuse_with(&v, "lib/sync.js", other).is_some());
}

#[test]
fn irrelevant_task_stays_quiet() {
    let dir = rust_fixture();
    let v = ask(
        dir.path(),
        "translate the onboarding email into Portuguese",
        &[],
    );
    assert_eq!(v["status"], "no_match");
    assert!(findings(&v).is_empty());
    assert_eq!(v["coverage"]["files"], 3);
}

#[test]
fn deterministic_order_insensitive_and_stateless() {
    let dir = rust_fixture();
    let root = dir.path();
    let before = snapshot(root);
    let task = "member discount ceiling";
    let a = ask_raw(root, task, &["--anchor", "apply_member_discount"]);
    let b = ask_raw(root, task, &["--anchor", "apply_member_discount"]);
    assert!(a.status.success());
    assert_eq!(a.stdout, b.stdout, "repeat runs must be byte-identical");

    let r = root.to_str().unwrap();
    let reordered = run(&[
        "ask",
        "--json",
        "--anchor",
        "apply_member_discount",
        "--stateless",
        "--root",
        r,
        task,
    ]);
    assert!(reordered.status.success());
    let x: Value = serde_json::from_slice(&a.stdout).unwrap();
    let y: Value = serde_json::from_slice(&reordered.stdout).unwrap();
    assert_eq!(x, y, "option order must not matter");

    assert_eq!(before, snapshot(root), "stateless run must not write");
    assert!(!root.join(".weave").exists());

    // A pre-existing (even corrupt) .weave must be neither read nor touched.
    write(root, ".weave/index.json", "{corrupt");
    write(root, ".weave/graph.bin", "\u{0}\u{1}garbage");
    let with_state = snapshot(root);
    let c = ask_raw(root, task, &["--anchor", "apply_member_discount"]);
    assert!(c.status.success());
    assert_eq!(a.stdout, c.stdout);
    assert_eq!(with_state, snapshot(root));
}

#[test]
fn ignored_inputs_and_task_text_never_leak() {
    let canary = "WEAVE_CANARY_7f3a91";
    let dir = rust_fixture();
    let root = dir.path();
    fs::create_dir_all(root.join(".git")).unwrap();
    write(root, ".gitignore", "private/\nbuild/\n");
    let leaky = format!(
        "use crate::pricing::clamp_discount;\n\npub fn hidden(total: i64) -> i64 {{\n    let _k = \"{canary}\";\n    clamp_discount(total, 7)\n}}\n"
    );
    write(root, "private/vault.rs", &leaky);
    write(root, "build/gen.rs", &leaky);
    let task = "QUILL_TASK_TOKEN_5521 member discount";
    let out = ask_raw(root, task, &["--anchor", "apply_member_discount"]);
    assert!(out.status.success());
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(!text.contains(canary), "ignored content leaked");
    assert!(!text.contains("QUILL_TASK_TOKEN_5521"), "prompt echoed");
    assert!(!text.contains("vault") && !text.contains("gen.rs"));
    let v = ask(root, task, &["--anchor", "apply_member_discount"]);
    assert_eq!(v["coverage"]["files"], 3, "ignored files are not in scope");
    assert!(
        evidence(&v)
            .iter()
            .all(|(p, _)| !p.starts_with("private/") && !p.starts_with("build/"))
    );
}

#[test]
fn limit_caps_findings_and_max_files_reports_partial() {
    let mut files = vec![("src/pricing.rs".to_string(), RUST_PRICING.to_string())];
    for i in 0..6 {
        files.push((
            format!("src/caller{i}.rs"),
            format!(
                "use crate::pricing::clamp_discount;\n\npub fn caller_{i}(t: i64) -> i64 {{\n    clamp_discount(t, {})\n}}\n",
                10 + i
            ),
        ));
    }
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let dir = fixture(&refs);
    let root = dir.path();
    let v = ask(root, "discount", &["--anchor", "caller_0", "--limit", "1"]);
    assert!(findings(&v).len() <= 1);

    let v = ask(
        root,
        "discount",
        &["--anchor", "caller_0", "--max-files", "2"],
    );
    let scanned = v["coverage"]["files"].as_u64().unwrap();
    assert!(scanned <= 2, "max-files exceeded: {scanned}");
    assert_ne!(v["status"], "no_match", "truncated scan is not no_match");
}

#[test]
fn unsupported_languages_are_partial_not_no_match() {
    let dir = fixture(&[
        ("main.go", "package main\n\nfunc main() { helper(1) }\n"),
        ("lib.rb", "def helper(x)\n  x + 1\nend\n"),
    ]);
    let v = ask(dir.path(), "helper is off by one", &["--anchor", "main"]);
    assert_eq!(v["status"], "partial");
    assert!(!v["coverage"]["reasons"].as_array().unwrap().is_empty());
}

#[test]
fn invalid_requests_fail_nonzero() {
    let dir = rust_fixture();
    let r = dir.path().to_str().unwrap();
    let missing = dir.path().join("does-not-exist");
    let missing = missing.to_str().unwrap();
    let cases: Vec<Vec<&str>> = vec![
        vec![
            "ask",
            "task",
            "--root",
            r,
            "--stateless",
            "--json",
            "--limit",
            "0",
        ],
        vec![
            "ask",
            "task",
            "--root",
            r,
            "--stateless",
            "--json",
            "--limit",
            "6",
        ],
        vec!["ask", "task", "--root", missing, "--stateless", "--json"],
        vec!["ask", "--root", r, "--stateless", "--json"],
        vec![
            "ask",
            "task",
            "--root",
            r,
            "--stateless",
            "--json",
            "--bogus",
        ],
        vec!["ask", "task", "--stateless", "--json", "--root"],
    ];
    for args in cases {
        let out = run(&args);
        assert!(!out.status.success(), "should fail: {args:?}");
    }
}
