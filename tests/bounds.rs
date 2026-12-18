//! Reported serial observations are tied to the selected source and workload.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn invoke(root: &Path, args: &[&str], input: &str) -> Output {
    let mut process = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    process.wait_with_output().unwrap()
}

fn run(root: &Path, args: &[&str], input: &str) -> Value {
    let out = invoke(root, args, input);
    assert!(
        out.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn fixture() -> tempfile::TempDir {
    let tmp = tempdir().unwrap();
    fs::write(
        tmp.path().join("index.py"),
        "def enumerate_rows(data): return list(data)\n",
    )
    .unwrap();
    fs::write(
        tmp.path().join("workload.unknown"),
        "cold profile, local storage\n",
    )
    .unwrap();
    tmp
}

#[test]
fn an_observed_serial_budget_can_rule_out_an_entire_local_optimization() {
    let tmp = fixture();
    let root = tmp.path();
    let read = |timing| {
        run(
            root,
            &[
                "ask",
                "--anchor",
                "index.py#enumerate_rows",
                "--stateless",
                "--serial-ms",
                timing,
            ],
            "",
        )
    };
    let x = read("2000,80,1000");
    let hit = &x["findings"][0];
    assert_eq!(hit["kind"], "bound");
    assert_eq!(hit["standing"], "reported");
    assert_eq!(hit["evidence"][0]["path"], "index.py");
    assert_eq!(hit["time_bound"]["floor_us"], 1_920_000);
    assert_eq!(hit["time_bound"]["outside_needed_us"], 920_000);
    assert!(hit["check"].as_str().unwrap().contains("outside"));
    assert!(hit["objection"].as_str().unwrap().contains("overlap"));
    let y = read("16.667,10.5,8.333");
    assert_eq!(y["findings"][0]["time_bound"]["floor_us"], 6167);
    assert_eq!(y["findings"][0]["time_bound"]["outside_needed_us"], 0);
    assert_ne!(hit["id"], y["findings"][0]["id"]);
    for bad in [
        "0,0,0",
        "2,3,1",
        "1,0,-1",
        "x,5,6",
        "1,NaN,2",
        "1,0.0001,1",
        "1,0,1,2",
        "1,1",
    ] {
        assert!(
            !invoke(
                root,
                &["ask", "--anchor", "index.py:1", "--serial-ms", bad],
                ""
            )
            .status
            .success()
        );
    }
    assert!(
        !invoke(
            root,
            &[
                "ask",
                "--anchor",
                "index.py:missing",
                "--serial-ms",
                "2,1,1"
            ],
            ""
        )
        .status
        .success()
    );
    assert!(!root.join(".weave").exists());
}

#[test]
fn retained_bound_disappears_when_source_or_workload_changes() {
    let tmp = fixture();
    let root = tmp.path();
    run(root, &["setup"], "");
    let args = [
        "remember",
        "open inventory",
        "--at",
        "index.py:enumerate_rows",
        "--test",
        "workload.unknown:1",
        "--check",
        "profile one cold opening",
        "--serial-ms",
        "2000,80,1000",
    ];
    let saved = run(root, &args, "");
    assert_eq!(saved["id"], run(root, &args, "")["id"]);
    let ask = || run(root, &["ask", "--anchor", "index.py#enumerate_rows"], "");
    let current = ask();
    assert_eq!(
        current["findings"][0]["time_bound"]["outside_needed_us"],
        920_000
    );
    let proposed = run(
        root,
        &[
            "what-if",
            "--anchor",
            "index.py#enumerate_rows",
            "--replace",
            "index.py",
        ],
        "def enumerate_rows(data): return data\n",
    );
    assert!(
        proposed["before"]["findings"][0]
            .get("time_bound")
            .is_some()
    );
    assert!(proposed["after"]["findings"][0].get("time_bound").is_none());
    assert_eq!(ask(), current);
    fs::write(
        root.join("workload.unknown"),
        "warm profile, local storage\n",
    )
    .unwrap();
    let changed = ask();
    assert_eq!(changed["findings"][0]["kind"], "reopen");
    assert!(changed["findings"][0].get("time_bound").is_none());
    assert!(!changed.to_string().contains("920000"));
    assert!(
        !invoke(
            root,
            &[
                "remember",
                "unsafe",
                "--at",
                "index.py:1",
                "--serial-ms",
                "2000,80,1000"
            ],
            ""
        )
        .status
        .success()
    );
}

#[test]
fn a_new_observation_supersedes_only_the_same_goal_source_and_workload() {
    let tmp = fixture();
    let root = tmp.path();
    run(root, &["setup"], "");
    fs::write(root.join("other.py"), "other case\n").unwrap();
    let save = |timing: &str, workload: &str| {
        run(
            root,
            &[
                "remember",
                "open inventory",
                "--at",
                "index.py:enumerate_rows",
                "--test",
                workload,
                "--serial-ms",
                timing,
                "--check",
                "compare results",
            ],
            "",
        )
    };
    let older = save("2000,80,1000", "workload.unknown:1");
    let newer = save("2000,90,1000", "workload.unknown:1");
    let other = save("2000,100,1000", "other.py:1");
    let report = run(
        root,
        &["ask", "--anchor", "index.py#enumerate_rows", "--limit", "5"],
        "",
    );
    let live = report["findings"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|f| f.get("record_id"))
        .collect::<Vec<_>>();
    assert_eq!(live.len(), 2);
    assert!(live.contains(&&newer["id"]) && live.contains(&&other["id"]));
    let history = run(
        root,
        &["ask", "--anchor", older["id"].as_str().unwrap()],
        "",
    );
    assert_eq!(history["findings"][0]["time_bound"]["part_us"], 80000);
}

#[test]
fn a_reference_is_reusable_across_ask_remember_and_what_if() {
    let d = fixture();
    let p = d.path();
    run(p, &["setup"], "");
    let same = "index.py#enumerate_rows";
    let entry = run(
        p,
        &[
            "remember",
            "expansion",
            "--at",
            same,
            "--behavior-at",
            same,
            "--test",
            "workload.unknown#L1",
            "--serial-ms",
            "2.5,0.3,1",
        ],
        "",
    );
    let hit = run(p, &["ask", "--anchor", same], "");
    assert_eq!(hit["findings"][0]["record_id"], entry["id"]);
    let changed = run(
        p,
        &["what-if", "--anchor", same, "--replace", "workload.unknown"],
        "different rule\n",
    );
    assert_eq!(changed["after"]["findings"][0]["kind"], "reopen");
    assert!(changed["after"]["findings"][0].get("time_bound").is_none());
}
