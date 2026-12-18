//! Context can establish a declaration or numeric counter. A name cannot.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
fn query(p: &Path, args: &[&str]) -> Value {
    let r = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env_clear()
        .env("PATH", "")
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(r.status.success(), "{args:?}");
    for o in [&r.stdout, &r.stderr] {
        assert!(!String::from_utf8_lossy(o).contains("PRIVATE_CANARY"));
    }
    serde_json::from_slice(&r.stdout).unwrap()
}
const BASE: &str = "fn render(ctx: &Context) {\n    let seq = ctx.frame.value(0u64);\n    let writer = seq.clone();\n    register(move || {\n        writer.set(writer.get() + 1);\n    });\n    if visible() {\n        let token = seq.clone();\n        expose(move || token.get());\n    }\n}\n";
#[test]
fn declarations_keep_context_across_parameters_struct_members_and_guards() {
    let r = tempdir().unwrap();
    let p = r.path();
    let safe = [
        "struct Params<'d> {\n stream: &'d mut Client,\n secret: &'d str,\n}\n",
        "pub(super) fn read(cx: &mut Host, job: &Job, secret: &str) -> (State, Error) {\n todo!()\n}\n",
        "fn inspect(rows: &[Value], secret: &str) -> usize {\n rows.len()\n}\n",
        "fn apply<R: Send + 'static>(\n value: &R,\n token: CancellationToken,\n) { drop(token); }\n",
        "fn begin(k: &State) {\n if k.ready() { return; }\n let t = k.start();\n let token = tasks::CancellationToken::new();\n drop(token);\n}\n",
        "pub(crate) struct Model {\n env: Rc<support::Context>,\n pub credential_token: Signal<String>,\n}\n",
        BASE,
    ];
    for (i, text) in safe.iter().enumerate() {
        fs::write(p.join(format!("typed{i}.rs")), text).unwrap();
    }
    let m = query(p, &["map", "--stateless"]);
    let count = m["coverage"]["files"].as_u64().unwrap() as usize;
    assert_eq!(count, safe.len(), "{}", m["areas"]);
    query(p, &["setup"]);
    assert_eq!(query(p, &["scan"])["coverage"]["syntax_files"], safe.len());
}
#[test]
fn reject_numeric_lookalikes_reassignment_and_mixed_secrets() {
    let d = tempdir().unwrap();
    let p = d.path();
    let private=[
        BASE.replace("0u64","\"PRIVATE_CANARY\""),
        BASE.replace("0u64","input.read()"),
        BASE.replace("writer.get() + 1","some_value"),
        BASE.replace("writer.set","other.set"),
        BASE.replace("seq.clone();\n    register","source.clone();\n    register"),
        BASE.replace("if visible() {","let seq = session.read();\n    if visible() {"),
        BASE.replace("if visible() {","if let Some(seq) = other {"),
        BASE.replace("if visible() {","register(move |seq| {"),
        BASE.replace("if visible() {","make_binding!(seq);\n    if visible() {"),
        BASE.replace("let token","let password"),
        BASE.replace("let token = seq.clone();","let token = seq.clone(); let password = \"PRIVATE_CANARY\";"),
        BASE.replace("let writer = seq.clone();","let writer = seq.clone();\n    let writer = secret_source;"),
        BASE.replace("let token = seq.clone();","let token = secret_source.clone();"),
        BASE.replace("let token = seq.clone();","let token = seq.clone();\n        let secret = \"PRIVATE_CANARY\";"),
        "let token = tasks::CancellationToken::new();".into(),
        "fn start() {\n if false { return; }\n let token = tasks::CancellationToken::new(PRIVATE_CANARY);\n}".into(),
        "fn start() {\n let token = tasks::CancellationToken::new();\n let secret = session.read();\n}".into(),
        "fn f(cx: &mut Env, password: \"PRIVATE_CANARY\") -> (X,Y) {\n}".into(),
        "struct Row<'a> {\n rows: &'a mut C,\n token: PRIVATE_CANARY,\n}".into(),
        "fn f<T: Send + 'static>(\n key: &T,\n token: PRIVATE_CANARY,\n) {}".into()
    ];
    for (i, v) in private.iter().enumerate() {
        fs::write(p.join(format!("case{i}.rs")), v).unwrap();
    }
    let m = query(p, &["map", "--stateless"]);
    assert_eq!(m["coverage"]["files"], 0, "{}", m["areas"]);
    assert_eq!(
        m["coverage"]["excluded"]["sensitive input excluded"],
        private.len()
    );
    query(p, &["setup"]);
    assert!(
        !String::from_utf8_lossy(&fs::read(p.join(".weave/graph.v1")).unwrap())
            .contains("PRIVATE_CANARY")
    );
}
