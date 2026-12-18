//! A second observation may be the comparison that keeps an answer current.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
fn read(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env("PATH", "")
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn has(r: &Value, kind: &str) -> bool {
    r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["kind"] == kind)
}
#[test]
fn an_explicit_result_comparison_is_counterevidence_to_eliminating_a_read() {
    for (file, body, compared, other) in [
        (
            "sample.rs",
            "fn measure(x:i64)->Result<i64,()> {Ok(x)}\nfn stable(x:i64, wanted:i64)->Result<bool,()> {\n    let initial=measure(x)?;\n    let seen=x>0;\n    if seen && measure(x)? != initial { return Ok(false); }\n    Ok(true)\n}\n",
            "!= initial",
            "!= wanted",
        ),
        (
            "worker.py",
            "def measure(x): return x\n\ndef stable(x, wanted):\n    initial=measure(x)\n    consume(x)\n    return initial == measure(x)\n",
            "initial ==",
            "wanted ==",
        ),
        (
            "page.js",
            "function measure(x){ return x; }\nfunction stable(x, wanted){\n const initial=measure(x);\n consume(x);\n const last=measure(x);\n return last !== initial;\n}\n",
            "!== initial",
            "!== wanted",
        ),
    ] {
        let tmp = tempdir().unwrap();
        let p = tmp.path();
        let anchor = format!("{file}#measure");
        let args = ["scan", "--anchor", &anchor];
        fs::write(p.join(file), body).unwrap();
        let cold = read(p, &args);
        assert!(!has(&cold, "repeat"), "{file}: {cold}");
        read(p, &["setup"]);
        assert_eq!(read(p, &args)["findings"], cold["findings"]);
        let alternative = body.replace(compared, other);
        fs::write(p.join(file), &alternative).unwrap();
        let positive = read(p, &args);
        assert!(has(&positive, "repeat"), "{file}: {positive}");
        fs::write(p.join(file), body).unwrap();
        assert!(!has(&read(p, &args), "repeat"));
    }
}
#[test]
fn two_payloads_without_a_controlled_contrast_do_not_imply_reuse() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let original = "def compose(mode, body, tag): return (mode, body, tag)\ndef edit(mode, field, tag):\n    return compose(mode, field, tag)\ndef print_card(title, tag):\n    return compose('card', title, tag)\n";
    let args = ["scan", "--anchor", "report.py#edit"];
    fs::write(p.join("report.py"), original).unwrap();
    let plain = read(p, &args);
    assert!(!has(&plain, "reuse"), "{plain}");
    assert!(plain["follow"].to_string().contains("report.py#compose"));
    fs::write(
        p.join("report.py"),
        original
            .replace("mode, field, tag)", "True, field, tag)")
            .replace("compose('card', title", "compose(False, title")
            .replace("edit(True,", "edit(mode,"),
    )
    .unwrap();
    let policy = read(p, &args);
    assert!(has(&policy, "reuse"), "{policy}");
}

#[test]
fn a_reassignment_or_comment_cannot_stand_in_for_a_comparison() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    let file = p.join("interval.py");
    let head = "def observe(x): return x\n\ndef sample(x, limit):\n";
    for (body, repeat) in [
        (
            "    return (observe(x)\n            != observe(x))\n",
            false,
        ),
        (
            "    start = observe(x)\n    end = observe(x)\n    return end != start\n",
            false,
        ),
        (
            "    start = observe(x)\n    start = limit\n    return observe(x) != start\n",
            true,
        ),
        (
            "    start = observe(x)\n    end = observe(x)\n    # return end != start\n    return end != limit\n",
            true,
        ),
        (
            "    start = observe(x)\n    end = observe(x)\n    return 'start != end'\n",
            true,
        ),
        (
            "    start = observe(x)\n    end = observe(x)\n    if start != end:\n        raise ValueError\n    return observe(x)\n",
            true,
        ),
    ] {
        fs::write(&file, format!("{head}{body}")).unwrap();
        let r = read(p, &["scan", "--anchor", "interval.py#observe"]);
        assert_eq!(has(&r, "repeat"), repeat, "{body} {r}");
    }
}
