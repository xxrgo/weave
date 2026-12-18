use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env("PATH", "")
        .args(["scan", "--json", "--stateless"])
        .args(args)
        .output()
        .unwrap();
    assert!(out.status.success());
    serde_json::from_slice(&out.stdout).unwrap()
}
const HEADER: &str = "#pragma once\nfloat combine(Series input, int limit);\n";
const MAIN: &str =
    "#include \"math.h\"\nint launch(Series s) {\n    record();\n    return combine(s, 9);\n}\n";
const LIB: &str = "#include \"math.h\"\nfloat measure(Vector v,int n) {float sum=0;for(int i=0;i<n;i++)sum+=v[i];return sum;}\nfloat borrowed(const float *v,int n) {float sum=0;for(int i=0;i<n;i++)sum+=v[i];return sum;}\nfloat combine(Series input, int limit){\n    return measure(input.data,limit);\n}\n";
fn fixture(p: &Path) {
    for (name, code) in [("math.h", HEADER), ("shell.cpp", MAIN), ("engine.cpp", LIB)] {
        fs::write(p.join(name), code).unwrap()
    }
}
#[test]
fn two_complete_edges_include_the_declaration_and_preserve_the_requested_range() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fixture(p);
    for selector in [
        ["--path", "shell.cpp"],
        ["--anchor", "shell.cpp#launch"],
        ["--anchor", "shell.cpp:4"],
    ] {
        let r = run(p, &selector);
        let h = &r["findings"][0];
        assert_eq!(h["kind"], "alternative", "{r}");
        let ev = h["evidence"].as_array().unwrap();
        let calls: Vec<_> = ev
            .iter()
            .filter(|e| e["role"] == "via_call")
            .map(|e| (e["path"].as_str().unwrap(), e["line"].as_u64().unwrap()))
            .collect();
        assert_eq!(calls, [("shell.cpp", 4), ("engine.cpp", 5)]);
        assert!(
            ev.iter()
                .any(|e| e["path"] == "math.h" && e["role"] == "declaration" && e["line"] == 2)
        );
        assert!(
            ev.iter()
                .any(|e| e["symbol"] == "borrowed" && e["role"] == "alternative_definition")
        );
        assert!(h["objection"].as_str().unwrap().contains("link"));
        assert!(r["follow"].to_string().contains("engine.cpp#borrowed"));
    }
    let links = run(p, &["--anchor", "shell.cpp#launch"]);
    assert!(links["follow"].to_string().contains("engine.cpp#combine"));
    let reverse = run(p, &["--anchor", "engine.cpp#combine"]);
    assert!(reverse["follow"].to_string().contains("shell.cpp#launch"));
    let off = run(p, &["--anchor", "shell.cpp:3"]);
    assert!(!off.to_string().contains("engine.cpp"));
}

#[test]
fn one_untrusted_link_withholds_the_external_route() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for (file, wrong) in [
        ("shell.cpp", MAIN.replace("math.h", "stale.h")),
        ("shell.cpp", MAIN.replace("#include", "// #include")),
        (
            "shell.cpp",
            MAIN.replace("record();", "auto combine = foreign;"),
        ),
        (
            "shell.cpp",
            MAIN.replace("combine(s, 9)", "other.combine(s, 9)"),
        ),
        ("shell.cpp", MAIN.replace("combine(s, 9)", "combine(s)")),
        ("engine.cpp", LIB.replace("math.h", "missing.h")),
        (
            "engine.cpp",
            LIB.replace("float combine", "static float combine"),
        ),
        ("engine.cpp", LIB.replace("int limit", "long limit")),
        ("math.h", format!("{HEADER}int combine(int x);\n")),
        (
            "math.h",
            HEADER.replace("float combine", "// float combine"),
        ),
        ("math.h", HEADER.replace("float combine", "float unrelated")),
        ("math.h", format!("#if ENABLED\n{HEADER}#endif\n")),
        ("duplicate.cpp", LIB.into()),
    ] {
        fixture(p);
        fs::write(p.join(file), wrong).unwrap();
        let r = run(p, &["--anchor", "shell.cpp#launch"]);
        assert!(
            !r["follow"].to_string().contains("engine.cpp")
                && !r["findings"].to_string().contains("engine.cpp"),
            "{file} {r}"
        );
    }
}
