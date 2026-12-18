use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn query(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env("PATH", "")
        .args(["scan", "--json", "--stateless"])
        .args(args)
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
fn stop_at_the_last_admitted_call_without_naming_an_excluded_dependency() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(
        p.join("start.py"),
        "from other import build\ndef run(items):\n    log(items)\n    return build(items)\n",
    )
    .unwrap();
    fs::write(
        p.join("other.py"),
        "from layer import resolve\ndef build(items):\n    return resolve(items)\n",
    )
    .unwrap();
    fs::write(
        p.join("layer.py"),
        "password=LEAK_SENTINEL\ndef resolve(items): return sorted(items)[0]\n",
    )
    .unwrap();
    for args in [
        ["--anchor", "start.py#run"],
        ["--path", "start.py"],
        ["--anchor", "start.py:4"],
    ] {
        let r = query(p, &args);
        let stop = &r["coverage"]["scope"]["stops"][0];
        assert_eq!(stop["at"]["path"], "other.py", "{r}");
        assert_eq!(stop["at"]["line"], 3);
        assert_eq!(stop["via"]["line"], 4);
        assert_eq!(stop["reason"], "unavailable_import");
        assert!(stop["next"].as_str().unwrap().contains("trace"));
        assert!(!r.to_string().contains("layer.py") && !r.to_string().contains("LEAK_SENTINEL"));
    }
    let r = query(p, &["--anchor", "start.py:3"]);
    assert!(!r.to_string().contains("other.py"));
    fs::write(
        p.join("layer.py"),
        "def resolve(items): return sorted(items)[0]\n",
    )
    .unwrap();
    let r = query(p, &["--anchor", "start.py#run"]);
    assert_eq!(r["findings"][0]["kind"], "demand", "{r}");
    assert!(!r.to_string().contains("unavailable_import"));
}

#[test]
fn a_longer_path_offers_a_concrete_next_entry_without_claiming_the_third_call() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("steps.py"),"def launch(x): return relay(x)\ndef relay(x): return redraw(x)\ndef redraw(x): return pick(x)\ndef pick(x): return sorted(x)[0]\n").unwrap();
    let r = query(p, &["--anchor", "steps.py#launch"]);
    assert_ne!(r["findings"][0]["kind"], "demand", "{r}");
    let link = r["follow"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["relation"] == "continue")
        .expect("continuation");
    assert_eq!(link["anchor"], "steps.py#redraw");
    assert_eq!(link["from"]["line"], 1);
    assert_eq!(link["also_from"]["line"], 2);
    let next = query(p, &["--anchor", link["anchor"].as_str().unwrap()]);
    assert_eq!(next["findings"][0]["kind"], "demand", "{next}");
    fs::write(p.join("steps.py"),"def launch(x): return relay(x)\ndef relay(x): return unknown.redraw(x)\ndef redraw(x): return pick(x)\ndef pick(x): return sorted(x)[0]\n").unwrap();
    let broken = query(p, &["--anchor", "steps.py#launch"]);
    assert!(!broken["follow"].to_string().contains("#redraw"));
    assert_eq!(
        broken["coverage"]["scope"]["stops"][0]["reason"], "receiver",
        "{broken}"
    );
}

#[test]
fn limits_explain_an_action_without_reviving_the_wrong_symbol() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("asset.custom"), "entry construct\n").unwrap();
    fs::write(
        p.join("list.py"),
        format!(
            "def build(x):\n{}    return choose(x)\ndef choose(x): return sorted(x)[0]\n",
            "    audit(x)\n".repeat(40)
        ),
    )
    .unwrap();
    let r = query(p, &["--anchor", "list.py#build"]);
    assert_eq!(r["status"], "partial", "{r}");
    let b = &r["coverage"]["scope"]["stops"][0];
    assert_eq!(b["reason"], "limit");
    assert!(b["next"].as_str().unwrap().contains("range"));
    let exact = query(p, &["--anchor", "list.py:42"]);
    assert_eq!(exact["findings"][0]["kind"], "demand", "{exact}");
    let missing = query(p, &["--anchor", "list.py#gone"]);
    assert!(missing["findings"].as_array().unwrap().is_empty());
    assert!(missing["coverage"]["scope"]["next"].is_string());
    let text = query(p, &["--path", "asset.custom"]);
    assert!(text["coverage"]["scope"]["gaps"][0]["next"].is_string());
}

fn prepared(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env("PATH", "")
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
fn revisit_a_live_downstream_requirement_even_without_a_new_detector() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    let util = "def persist(x): return x\n";
    fs::write(p.join("disk.py"), util).unwrap();
    let src = "from disk import persist\ndef close(x):\n    audit(x)\n    write_out(x)\ndef write_out(x):\n    persist(x)\n";
    fs::write(p.join("screen.py"), src).unwrap();
    fs::write(p.join("proof.txt"), "crash test\n").unwrap();
    let entry = ["scan", "--anchor", "screen.py#close"];
    assert!(!prepared(p, &entry).to_string().contains("sync required"));
    prepared(p, &["setup"]);
    prepared(
        p,
        &[
            "remember",
            "durable close",
            "--at",
            "disk.py:persist",
            "--must-hold",
            "sync required",
            "--test",
            "proof.txt:1",
            "--blocker",
            "synchronous acknowledgement",
            "--check",
            "terminate after close",
        ],
    );
    for args in [
        entry,
        ["scan", "--path", "screen.py"],
        ["scan", "--anchor", "screen.py:4"],
    ] {
        let report = prepared(p, &args);
        let hit = &report["findings"][0];
        assert_eq!(hit["kind"], "route", "{report}");
        assert_eq!(hit["connections"][0]["standing"], "reported", "{report}");
        assert!(hit.to_string().contains("sync required"));
        assert!(
            hit["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["path"] == "screen.py" && e["line"] == 6)
        );
    }
    assert!(!query(p, &entry[1..]).to_string().contains("sync required"));
    for key in ["screen.py:3", "screen.py#absent"] {
        assert!(
            !prepared(p, &["scan", "--anchor", key])
                .to_string()
                .contains("sync required")
        )
    }
    fs::write(p.join("proof.txt"), "run on two drives\n").unwrap();
    let report = prepared(p, &entry);
    assert_eq!(
        report["findings"][0]["connections"][0]["standing"],
        "recheck"
    );
    assert_eq!(
        report["findings"][0]["connections"][0]["foundations"]["behavior"]["check_state"],
        "changed"
    );
    fs::write(
        p.join("screen.py"),
        src.replace("    persist(x)", "    external.persist(x)"),
    )
    .unwrap();
    assert!(!prepared(p, &entry).to_string().contains("sync required"));
    fs::write(p.join("screen.py"), src).unwrap();
    fs::remove_file(p.join("proof.txt")).unwrap();
    assert!(!prepared(p, &entry).to_string().contains("sync required"));
}

#[test]
fn changed_saved_work_can_coexist_with_an_unrelated_project_finding() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("cold.py"), "def arrival(item): return item\n").unwrap();
    fs::write(
        p.join("hot.py"),
        "def winner(rows): return sorted(rows)[0]\n",
    )
    .unwrap();
    prepared(p, &["setup"]);
    prepared(
        p,
        &[
            "remember",
            "arrival order",
            "--at",
            "cold.py:arrival",
            "--blocker",
            "arrival is stable",
            "--check",
            "replay letters",
        ],
    );
    fs::write(p.join("cold.py"), "def arrival(item): return item.index\n").unwrap();
    let r = prepared(p, &["scan"]);
    assert_eq!(r["findings"][0]["kind"], "demand", "{r}");
    assert_eq!(r["findings"][1]["kind"], "reopen", "{r}");
    assert!(!r["findings"][0].to_string().contains("arrival order"));
    for scoped in [
        vec!["scan", "--path", "hot.py"],
        vec!["scan", "--anchor", "hot.py#winner"],
        vec!["scan", "--limit", "1"],
        vec!["scan", "--stateless"],
    ] {
        assert!(!prepared(p, &scoped).to_string().contains("arrival order"));
    }
}

#[test]
fn show_a_shared_explicit_recheck_once_without_losing_either_obligation() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(
        p.join("api.py"),
        "def flush(x): return x\ndef retry(y): return y\n",
    )
    .unwrap();
    fs::write(p.join("rules.txt"), "serial writes\n").unwrap();
    prepared(p, &["setup"]);
    for (key, need, check) in [
        ("flush", "finish before exit", "close and reopen"),
        ("retry", "avoid duplicates", "retry after timeout"),
    ] {
        prepared(
            p,
            &[
                "remember",
                key,
                "--intent-id",
                key,
                "--at",
                &format!("api.py:{key}"),
                "--premise",
                "delivery",
                "--premise-at",
                "rules.txt:1",
                "--must-hold",
                need,
                "--blocker",
                "serial writes",
                "--check",
                check,
            ],
        );
    }
    let history = fs::read(p.join(".weave/records.v1.json")).unwrap();
    fs::write(p.join("rules.txt"), "concurrent writes\n").unwrap();
    let r = prepared(p, &["scan"]);
    assert_eq!(r["findings"].as_array().unwrap().len(), 1, "{r}");
    let lead = &r["findings"][0];
    assert_eq!(lead["kind"], "shared");
    assert_eq!(lead["standing"], "recheck");
    assert_eq!(lead["shared"]["goal_count"], 2);
    let text = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(["scan", "--limit", "1"])
        .output()
        .unwrap()
        .stdout;
    let text = String::from_utf8(text).unwrap();
    for g in lead["shared"]["goals"].as_array().unwrap() {
        for key in ["check", "must_hold", "record_id"] {
            assert!(text.contains(g[key].as_str().unwrap()), "{text}");
        }
    }
    assert_eq!(fs::read(p.join(".weave/records.v1.json")).unwrap(), history);
    let scoped = prepared(p, &["scan", "--anchor", "api.py#flush"]);
    assert!(!scoped.to_string().contains("retry after timeout"));
    fs::write(p.join("rules.txt"), "serial writes\n").unwrap();
    let reverted = prepared(p, &["scan"]);
    assert!(
        !reverted["findings"]
            .as_array()
            .unwrap()
            .iter()
            .any(|f| f["standing"] == "recheck")
    );
}

#[test]
fn choose_the_range_before_spending_the_follow_budget() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let mut src = String::from("def run(x):\n");
    for i in 0..110 {
        src.push_str(&format!("    stage_{i}(x)\n"));
    }
    for i in 0..110 {
        src.push_str(&format!("def stage_{i}(x): return x\n"));
    }
    fs::write(p.join("large.py"), src).unwrap();
    let r = query(p, &["--anchor", "large.py:111"]);
    let links = &r["follow"];
    assert!(links.to_string().contains("#stage_109"), "{r}");
    assert_eq!(links.as_array().unwrap().len(), 1);
    assert!(r["coverage"]["scope"].get("stops").is_none());
    let invalid = query(p, &["--anchor", "large.py:109-999"]);
    assert!(invalid.get("follow").is_none());
    let r = query(p, &["--path", "absent"]);
    assert!(r["coverage"]["scope"]["next"].is_string(), "{r}");
}

#[test]
fn unconnected_names_must_not_hide_the_actual_missing_import() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("app.py"),"from tasks import launch\ndef view(payload):\n    a=payload.split('x')\n    b=sorted(a,key=lambda word: word.strip())\n    return launch(b)\n").unwrap();
    fs::write(
        p.join("unrelated.py"),
        "def split(x):return x\ndef strip():return 1\n",
    )
    .unwrap();
    let r = query(p, &["--anchor", "app.py#view"]);
    let stops = r["coverage"]["scope"]["stops"].as_array().unwrap();
    assert_eq!(stops.len(), 1, "{stops:?}");
    assert_eq!(stops[0]["at"]["line"], 5);
    assert_eq!(stops[0]["reason"], "unavailable_import");
}

#[test]
fn typed_status_points_to_an_admitted_call_when_the_callback_import_is_absent() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("front.ts"),"import { normalize } from './domain';\nregister((data) => {\n  return normalize(data);\n});\n").unwrap();
    for args in [["--path", "front.ts"], ["--anchor", "front.ts:2-4"]] {
        let r = query(p, &args);
        let stop = &r["coverage"]["scope"]["stops"][0];
        assert_eq!(stop["reason"], "unavailable_import", "{r}");
        assert_eq!(stop["at"]["line"], 3);
        assert!(!r.to_string().contains("domain"));
    }
}
