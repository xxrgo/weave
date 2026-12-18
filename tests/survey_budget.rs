use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn query(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .env_clear()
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
const END: &str = "def project(code):\n    return code.upper()\n\ndef produce(rows, code):\n    out = []\n    for row in rows:\n        spelling = project(code)\n        out.append((spelling,row))\n    return out\n";
fn noise(call: &str) -> String {
    (0..300).map(|i|format!("def item{i}(rows):\n    for row in rows:\n        {call}(row)\n        local=row\n    return rows\n")).collect()
}

#[test]
fn impossible_edges_do_not_spend_the_budget_before_a_later_batch() {
    let d = tempfile::tempdir().unwrap();
    let root = d.path();
    fs::write(root.join("last.py"), END).unwrap();
    let reference = query(root, &["scan", "--stateless"]);
    assert_eq!(reference["findings"][0]["kind"], "probe");
    for name in ["print", "external"] {
        fs::write(root.join("early.py"), noise(name)).unwrap();
        let result = query(root, &["scan", "--stateless"]);
        assert_eq!(result["status"], "found", "{result}");
        assert_eq!(result["findings"], reference["findings"]);
    }
    assert!(!root.join(".weave").exists());
    query(root, &["setup"]);
    let warm = query(root, &["scan"]);
    assert_eq!(warm["findings"], reference["findings"]);
    // An edit can supply a declaration for the previously missing operation.
    fs::write(
        root.join("early.py"),
        format!("def external(s): return s.strip()\n{}", noise("external")),
    )
    .unwrap();
    let busy = query(root, &["scan"]);
    assert_eq!(busy["status"], "partial", "{busy}");
    assert!(
        busy["coverage"]["reasons"]
            .to_string()
            .contains("call-path budget")
    );
    let selected = query(root, &["scan", "--anchor", "last.py#produce"]);
    assert!(selected["findings"].to_string().contains("batch_call"));
    fs::write(root.join("early.py"), noise("external")).unwrap();
    assert_eq!(query(root, &["scan"]), warm);
}

#[test]
fn a_late_renamed_producer_survives_unresolved_earlier_projections() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("provider.py"),
        "def hydrate(value):\n    if value.bad: raise ValueError()\n    return value\n",
    )
    .unwrap();
    let filler: String = (0..130)
        .map(|i| format!("def probe{i}(x):\n    return unavailable{i}(x).payload\n"))
        .collect();
    fs::write(p.join("client.py"),format!("from provider import hydrate as read\n{filler}\ndef summary(x):\n    return read(x).units\n")).unwrap();
    let anchor = query(p, &["scan", "--anchor", "client.py#summary", "--stateless"]);
    assert!(
        anchor["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("hydrate"),
        "{anchor}"
    );
    for opts in [
        &["scan", "--stateless"][..],
        &["scan", "--path", "client.py", "--stateless"],
    ] {
        let r = query(p, opts);
        assert_eq!(r["investigation"], anchor["investigation"], "{r}");
        assert_ne!(r["status"], "partial", "{r}");
    }
    assert!(!p.join(".weave").exists());
}
