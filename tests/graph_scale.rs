//! Check the public scope and the actual edges. A graph can fit on disk
//! while its last callers are still missing from the project map.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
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
fn source_and_index_limits_are_visible_to_clients() {
    let temp = tempfile::tempdir().unwrap();
    let guide = run(temp.path(), &["guide", "project"]);
    assert_eq!(guide["limits"]["bytes"], 512 << 20);
    assert_eq!(guide["limits"]["graph_bytes"], 512 << 20);
    assert_eq!(guide["limits"]["files"], 100_000);
}

#[test]
fn map_keeps_every_resolved_link_across_large_directories() {
    let temp = tempfile::tempdir().unwrap();
    let p = temp.path();
    let mut inventory = Vec::new();
    for i in 0..34 {
        let folder = p.join(format!("area{i}"));
        fs::create_dir(&folder).unwrap();
        let mut body = format!("def accept_{i}(x): return x\n");
        for j in 0..250 {
            let caller = format!("send_{i}_{j}");
            body.push_str(&format!("def {caller}(x): return accept_{i}(x)\n"));
            inventory.push((
                format!("area{i}/io.py#{caller}"),
                format!("area{i}/io.py#accept_{i}"),
            ));
        }
        fs::write(folder.join("io.py"), body).unwrap();
    }
    inventory.sort();
    let fresh = run(p, &["map", "--stateless"]);
    assert!(!p.join(".weave").exists());
    assert_eq!(fresh["skipped_calls"], 0);
    let mut links: Vec<_> = fresh["links"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            (
                e["from"].as_str().unwrap().to_owned(),
                e["to"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    links.sort();
    assert_eq!(links.len(), inventory.len());
    assert!(links == inventory);
    let setup = run(p, &["setup"]);
    let warm = run(p, &["map"]);
    assert_eq!(setup["snapshot"], fresh["snapshot"]);
    assert!(warm["links"] == fresh["links"]);
    assert_eq!(run(p, &["status"])["reused"], 34);
}
