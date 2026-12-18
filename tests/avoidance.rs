//! Ask about one helper and verify that the proposed change can cross its
//! immediate boundary without claiming any runtime measurement or success.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

const RULES: &str = "def compile_rules(pattern): return pattern.upper()\n\
def render_rows(rows, pattern):\n    output=[]\n    for row in rows:\n        rules=compile_rules(pattern)\n        output.append((row,rules))\n    return output\n";
const SKIP: &str = "def fetch_details(key): return key\n\
def preview(key, visible):\n    details = fetch_details(key)\n    if not visible:\n        return None\n    return details\n";

fn run(root: &Path, args: &[&str], body: &str) -> Value {
    let mut p = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .arg("--json")
        .current_dir(root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    let out = p.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{:?}: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn query(p: &Path, at: &str) -> Value {
    run(p, &["ask", "--anchor", at, "--limit", "1"], "")
}
fn has(f: &Value, role: &str) -> bool {
    f["evidence"]
        .as_array()
        .is_some_and(|v| v.iter().any(|e| e["role"] == role))
}
#[test]
fn ordinary_leaf_request_reaches_the_work_that_could_disappear() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("batch.py"), RULES).unwrap();
    let first = query(p, "batch.py#compile_rules");
    let f = &first["findings"][0];
    assert!(has(f, "batch_call"), "{first}");
    assert_eq!(f["standing"], "question");
    for (role, line) in [
        ("target", 2),
        ("batch_call", 5),
        ("loop", 4),
        ("candidate_definition", 1),
    ] {
        assert!(
            f["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["role"] == role && e["line"] == line && e["path"] == "batch.py")
        );
    }
    assert!(f["summary"].as_str().unwrap().contains("render_rows"));
    assert!(f["check"].as_str().unwrap().contains("empty"));
    assert!(f["objection"].as_str().unwrap().contains("effects"));
    assert!(!p.join(".weave").exists());
    for prompt in [
        "Optimize compile_rules",
        "Optimize compile_rules. Find 5000x gains.",
        "Improve render_rows",
    ] {
        let result = run(p, &["ask", prompt, "--stateless"], "");
        assert_eq!(result["findings"][0], *f, "{prompt}: {result}");
    }
    let nav = run(p, &["ask", "Where is compile_rules?"], "");
    assert_eq!(nav["findings"][0]["kind"], "lookup");
    run(p, &["setup"], "");
    assert_eq!(
        query(p, "batch.py#compile_rules")["findings"],
        first["findings"]
    );
    let replacement = RULES.replace("rules=compile_rules(pattern)", "rules=compile_rules(row)");
    let proposed = run(
        p,
        &[
            "what-if",
            "--anchor",
            "batch.py#compile_rules",
            "--replace",
            "batch.py",
        ],
        &replacement,
    );
    assert!(has(&proposed["before"]["findings"][0], "batch_call"));
    assert!(!has(&proposed["after"]["findings"][0], "batch_call"));
    assert_eq!(
        query(p, "batch.py#compile_rules")["findings"],
        first["findings"]
    );
    assert_eq!(fs::read_to_string(p.join("batch.py")).unwrap(), RULES);
}

#[test]
fn per_item_values_mutations_and_deferred_work_do_not_earn_a_batch_proposal() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for source in [
        RULES.replace("rules=compile_rules(pattern)", "rules=compile_rules(row)"),
        RULES.replace("for row in rows", "for pattern in rows"),
        RULES.replace("rules=compile", "pattern = row\n        rules=compile"),
        RULES.replace("rules=compile", "change(pattern)\n        rules=compile"),
        RULES.replace("rules=compile", "rules=lambda: compile"),
        RULES
            .replace("for row in rows:", "rules=None\n    for row in rows:")
            .replace(
                "rules=compile",
                "if rules is None:\n            rules=compile",
            ),
        RULES.replace("rules=compile", "rules=other.compile"),
        RULES.replace(
            "rules=compile_rules(pattern)",
            "rules=compile_rules(pattern.strip())",
        ),
    ] {
        fs::write(p.join("batch.py"), &source).unwrap();
        let result = query(p, "batch.py#compile_rules");
        assert!(
            !has(&result["findings"][0], "batch_call"),
            "{source}: {result}"
        );
    }
}

#[test]
fn a_later_independent_exit_can_remove_the_whole_call() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("preview.py"), SKIP).unwrap();
    for at in [
        "preview.py#fetch_details",
        "preview.py#preview",
        "preview.py:3",
    ] {
        let report = query(p, at);
        let f = &report["findings"][0];
        assert!(
            has(f, "avoidable_call") && has(f, "later_guard") && has(f, "candidate_definition"),
            "{at}: {report}"
        );
        assert!(f["objection"].as_str().unwrap().contains("errors"));
        assert!(f["check"].as_str().unwrap().contains("both"));
    }
    for source in [
        SKIP.replace("not visible", "not details"),
        SKIP.replace("return None", "return details"),
        SKIP.replace("if not visible", "if valid(key)"),
        SKIP.replace("if not visible", "if details is None"),
        SKIP.replace("if not visible", "consume(details)\n    if not visible"),
    ] {
        fs::write(p.join("preview.py"), &source).unwrap();
        assert!(
            !has(
                &query(p, "preview.py#fetch_details")["findings"][0],
                "avoidable_call"
            ),
            "{source}"
        );
    }
}

#[test]
fn borrowing_an_input_alone_is_not_a_policy_difference() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    let code = "fn verify(data:&[u8])->bool{!data.is_empty()}\nfn load(data:Vec<u8>)->bool{verify(&data)}\nfn decode(data:&[u8])->bool{verify(data)}\n";
    fs::write(p.join("cache.rs"), code).unwrap();
    let report = query(p, "cache.rs#load");
    assert_eq!(report["findings"][0]["kind"], "lookup", "{report}");
}

#[test]
fn a_test_can_lead_through_a_delegator_to_the_batch_boundary() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(
        root.join("batch.py"),
        format!("{RULES}\ndef render_preview(rows, pattern): return render_rows(rows, pattern)\n"),
    )
    .unwrap();
    fs::write(root.join("test_screen.py"),"from batch import render_preview\ndef test_screen_labels():\n    assert render_preview([1,2], 'pattern')\n").unwrap();
    let report = query(root, "test_screen.py#test_screen_labels");
    let lead = &report["findings"][0];
    for role in [
        "batch_call",
        "loop",
        "via_call",
        "test_call",
        "candidate_definition",
    ] {
        assert!(has(lead, role), "{role}: {report}");
    }
    assert!(lead["evidence"].as_array().unwrap().len() <= 8);
}
