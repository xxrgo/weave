//! Exercise privacy at the process boundary, including a warm index.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn query(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env("PATH", "")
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

const MODEL: &str = "pub struct Link {\n    pub relay_token: String,\n    pub(crate) api_key: Option<String>,\n    refresh_secret: String,\n}\nimpl Link {\n    fn empty() -> Self {\n        Self {\n            relay_token: String::new(),\n            api_key: None,\n            refresh_secret: Default::default(),\n        }\n    }\n    fn banner(&self) -> usize { self.rows() }\n    fn rows(&self) -> usize { 1 }\n}\n";

#[test]
fn valueless_fields_and_empty_constructors_do_not_hide_the_owner() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("model.rs"), MODEL).unwrap();
    let args = ["scan", "--anchor", "model.rs#Link::rows"];
    let r = query(p, &args);
    assert_eq!(r["coverage"]["syntax_files"], 1, "{r}");
    assert_eq!(r["coverage"]["skipped"], 0);
    assert!(
        r["follow"].to_string().contains("model.rs#Link::banner"),
        "{r}"
    );
    assert!(!p.join(".weave").exists());
    query(p, &["setup"]);
    let warm = query(p, &args);
    assert_eq!(warm["findings"], r["findings"]);
    assert_eq!(warm["follow"], r["follow"]);
    assert!(
        String::from_utf8_lossy(&fs::read(p.join(".weave/graph.v1")).unwrap()).contains("model.rs")
    );
    let changed = MODEL.replace("String::new()", r#""LEAK_SENTINEL".into()"#);
    fs::write(p.join("model.rs"), &changed).unwrap();
    let private = query(p, &args);
    assert_eq!(
        private["coverage"]["excluded"]["sensitive input excluded"], 1,
        "{private}"
    );
    assert!(!private.to_string().contains("model.rs"));
    let cache = fs::read(p.join(".weave/graph.v1")).unwrap();
    let cache = String::from_utf8_lossy(&cache);
    assert!(!cache.contains("model.rs") && !cache.contains("LEAK_SENTINEL"));
    fs::write(p.join("model.rs"), MODEL).unwrap();
    let live = query(p, &args);
    assert_eq!(live["follow"], r["follow"]);
    let mut preview = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args([
            "what-if",
            "--scan",
            "--anchor",
            "model.rs#Link::rows",
            "--replace",
            "model.rs",
            "--json",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    preview
        .stdin
        .take()
        .unwrap()
        .write_all(changed.as_bytes())
        .unwrap();
    let out = preview.wait_with_output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("sensitive input excluded"));
    assert!(
        out.stdout.is_empty() && !String::from_utf8_lossy(&out.stderr).contains("LEAK_SENTINEL")
    );
}

#[test]
fn value_bearing_lookalikes_are_never_an_exception() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let cases = [
        "pub service_token: String = \"LEAK_SENTINEL\";",
        "pub service_token: String::from(\"LEAK_SENTINEL\"),",
        "service_token: String::new() + \"LEAK_SENTINEL\",",
        "service_token: String::new(), auth: \"LEAK_SENTINEL\",",
        "Settings { token: \"LEAK_SENTINEL\", ..defaults }",
        "let api_key = \"LEAK_SENTINEL\";",
        "const CLIENT_SECRET: &str = \"LEAK_SENTINEL\";",
        "token: Some(\"LEAK_SENTINEL\"),",
        "relay_token: String::new(),\nclient_secret: \n    \"LEAK_SENTINEL\"",
        "token: String",
        "api_key: LEAK_SENTINEL",
        "export RELAY_TOKEN=LEAK_SENTINEL",
        "export 'api_key'=LEAK_SENTINEL",
        "export \"token\"=LEAK_SENTINEL",
        "\u{feff}token=LEAK_SENTINEL",
        "pub fn ready() { let auth = \"LEAK_SENTINEL\"; }",
        "pub fn init() { Self { service_token: String::new(), api_key: \"LEAK_SENTINEL\" } }",
        "pub session_token: String,\napi_key = \"LEAK_SENTINEL\"",
        "token=String::new()",
        "{\"token\": \"String::new()\"}",
        "{\"okay\": true, \"api_key\": \"LEAK_SENTINEL\"}",
        "'client_secret': 'LEAK_SENTINEL'",
        "auth = raw",
        "-----BEGIN PRIVATE KEY-----\nLEAK_SENTINEL",
    ];
    for (i, s) in cases.iter().enumerate() {
        for ext in ["rs", "data"] {
            fs::write(p.join(format!("unknown{i}.{ext}")), s).unwrap();
        }
    }
    let r = query(p, &["scan", "--stateless"]);
    assert_eq!(r["coverage"]["files"], 0, "{r}");
    assert_eq!(
        r["coverage"]["excluded"]["sensitive input excluded"],
        2 * cases.len()
    );
    assert!(!r.to_string().contains("unknown") && !r.to_string().contains("LEAK_SENTINEL"));
    query(p, &["setup"]);
    let cache = fs::read(p.join(".weave/graph.v1")).unwrap();
    let cache = String::from_utf8_lossy(&cache);
    assert!(!cache.contains("unknown") && !cache.contains("LEAK_SENTINEL"));
}

#[test]
fn field_shapes_are_checked_locally_without_filename_or_project_exceptions() {
    for line in [
        "pub session_token: String,",
        "pub session_token: String",
        "pub(super) access_token: Option<String>,",
        "session_token: String::new(),",
        "session_token: String::default(),",
        "session_token: Default::default(),",
        "session_token: String,",
        "authorization: Option<&str>,",
    ] {
        let dir = tempdir().unwrap();
        fs::write(
            dir.path().join("state.rs"),
            format!("struct State {{\n    {line}\n}}\nfn normal() {{}}\n"),
        )
        .unwrap();
        let r = query(dir.path(), &["scan", "--anchor", "state.rs#normal"]);
        assert_eq!(r["coverage"]["files"], 1, "{line} {r}");
    }
}

#[test]
fn compact_models_and_last_fields_cannot_be_confused_with_a_stored_value() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    for source in [
        "struct Item { pub relay_token: String }",
        "struct Item { relay_token: String }",
        "struct Item { relay_token: String }\nimpl Item {fn blank() -> Self {Self { relay_token: String::new() }}}",
        "struct Item {\n    relay_token: String\n}\n",
    ] {
        fs::write(p.join("model.rs"), source).unwrap();
        assert_eq!(
            query(p, &["scan"])["coverage"]["syntax_files"],
            1,
            "{source}"
        );
    }
    for source in [
        "struct Item { relay_token: String }\nimpl Item {fn blank() -> Self {Self { relay_token: \"value\".to_string() }}}",
        "struct Item { pub relay_token: String }\nconst AUTH: &str = \"value\";",
        "struct Item { relay_token: String }\nfn f() { let token = \"value\"; }",
        "struct Item { relay_token: String }\napi_key: String",
    ] {
        fs::write(p.join("model.rs"), source).unwrap();
        assert_eq!(query(p, &["scan"])["coverage"]["files"], 0, "{source}");
    }
}

#[test]
fn an_inline_declaration_is_not_a_value_and_does_not_exempt_a_following_key() {
    let d = tempdir().unwrap();
    let p = d.path();
    let sample = "Examples include `pub access_token: String` and `relay_token: String::new(),`.";
    fs::write(p.join("manual.md"), sample).unwrap();
    assert_eq!(query(p, &["scan"])["coverage"]["files"], 1);
    for value in [
        "Example `service_token: LEAK_SENTINEL`.",
        "Example `pub access_token: String` followed by `token: LEAK_SENTINEL`.",
        "Example `relay_token: String::new(),` followed by `api_key=LEAK_SENTINEL`.",
        "API_KEY=`LEAK_SENTINEL`",
    ] {
        fs::write(p.join("manual.md"), value).unwrap();
        let r = query(p, &["scan"]);
        assert_eq!(
            r["coverage"]["excluded"]["sensitive input excluded"], 1,
            "{r}"
        );
        assert!(!r.to_string().contains("LEAK_SENTINEL"));
    }
}
