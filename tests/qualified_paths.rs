//! A qualified call can keep an operation's name across a module boundary.
//! Recursion, ambiguity and the walk budget remain independent checks.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn scan(dir: &Path, anchor: &str, prepared: bool) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_weave"));
    cmd.env_clear()
        .env("PATH", "")
        .current_dir(dir)
        .args(["scan", "--json", "--anchor", anchor]);
    if !prepared {
        cmd.arg("--stateless");
    }
    let r = cmd.output().unwrap();
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    let mut doc: Value = serde_json::from_slice(&r.stdout).unwrap();
    doc.as_object_mut().unwrap().remove("mode");
    doc
}
fn demand(r: &Value) -> bool {
    r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|v| v["kind"] == "demand")
}
fn limited(r: &Value) -> bool {
    r["coverage"]["scope"]["stops"]
        .as_array()
        .is_some_and(|xs| xs.iter().any(|x| x["reason"] == "limit"))
}
fn files(d: &Path, prefix: &str, callee: &str) {
    fs::create_dir_all(d.join("src/ui")).unwrap();
    fs::write(d.join("src/lib.rs"), "mod ui;\n").unwrap();
    fs::write(d.join("src/ui.rs"), "mod public;\nmod inner;\n").unwrap();
    fs::write(
        d.join("src/ui/public.rs"),
        format!("pub fn count(xs: Vec<u32>) -> usize {{ {prefix}::{callee}(xs) }}\n"),
    )
    .unwrap();
    fs::write(d.join("src/ui/inner.rs"),format!("pub fn {callee}(xs: Vec<u32>) -> usize {{ xs.into_iter().map(|n| n*2).collect::<Vec<_>>().len() }}\n")).unwrap();
}
const ENTRY: &str = "src/ui/public.rs#count";
#[test]
fn a_qualified_wrapper_and_its_renamed_equivalent_keep_the_same_evidence() {
    for module in ["crate::ui::inner", "super::inner"] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        for name in ["different", "count"] {
            files(p, module, name);
            let r = scan(p, ENTRY, false);
            assert!(demand(&r), "{module}::{name}: {}", r["findings"]);
            let proof = r["findings"]
                .as_array()
                .unwrap()
                .iter()
                .find(|f| f["kind"] == "demand")
                .unwrap()["evidence"]
                .as_array()
                .unwrap();
            for key in ["src/ui/public.rs", "src/ui/inner.rs"] {
                assert!(proof.iter().any(|e| e["path"] == key), "{proof:?}");
            }
        }
        assert!(!p.join(".weave").exists());
        assert!(
            Command::new(env!("CARGO_BIN_EXE_weave"))
                .env_clear()
                .env("PATH", "")
                .current_dir(p)
                .arg("setup")
                .output()
                .unwrap()
                .status
                .success()
        );
        assert_eq!(scan(p, ENTRY, true), scan(p, ENTRY, false));
        fs::write(p.join("src/ui.rs"), "mod public;\n").unwrap();
        assert!(!demand(&scan(p, ENTRY, true)));
    }
}
#[test]
fn missing_or_ambiguous_modules_and_real_self_calls_stay_unresolved() {
    for prefix in [
        "super::inner",
        "super::missing",
        "super::public",
        "elsewhere",
        "self",
    ] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        files(p, prefix, "count");
        if prefix == "super::inner" {
            fs::create_dir(p.join("src/ui/inner")).unwrap();
            fs::copy(p.join("src/ui/inner.rs"), p.join("src/ui/inner/mod.rs")).unwrap();
        }
        assert!(!demand(&scan(p, ENTRY, false)), "{prefix}");
    }
    for parent in [
        "mod inner;\n",
        "mod public;\n#[path=\"custom.rs\"] mod inner;\n",
        "mod public;\nuse crate::inner;\n",
        "mod public;\nmod inner {}\n",
    ] {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        files(p, "super::inner", "count");
        fs::write(p.join("src/ui.rs"), parent).unwrap();
        assert!(!demand(&scan(p, ENTRY, false)), "{parent}");
    }
}

#[test]
fn comments_cannot_hide_a_rust_module_override() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for prefix in ["crate::ui::inner", "super::inner"] {
        files(p, prefix, "count");
        fs::write(
            p.join("src/ui/private.rs"),
            "pub fn count(_:Vec<u32>)->usize { 12 }\n",
        )
        .unwrap();
        for trivia in [
            "// per build\n",
            "/* alternate */\n",
            "/// docs\n// spacer\n",
        ] {
            fs::write(
                p.join("src/ui.rs"),
                format!("mod public;\n{trivia}mod inner;\n"),
            )
            .unwrap();
            assert!(demand(&scan(p, ENTRY, false)));
            for attr in ["#[path=\"private.rs\"]", "#[cfg(any())]"] {
                fs::write(
                    p.join("src/ui.rs"),
                    format!("mod public;\n{attr}\n{trivia}mod inner;\n"),
                )
                .unwrap();
                assert!(!demand(&scan(p, ENTRY, false)), "{prefix} {attr} {trivia}");
            }
        }
    }
}
#[test]
fn a_cycle_candidate_does_not_hide_an_exhausted_entry_budget() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    for call in [
        "count(xs)",
        "super::missing::count(xs)",
        "crate::ui::inner::count(xs)",
    ] {
        files(p, "crate::ui::inner", "count");
        let body = format!(
            "pub fn count(xs: Vec<u32>) -> usize {{\n{}    {call}\n}}\n",
            "    note();\n".repeat(32)
        );
        fs::write(p.join("src/ui/public.rs"), body).unwrap();
        let r = scan(p, ENTRY, false);
        assert!(
            limited(&r) && r["status"] == "partial",
            "{call}: {}",
            r["coverage"]
        );
        assert!(!limited(&scan(p, "src/ui/public.rs:2", false)));
    }
}
