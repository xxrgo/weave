use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(out.status.success(), "{out:?}");
    for bytes in [&out.stdout, &out.stderr] {
        assert!(!String::from_utf8_lossy(bytes).contains("PRIVATE_CANARY"));
    }
    serde_json::from_slice(&out.stdout).unwrap()
}

#[test]
fn declarations_and_proven_empty_or_numeric_bindings_survive_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cases = [
        "struct Buffer {\n secret: [u8; 32],\n}",
        "struct View<'b> {\n password: &'b str,\n}",
        "struct Field {\n pub api_key: Signal<String>,\n}",
        "fn read(\n token: &str,\n secret: String,\n job_token: CancellationToken,\n) {}",
        "#[derive(Default)] struct CancellationToken;\nfn start() {\n let token = CancellationToken::default();\n}",
        "fn start() {\n let cancel_token = CancellationToken::new();\n}",
        "fn update(frame: &u64) -> u64 {\n let token = frame.clone();\n token\n}",
        "pub(crate) struct View {\n pub(crate) token: Option<Signal<String>>,\n secret: Option<String>,\n}",
        "pub(crate) async fn render(label: &str, frame: &u32, active: bool) {\n let visible = active;\n paint(label);\n let ui_token = frame.clone();\n}",
        "impl View {\n async fn render(\n &self,\n label: &str, frame: &u64,\n token: Option<String>,\n job_token: tokio_util::sync::CancellationToken,\n) {\n let x = 1;\n let ui_token = frame.clone();\n}\n}",
        "pub async fn run(n: usize, token: &str, secret: Option<Signal<String>>) {\n let job_token = tokio_util::sync::CancellationToken::new();\n}",
        "fn update(n: &u8, other: usize) {\n let token = other.clone();\n}",
    ];
    for (i, source) in cases.iter().enumerate() {
        fs::write(root.join(format!("case{i}.rs")), source).unwrap();
    }
    let scan = run(root, &["scan", "--stateless"]);
    assert_eq!(scan["coverage"]["syntax_files"], cases.len(), "{scan}");
    run(root, &["setup"]);
    assert_eq!(run(root, &["scan"])["coverage"]["files"], cases.len());
    fs::write(
        root.join("case6.rs"),
        "fn update(frame: &String) {\n let token = frame.clone();\n}",
    )
    .unwrap();
    assert_eq!(run(root, &["scan"])["coverage"]["files"], cases.len() - 1);
}

#[test]
fn ambiguous_values_and_mixed_inputs_stay_private() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cases = [
        "fn read(c: &Config) {\n let secret = c.s.clone();\n}",
        "fn read(value: &String) {\n let password = value.clone();\n}",
        "fn read(value: &String) {\n let token = value.clone();\n}",
        "fn read(n: &u64) {\n let token = other.clone();\n}",
        "fn read(n: &u64) {\n let password = n.clone();\n}",
        "fn read(n: &u64) {\n let n = other;\n let token = n.clone();\n}",
        "fn read(n: &u64, text: &String) {\n let token = text.clone();\n}",
        "fn read(n: &u64) {\n let f = |n: String| {\n let token = n.clone();\n };\n}",
        "fn read(n: &u64) {\n let (n, _) = pair;\n let token = n.clone();\n}",
        "fn read(n: &u64) {\n let(n, _) = pair;\n let token = n.clone();\n}",
        "fn read(n: &u64) {\n shadow!(n);\n let token = n.clone();\n}",
        "fn read() {\n let token = other::SessionToken::new();\n}",
        "fn read() {\n let token = other::CancellationToken::load();\n}",
        "fn read() {\n let token = other::CancellationToken::new(PRIVATE_CANARY);\n}",
        "fn read(\n label: String, token: PRIVATE_CANARY,\n) {}",
        "fn read(\n token: Option<String>, secret: \"PRIVATE_CANARY\",\n) {}",
        "pub(crate) struct View {\n pub(crate) token: Option<Signal<String>> = PRIVATE_CANARY,\n}",
        "token: Option<Signal<String>>,",
        "function read(input) { const secret = input.value.trim(); }",
        "function read(api) { return api ? { secret: api.secret } : null; }",
        "token: CancellationToken",
        "secret: [u8; 32],",
        "token: Signal<String>,",
        "token = CancellationToken::new();",
        "fn run() {\n let token = CancellationToken::new(); password=PRIVATE_CANARY\n}",
        "fn run() {\n let token = CancellationToken::new() + PRIVATE_CANARY;\n}",
        "fn run() {\n let token =\n r##\"PRIVATE_CANARY\"##;\n}",
        "struct Buffer {\n secret: [u8; 32], api_key: PRIVATE_CANARY,\n}",
        "struct Buffer {\n secret: [u8; PRIVATE_CANARY],\n}",
        "fn run(\n token: String,\n) { let token = \"PRIVATE_CANARY\"; }",
        "fn run(\n token: PRIVATE_CANARY,\n) {}",
        "/* fn run() { */\nlet token = CancellationToken::default();",
        "/*\nfn run() {\n let token = CancellationToken::new();\n}\n*/",
        "let sample = r##\"\nfn run() {\n let token = CancellationToken::new();\n}\n\"##;",
        "fn run() {\n let token = CancellationToken::new();\n let secret = r#\"PRIVATE_CANARY\"#;\n}",
        "fn run() {\n let token = CancellationToken::new();\n token = PRIVATE_CANARY;\n}",
        "struct Field {\n \"token\": \"Signal<String>\",\n}",
    ];
    for (i, source) in cases.iter().enumerate() {
        for ext in ["rs", "unknown"] {
            fs::write(root.join(format!("case{i}.{ext}")), source).unwrap();
        }
    }
    let scan = run(root, &["scan", "--stateless"]);
    assert_eq!(
        scan["coverage"]["excluded"]["sensitive input excluded"],
        cases.len() * 2,
        "{scan}"
    );
    run(root, &["setup"]);
    assert!(
        !String::from_utf8_lossy(&fs::read(root.join(".weave/graph.v1")).unwrap())
            .contains("PRIVATE_CANARY")
    );
}
