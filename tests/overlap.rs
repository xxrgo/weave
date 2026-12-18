//! A copied range is sometimes wider than a declaration. Give the user
//! precise choices without silently resolving the range or an absent name.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn scan(d: &Path, anchor: &str) -> Value {
    let p = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(d)
        .args(["scan", "--stateless", "--json", "--anchor", anchor])
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(p.status.success(), "{p:?}");
    serde_json::from_slice(&p.stdout).unwrap()
}
const DATA: &str = "class Grid:\n    def cells(self, data):\n        return data\n\n    def values(self, data):\n        result = self.cells(data)\n        return result\n\ndef later():\n    return []\n";

#[test]
fn crossing_a_boundary_leaves_the_choice_with_the_caller() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("grid.py"), DATA).unwrap();
    for range in ["grid.py:2-5", "grid.py:3-6", "grid.py:2-7"] {
        let r = scan(root, range);
        assert_eq!(r["coverage"]["scope"]["entry"], "unresolved");
        let links = r["follow"].as_array().unwrap();
        assert_eq!(links.len(), 2, "{r}");
        for (link, name) in links.iter().zip(["Grid::cells", "Grid::values"]) {
            assert_eq!(link["relation"], "narrow");
            let anchor = link["anchor"].as_str().unwrap();
            assert_eq!(anchor, format!("grid.py#{name}"));
            assert_eq!(link["to"]["path"], "grid.py");
            assert_eq!(scan(root, anchor)["coverage"]["scope"]["entry"], "syntax");
        }
        assert!(r["investigation"].get("evidence").is_none());
    }
    assert!(!root.join(".weave").exists());
}

#[test]
fn invalid_or_ambiguous_entries_do_not_acquire_surrounding_calls() {
    let project = tempfile::tempdir().unwrap();
    let root = project.path();
    fs::write(root.join("grid.py"), DATA).unwrap();
    for a in [
        "grid.py#Other::values",
        "grid.py:2-80",
        "grid.py:4",
        "grid.py:5-6",
        "grid.py:9",
    ] {
        assert!(
            !scan(root, a)["follow"].to_string().contains("narrow"),
            "{a}"
        );
    }
    fs::write(root.join("grid.py"), DATA.replace("values(", "cells(")).unwrap();
    assert!(
        !scan(root, "grid.py:2-7")["follow"]
            .to_string()
            .contains("#Grid::cells")
    );
    fs::write(root.join("grid.py"), format!("{DATA}\nif (broken")).unwrap();
    assert!(
        !scan(root, "grid.py:2-7")["follow"]
            .to_string()
            .contains("narrow")
    );
}

#[test]
fn a_large_window_still_has_a_bounded_number_of_narrow_choices() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let input = (0..90)
        .map(|n| format!("def step{n}(): return {n}\n"))
        .collect::<String>();
    fs::write(p.join("many.py"), input).unwrap();
    let r = scan(p, "many.py:20-75");
    let links = r["follow"].as_array().unwrap();
    assert_eq!(links.len(), 6);
    for (n, link) in links.iter().enumerate() {
        assert_eq!(link["anchor"], format!("many.py#step{}", n + 19));
        assert_eq!(link["from"]["line"], n + 20);
        assert_eq!(link["relation"], "narrow");
    }
}
