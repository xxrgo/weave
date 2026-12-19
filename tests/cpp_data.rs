use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
fn scan(p: &Path, at: &str, observation: Option<Value>) -> std::process::Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_weave"));
    cmd.current_dir(p)
        .args(["scan", "--json", "--anchor", at])
        .env("PATH", "");
    if observation.is_some() {
        cmd.args(["--cpp-config", &"a".repeat(64)]);
    }
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    if let Some(o) = observation {
        child
            .stdin
            .take()
            .unwrap()
            .write_all(o.to_string().as_bytes())
            .unwrap();
    }
    child.wait_with_output().unwrap()
}
fn get(p: &Path, at: &str) -> Value {
    let out = scan(p, at, None);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
#[test]
fn settings_are_candidates_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for (name, src) in [
        (
            "config.h",
            "#if FAST\n#define WIDTH 4\n#else\n#define WIDTH 8\n#endif\nconstexpr int table[]={WIDTH,2};\n#undef WIDTH\n",
        ),
        ("wrap.h", "#include \"config.h\"\n"),
        ("other.h", "int table[]={7};"),
        (
            "run.cpp",
            "#include \"wrap.h\"\nint run(){return table[0];}\nint fake(int table){return table;}\n",
        ),
        (
            "test_run.cpp",
            "#include \"wrap.h\"\nvoid check(){assert(table[0]==4);}",
        ),
    ] {
        fs::write(p.join(name), src).unwrap();
    }
    let q = get(p, "run.cpp#run");
    let rows = q["cpp_data"]["sites"].as_array().unwrap();
    assert!(
        rows.iter()
            .any(|r| r["name"] == "table" && r["path"] == "config.h")
    );
    assert!(rows.iter().any(|r| r["path"] == "wrap.h"));
    assert!(!rows.iter().any(|r| r["path"] == "other.h"));
    let q = get(p, "config.h#table");
    let rows = q["cpp_data"]["sites"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["test"] == true));
    assert!(
        !rows
            .iter()
            .any(|r| r["path"] == "run.cpp" && r["line"] == 3 && r["kind"] == "use")
    );
    assert_eq!(
        rows.iter()
            .filter(|r| r["kind"] == "define" && r["conditional"] == true)
            .count(),
        2
    );
    assert!(rows.iter().any(|r| r["kind"] == "undef"));
    assert_eq!(get(p, "wrap.h")["cpp_data"]["category"], "wrapper");
    assert!(get(p, "config.h#missing")["cpp_data"].is_null());
}
#[test]
fn one_build_one_call() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(
        p.join("x.cpp"),
        "int pick(int x){return x;}\nint pick(double x){return 9;}\nint run(){return pick(1);}",
    )
    .unwrap();
    let at = "x.cpp#run";
    let q = get(p, at);
    let mut o = json!({"version":1,"snapshot":q["snapshot"],"config":"a".repeat(64),"compiler":"gcc-12","source":"x.cpp","line":3,"column":18,"target":"x.cpp","start":1,"end":1});
    let out = scan(p, at, Some(o.clone()));
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let result: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(result["cpp_build"]["claim"], o);
    assert_eq!(result["cpp_build"]["verified"], false);
    // Coordinates alone cannot tell which overload a compiler chose. Even
    // a plausible but contrary report must leave the source answer intact.
    let mut contrary = o.clone();
    contrary["start"] = json!(2);
    contrary["end"] = json!(2);
    let other = scan(p, at, Some(contrary.clone()));
    assert!(other.status.success());
    let other: Value = serde_json::from_slice(&other.stdout).unwrap();
    assert_eq!(other["cpp_build"]["claim"], contrary);
    assert_eq!(other["cpp_build"]["verified"], false);
    for field in ["cpp", "findings", "coverage", "follow", "snapshot"] {
        assert_eq!(result[field], q[field]);
        assert_eq!(other[field], q[field]);
    }
    assert!(get(p, at)["cpp_build"].is_null());
    for (k, v) in [
        ("config", json!("b".repeat(64))),
        ("column", json!(17)),
        ("start", json!(3)),
        ("command", json!("@unsafe")),
        ("verified", json!(true)),
        ("version", json!(2)),
    ] {
        let mut bad = o.clone();
        bad[k] = v;
        assert!(!scan(p, at, Some(bad)).status.success());
    }
    assert!(!scan(p, at, Some(json!([o, o]))).status.success());
    fs::write(
        p.join("x.cpp"),
        "int pick(int x){return 5;}\nint pick(double x){return 9;}\nint run(){return pick(1);}",
    )
    .unwrap();
    assert!(!scan(p, at, Some(o.take())).status.success());
}

#[test]
fn order_limits_guards_and_private_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(
        p.join("a.h"),
        "#ifndef A_H\n#define A_H\n#include \"b.h\"\n#endif\n",
    )
    .unwrap();
    fs::write(p.join("b.h"),"#define SIZE 16\n#define WIDTH SIZE\nnamespace x { constexpr int cap=WIDTH; }\nnamespace y { constexpr int cap=2; }\n").unwrap();
    fs::write(
        p.join("private_input.h"),
        "api_key = \"never_surface_this_token\";\nint cap=3;",
    )
    .unwrap();
    fs::write(p.join("run.cpp"),"#include \"a.h\"\n#undef SIZE\n#define SIZE 32\n#include \"private_input.h\"\nint read(){return x::cap;}\n").unwrap();
    assert_eq!(get(p, "a.h")["cpp_data"]["category"], "wrapper");
    assert_eq!(get(p, "b.h#cap")["coverage"]["scope"]["entry"], "ambiguous");
    assert!(get(p, "b.h#z::cap")["cpp_data"].is_null());
    let q = get(p, "b.h#WIDTH");
    let rows = q["cpp_data"]["sites"].as_array().unwrap();
    assert!(rows.iter().any(|r| r["name"] == "SIZE" && r["line"] == 1));
    let q = get(p, "b.h#SIZE");
    let rows = q["cpp_data"]["sites"].as_array().unwrap();
    let ordered = rows
        .iter()
        .filter(|r| r["path"] == "run.cpp")
        .map(|r| r["kind"].as_str().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(ordered, ["include", "undef", "define"]);
    let q = get(p, "run.cpp:5");
    assert_eq!(q["coverage"]["excluded"]["sensitive input excluded"], 1);
    assert!(!q.to_string().contains("never_surface_this_token"));
    assert!(
        !q["cpp_data"]["sites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["path"] == "private_input.h")
    );
    fs::write(
        p.join("large.h"),
        format!("constexpr int table[]={{ {} }};", "123,".repeat(12000)),
    )
    .unwrap();
    assert!(get(p, "large.h#table")["cpp_data"].to_string().len() < 1024);
    fs::write(p.join("empty.h"), " \n").unwrap();
    assert_eq!(get(p, "empty.h")["cpp_data"]["category"], "empty");
    fs::write(p.join("invalid.h"), "constexpr int broken[ = {").unwrap();
    assert_eq!(get(p, "invalid.h")["cpp_data"]["category"], "incomplete");
}

#[test]
fn build_questions_survive_local_directives() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("flags.h"), "#if FAST\n#define LIMIT 4\n#endif\n").unwrap();
    fs::write(
        p.join("pipeline.cpp"),
        "#include \"flags.h\"\nint run(){\n#undef LIMIT\n#define LIMIT 2\nreturn LIMIT;\n}",
    )
    .unwrap();
    let q = get(p, "flags.h:1");
    assert!(
        q["cpp_data"]["sites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["kind"] == "condition" && v["name"] == "FAST")
    );
    let q = get(p, "pipeline.cpp#run");
    let rows = q["cpp_data"]["sites"].as_array().unwrap();
    for (kind, line) in [("undef", 3), ("define", 4), ("use", 5)] {
        assert!(
            rows.iter().any(|r| r["kind"] == kind && r["line"] == line),
            "{rows:?}"
        );
    }
}

#[test]
fn quoted_payloads_stay_out_of_previews() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(
        p.join("settings.h"),
        "const char *banner = \"never_show_banner_content\";\n",
    )
    .unwrap();
    let q = get(p, "settings.h#banner");
    assert!(q["cpp_data"]["sites"].is_array());
    assert!(!q.to_string().contains("never_show_banner_content"));
}
