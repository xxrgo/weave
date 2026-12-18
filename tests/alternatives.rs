//! A comparison is a place to look. A matching implementation surface
//! cannot establish equivalent behavior or an active runtime path.
use serde_json::Value;
use std::{fs, process::Command};
use tempfile::tempdir;

fn inspect(file: &str, body: &str, anchor: Option<&str>) -> Value {
    let t = tempdir().unwrap();
    fs::write(t.path().join(file), body).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_weave"));
    cmd.current_dir(t.path())
        .args(["scan", "--json", "--stateless"]);
    if let Some(name) = anchor {
        cmd.args(["--anchor", &format!("{file}#{name}")]);
    }
    let out = cmd.output().unwrap();
    assert!(out.status.success());
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["findings"].clone()
}
fn check(r: &Value, expected: &str) {
    let hit = &r[0];
    assert_eq!(hit["kind"], "alternative", "{r}");
    assert_eq!(hit["standing"], "question");
    assert!(
        hit["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "alternative_definition" && e["symbol"] == expected)
    );
    assert!(hit["check"].as_str().unwrap().contains("same input"));
    assert!(hit["objection"].as_str().unwrap().contains("equivalent"));
}

#[test]
fn the_same_body_with_different_storage_is_a_real_choice() {
    let a = "int accumulate(std::vector<int> samples, int end)";
    let b = "int fold(const int* samples, int end)";
    let body = "{int out=0;for(int n=0;n<end;n++){out+=samples[n];}return out;}";
    let src = format!("{a}{body}\n{b}{body}");
    check(&inspect("stream.cpp", &src, Some("accumulate")), "fold");
    check(&inspect("stream.cpp", &src, None), "fold");
    let changed = format!("{a}{body}\n{b}{}", body.replace("+=", "-="));
    assert!(
        !inspect("stream.cpp", &changed, None)
            .to_string()
            .contains("alternative_definition")
    );
    let overload = src.replace("int fold(", "int accumulate(");
    assert!(
        !inspect("stream.cpp", &overload, None)
            .to_string()
            .contains("alternative_definition")
    );
}

#[test]
fn unrelated_names_can_share_a_typed_interface_and_traversal_dependency() {
    let a = "fn route(mesh:&Map, start:u32, goal:u32)->Option<u32>{let mut q=Vec::new();while let Some(cell)=q.pop(){for x in mesh.neighbors(cell){q.push(x);}} None}";
    let b = "fn traverse(mesh:&Map, start:u32, goal:u32)->Option<u32>{let mut seen=Set::new();for x in mesh.neighbors(start){seen.insert(x);} Some(goal)}";
    check(
        &inspect("roads.rs", &format!("{a}\n{b}"), Some("route")),
        "traverse",
    );
    for bad in [
        b.replace("neighbors", "contains"),
        b.replace("&Map", "&Set"),
        b.replace("Option<u32>", "Option<u64>"),
        b.replace("fn traverse", "#[test]\nfn traverse"),
    ] {
        assert!(
            !inspect("roads.rs", &format!("{a}\n{bad}"), Some("route"))
                .to_string()
                .contains("alternative_definition"),
            "{bad}"
        );
    }
}

#[test]
fn seeing_one_item_versus_a_batch_requires_a_shared_dependency_and_receiver() {
    let one = "function findOne(id){return wrap(store.get(id))}";
    let group = "function findSeveral(ids){const out=new Map();for(const key of ids){const v=store.get(key);if(v)out.set(key,v);}return wrap(out)}";
    let src = format!("{one}\n{group}\nfunction wrap(x){{return x}}");
    check(&inspect("map.js", &src, Some("findOne")), "findSeveral");
    for wrong in [
        group.replace("store.get", "other.get"),
        group.replace("wrap(out)", "another(out)"),
        group.replace("store.get(key)", "store.get(defaultKey)"),
    ] {
        assert!(
            !inspect(
                "map.js",
                &format!("{one}\n{wrong}\nfunction wrap(x){{return x}}"),
                Some("findOne")
            )
            .to_string()
            .contains("alternative_definition")
        );
    }
}

#[test]
fn unrelated_passes_do_not_match_on_a_common_local_iterator_or_a_length_query() {
    for method in ["data.len()", "cursor.advance()"] {
        let s = format!(
            "fn compress(data:&Input,id:u32)->usize{{let cursor=new_cursor();for row in data.rows{{compress_row(row);}} {method}}}\nfn repaint(data:&Input,id:u32)->usize{{let cursor=paint_cursor();for part in data.parts{{paint(part);}} {method}}}"
        );
        assert!(
            !inspect("passes.rs", &s, None)
                .to_string()
                .contains("alternative_definition")
        );
    }
}
