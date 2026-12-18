//! The first investigation is an agent/tool contract. Reproduce it without
//! language input, AEL, an installed helper, a hook or retained knowledge.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn cli(root: &Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_weave"))
        .env_clear()
        .env("PATH", "")
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}
fn json(p: &Path, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    let r = cli(p, &args);
    assert!(
        r.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&r.stderr)
    );
    serde_json::from_slice(&r.stdout).unwrap()
}
const SOURCE: &str = "def pick_top(data):\n    return sorted(data)[0]\n";
#[test]
fn no_prompt_or_optional_adapter_is_needed_for_the_primary_investigation() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(p.join("service.py"), SOURCE).unwrap();
    let whole = json(p, &["scan", "--stateless"]);
    assert_eq!(whole["findings"][0]["kind"], "demand");
    let anchor = json(p, &["scan", "--anchor", "service.py#pick_top"]);
    let area = json(p, &["scan", "--path", "service.py"]);
    assert_eq!(whole["findings"], anchor["findings"]);
    assert_eq!(whole["findings"], area["findings"]);
    let fresh = cli(p, &["scan", "--metric", "time"]);
    let answer = String::from_utf8(fresh.stdout).unwrap();
    for required in ["whole", "pick_top", "service.py:2", "Check"] {
        assert!(answer.contains(required), "{answer}")
    }
    assert_eq!(fs::read_dir(p).unwrap().count(), 1);
    assert!(
        !cli(p, &["scan", "write something flattering"])
            .status
            .success()
    );
    for bad in ["..", "../outside", "/", "*.py", "D:/external", ""] {
        assert!(!cli(p, &["scan", "--path", bad]).status.success(), "{bad}");
    }
    json(p, &["setup", "--skills"]);
    let guide = json(p, &["guide", "task"])["guide"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(guide.contains("weave scan") && guide.contains("--path") && guide.contains("--anchor"));
    assert!(!guide.contains("5000") && !guide.contains("weave ask \""));
    for host in [".agents", ".claude"] {
        assert_eq!(
            fs::read_to_string(p.join(host).join("skills/weave-task/SKILL.md")).unwrap(),
            guide
        )
    }
    assert!(!p.join(".ael").exists() && !p.join(".codex/hooks.json").exists());
    assert_eq!(json(p, &["scan"])["findings"], whole["findings"]);
}
#[test]
fn an_absent_or_ambiguous_entry_never_turns_into_a_general_request() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("one.py"), SOURCE).unwrap();
    fs::write(p.join("two.py"), SOURCE).unwrap();
    for anchor in [
        "missing",
        "pick_top",
        "unknown.py#pick_top",
        "one.py#wrong",
        "one.py:55",
    ] {
        let r = json(p, &["scan", "--anchor", anchor]);
        assert!(r["findings"].as_array().unwrap().is_empty(), "{anchor} {r}");
    }
    assert_eq!(
        json(p, &["scan", "--anchor", "one.py#pick_top"])["findings"][0]["kind"],
        "demand"
    );
}

#[test]
fn the_metric_and_scope_come_from_the_agent_without_reclassifying_text() {
    let t = tempdir().unwrap();
    let p = t.path();
    for (file, src) in [
        (
            "ui/load.py",
            "def display(items):\n    return list(items)[0]\n",
        ),
        (
            "jobs/import.py",
            "async def upload(items):\n    for item in items:\n        await send(item)\n",
        ),
        (
            "jobs-extra/skip.py",
            "def skip(items):\n    return sorted(items)[0]\n",
        ),
    ] {
        let path = p.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, src).unwrap()
    }
    for (metric, observed, kind) in [
        ("throughput", "throughput", "batch"),
        ("memory", "peak_bytes", "demand"),
    ] {
        let r = json(
            p,
            &["scan", "--path", "ui", "--path", "jobs", "--metric", metric],
        );
        assert_eq!(r["investigation"]["metric"], observed);
        assert_eq!(r["findings"][0]["kind"], kind, "{r}");
        assert!(!r["findings"].to_string().contains("jobs-extra"));
    }
}

#[test]
fn ordinary_code_can_supply_a_route_to_investigate_without_a_known_fix() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::create_dir(p.join("service")).unwrap();
    let code = "from .store import materialize\n\ndef dashboard(query): return build_view(query)\ndef build_view(query):\n    if query:\n        return materialize(query)\n    return None\n";
    fs::write(p.join("service/page.py"), code).unwrap();
    fs::write(
        p.join("service/store.py"),
        "def materialize(query): return external_service(query)\n",
    )
    .unwrap();
    fs::write(
        p.join("service/test_page.py"),
        "from .page import dashboard\ndef test_dashboard(): assert dashboard('') is None\n",
    )
    .unwrap();
    let r = json(
        p,
        &["scan", "--path", "service/page.py", "--metric", "time"],
    );
    let h = &r["findings"][0];
    assert_eq!(h["kind"], "route", "{r}");
    assert_eq!(h["standing"], "question");
    let ev = h["evidence"].as_array().unwrap();
    for (name, role) in [
        ("dashboard", "target"),
        ("build_view", "intermediate_call"),
        ("materialize", "candidate_definition"),
        ("test_dashboard", "assertion"),
    ] {
        assert!(
            ev.iter().any(|e| e["symbol"] == name && e["role"] == role),
            "{h}"
        );
    }
    assert!(!h.to_string().contains("hotspot"));
    fs::write(p.join("service/page.py"), code.replace(".store", "foreign")).unwrap();
    let changed = json(p, &["scan", "--path", "service/page.py"]);
    assert!(!changed["findings"].to_string().contains("store.py"));
}

#[test]
fn a_general_scan_finds_shared_policy_once_without_a_performance_request() {
    let p = tempdir().unwrap();
    fs::write(p.path().join("charges.py"),"def price(a,flag): return a\ndef preview(a): return price(a,False)\ndef checkout(a): return price(a,True)\n").unwrap();
    let r = json(p.path(), &["scan"]);
    assert_eq!(r["findings"].as_array().unwrap().len(), 1, "{r}");
    assert_eq!(r["findings"][0]["kind"], "reuse");
}
