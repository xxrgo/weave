use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
fn run(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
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
#[test]
fn token_budget_preserves_parsed_function_and_never_reports_incomplete_syntax() {
    let d = tempdir().unwrap();
    let p = d.path();
    let file = p.join("large.cpp");
    let src = (0..160)
        .map(|i| format!("int run{i}(int y){{return {}y;}}\n", "y+".repeat(32)))
        .collect::<String>();
    fs::write(&file, src).unwrap();
    let r = run(p, &["scan", "--stateless", "--anchor", "large.cpp#run159"]);
    let coverage = &r["coverage"];
    assert_eq!(coverage["scope"]["incomplete"], 0);
    assert_eq!(coverage["scope"]["entry"], "local_cpp");
    assert_eq!(coverage["cpp"]["definitions"], 160);
    assert_eq!(coverage["cpp"]["file_kinds"]["functions"], 1);
    assert_eq!(coverage["cpp"]["data_limited_files"], 1);
    assert!(
        coverage["reasons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|x| x == "C++ data limit")
    );
    assert!(!p.join(".weave").exists());
    run(p, &["setup"]);
    let later = run(p, &["scan", "--anchor", "large.cpp#run159"]);
    assert_eq!(coverage, later.get("coverage").unwrap());
    fs::write(&file, "int run159(int a){return a;}\n").unwrap();
    let fixed = run(p, &["scan", "--anchor", "large.cpp#run159"]);
    assert_eq!(fixed["coverage"]["cpp"]["data_limited_files"], 0);
    assert_ne!(r["snapshot"], fixed["snapshot"]);
}
#[test]
fn distinguish_guarded_system_wrapper_pragma_data_and_empty_source() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("platform.hpp"),"#ifndef ENV_HPP\n#define ENV_HPP\n#ifdef FEATURE\n#include <string>\n#endif\n#include <vector>\n#endif\n").unwrap();
    fs::write(p.join("precision.hpp"),"#if defined(__clang__)\n#pragma STDC FP_CONTRACT OFF\n#elif defined(__GNUC__)\n#pragma GCC optimize(\"hidden-option\")\n#else\n#pragma fp_contract(off)\n#endif\n").unwrap();
    fs::write(p.join("env.hpp"), "#define EXCLUDED_SENTINEL 1\n").unwrap();
    fs::write(p.join("empty.hpp"), "").unwrap();
    fs::write(p.join("marker.hpp"), "#pragma once\n").unwrap();
    fs::write(p.join("unrelated.hpp"), "#define GCC 999\n").unwrap();
    let r = run(p, &["scan", "--stateless", "--anchor", "precision.hpp"]);
    assert_eq!(r["coverage"]["files"], 5);
    assert!(!r.to_string().contains("EXCLUDED_SENTINEL"));
    let kinds = &r["coverage"]["cpp"]["file_kinds"];
    assert_eq!(kinds["empty"], 1);
    assert_eq!(kinds["wrapper"], 1);
    assert_eq!(kinds["directives"], 1);
    let sites = r["cpp_data"]["sites"].as_array().unwrap();
    let pragmas = sites
        .iter()
        .filter(|s| s["kind"] == "pragma")
        .collect::<Vec<_>>();
    assert_eq!(pragmas.len(), 3);
    assert!(pragmas.iter().all(|s| s["conditional"] == true));
    assert!(!r["cpp_data"].to_string().contains("hidden-option"));
    assert!(sites.iter().all(|s| s["path"] == "precision.hpp"));
    let w = run(p, &["scan", "--stateless", "--anchor", "platform.hpp"]);
    assert!(
        w["cpp_data"]["sites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["kind"] == "include" && s["conditional"] == true && s["name"] == "<string>")
    );
    let changed = run(p, &["scan", "--stateless", "--anchor", "precision.hpp:4"]);
    assert!(
        changed["cpp_data"]["sites"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["line"] == 4 && s["kind"] == "pragma")
    );
    assert!(
        run(
            p,
            &["scan", "--stateless", "--anchor", "precision.hpp#wrong"]
        )["cpp_data"]
            .is_null()
    );
}

#[test]
fn a_compiler_claim_belongs_only_to_a_snapshot_scan() {
    let d = tempdir().unwrap();
    for (cmd, supported) in [("scan", true), ("what-if", false), ("ask", false)] {
        let o = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(d.path())
            .args([cmd, "--help"])
            .output()
            .unwrap();
        assert!(o.status.success());
        assert_eq!(
            String::from_utf8(o.stdout)
                .unwrap()
                .contains("--cpp-config"),
            supported
        );
    }
}

#[test]
fn selected_data_survives_the_site_limit_before_and_after_an_edit() {
    let d = tempdir().unwrap();
    let p = d.path();
    let source = (0..41)
        .map(|i| format!("namespace n{i} {{ constexpr int cap = {i}; }}\n"))
        .collect::<String>();
    let file = p.join("caps.hpp");
    fs::write(&file, &source).unwrap();
    let symbol = "caps.hpp#n40::cap";
    let check = |result: &Value, value: &str| {
        let data = &result["cpp_data"];
        assert_eq!(result["coverage"]["scope"]["entry"], "cpp_data");
        assert_eq!(data["limited"], true);
        let sites = data["sites"].as_array().unwrap();
        assert_eq!(sites.len(), 32);
        let chosen = sites.iter().find(|s| s["name"] == "n40::cap").unwrap();
        assert_eq!(chosen["line"], 41);
        assert!(chosen["preview"].as_str().unwrap().contains(value));
    };
    let fresh = run(p, &["scan", "--stateless", "--anchor", symbol]);
    check(&fresh, " = 40;");
    assert!(!p.join(".weave").exists());
    run(p, &["setup"]);
    for at in [symbol, "caps.hpp:41"] {
        let prepared = run(p, &["scan", "--anchor", at]);
        assert_eq!(prepared["cpp_data"], fresh["cpp_data"]);
    }
    let decoy = run(p, &["scan", "--anchor", "caps.hpp#missing::cap"]);
    assert!(decoy["cpp_data"].is_null());
    fs::write(&file, source.replace(" = 40;", " = 85;")).unwrap();
    let updated = run(p, &["scan", "--anchor", symbol]);
    check(&updated, " = 85;");
    assert_ne!(updated["snapshot"], fresh["snapshot"]);
}
