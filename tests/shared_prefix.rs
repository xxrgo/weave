//! Compare two independently bounded readers. No names or prompts select the experiment.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
fn scan(p: &Path, a: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(a)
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
fn evidence(q: &Value, k: &str) -> Option<u64> {
    q["investigation"]["evidence"]
        .as_array()?
        .iter()
        .find(|row| row["role"] == k)?["line"]
        .as_u64()
}

#[test]
fn a_local_loop_does_not_make_a_shared_limit_depend_on_metric_selection() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("batch.py"),"def tally(items):\n    items=items[:4]\n    for item in items:\n        deliver(item)\n    return len(items)\ndef audit(items, count):\n    items=items[:20]\n    return items,count\ndef process(batch):\n    n=tally(batch)\n    return audit(batch,n)\n").unwrap();
    for metric in [None, Some("time"), Some("throughput"), Some("memory")] {
        let mut flags = vec!["scan", "--stateless", "--anchor", "batch.py#tally"];
        if let Some(m) = metric {
            flags.extend(["--metric", m])
        }
        let r = scan(p, &flags);
        assert_eq!(evidence(&r, "first_prefix"), Some(2), "{metric:?}");
        assert_eq!(evidence(&r, "second_prefix"), Some(7), "{metric:?}");
    }
}

#[test]
fn a_caller_a_measured_stage_and_a_serial_split_keep_both_limit_sites() {
    use std::{io::Write, process::Stdio};
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let code = "def inspect(x):\n    x=x[:4]\n    return len(x)\ndef label(x, tag):\n    x=x[:12]\n    return tag, x\ndef entry(x):\n    tag=inspect(x)\n    result=label(x,tag)\n    return result\n";
    fs::write(p.join("core.py"), code).unwrap();
    let first = scan(p, &["scan", "--stateless", "--anchor", "core.py#entry"]);
    let check = |q: &Value| {
        assert_eq!(evidence(q, "first_prefix"), Some(2), "{q}");
        assert_eq!(evidence(q, "second_prefix"), Some(5), "{q}");
        assert!(q["investigation"]["evidence"].as_array().unwrap().len() <= 8);
        assert!(
            q["investigation"]["follow_up"]
                .as_str()
                .unwrap()
                .contains("flag")
        );
    };
    check(&first);
    for at in ["core.py#inspect", "core.py#label", "core.py:2", "core.py:5"] {
        check(&scan(p, &["scan", "--stateless", "--anchor", at]));
    }
    for at in ["core.py#inspect", "core.py#label", "core.py:8"] {
        let q = scan(
            p,
            &[
                "scan",
                "--stateless",
                "--anchor",
                at,
                "--split-ms",
                "1.479,0.033",
            ],
        );
        check(&q);
        assert_eq!(q["findings"][0]["time_bound"]["floor_us"], 1446);
    }
    for with_time in [false, true] {
        let mut sample = serde_json::json!({"snapshot":first["snapshot"],"at":"core.py#inspect","via":"core.py:8","calls":1});
        if with_time {
            sample["serial"] = serde_json::json!({"total_us":1479,"part_us":33});
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(p)
            .args(["scan", "--observe", "--stateless", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(sample.to_string().as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        let q: Value = serde_json::from_slice(&out.stdout).unwrap();
        check(&q);
        assert_eq!(evidence(&q, "reported_call"), Some(8));
        assert_eq!(evidence(&q, "reported_target"), Some(1));
        assert_eq!(q["reported"]["calls"], 1);
        assert_eq!(q["findings"][0]["time_bound"].is_object(), with_time);
    }
}

#[test]
fn one_reopened_handoff_keeps_the_relevant_live_comparison() {
    let d = tempdir().unwrap();
    let p = d.path();
    let code = "def one(data):\n    data=data[:8]\n    return data\n\ndef two(data, found):\n    data=data[:12]\n    return found, data\n\ndef render(items):\n    value=one(items)\n    return two(items, value)\n";
    fs::write(p.join("pipe.py"), code).unwrap();
    fs::write(p.join("task.py"), "def deliver(raw): return raw\n").unwrap();
    fs::write(p.join("policy.txt"), "prior\n").unwrap();
    fs::write(p.join("case.txt"), "run regression\n").unwrap();
    let warm = || scan(p, &["scan", "--path", "pipe.py", "--metric", "memory"]);
    let cold = warm();
    assert_eq!(evidence(&cold, "second_prefix"), Some(6));
    let current = scan(p, &["setup"]);
    let note = scan(
        p,
        &[
            "remember",
            "preserve the view",
            "--at",
            "task.py#deliver",
            "--at",
            "policy.txt:1",
            "--watch-handoff",
            "pipe.py#render",
            "--test",
            "case.txt",
            "--check",
            "compare all outputs",
            "--caveat",
            "Check input length.",
            "--revisit",
            "the policy changes.",
        ],
    );
    scan(
        p,
        &[
            "recheck",
            note["id"].as_str().unwrap(),
            "--snapshot",
            current["snapshot"].as_str().unwrap(),
            "--passed",
            "initial review",
        ],
    );
    fs::write(p.join("policy.txt"), "changed\n").unwrap();
    let changed = warm();
    assert_eq!(
        changed["findings"][0]["connections"][0]["standing"],
        "recheck"
    );
    let direct = scan(p, &["ask", "--anchor", note["id"].as_str().unwrap()]);
    assert_eq!(direct["findings"][0]["kind"], "reopen");
    assert_eq!(
        direct["findings"][0]["objection"],
        "Check input length. Revisit when the policy changes."
    );
    assert_eq!(changed["investigation"], cold["investigation"]);
    let outside = scan(p, &["scan", "--path", "task.py"]);
    assert!(evidence(&outside, "second_prefix").is_none());
    fs::write(p.join("pipe.py"), code.replace("data[:12]", "data[1:]")).unwrap();
    let newer = warm();
    assert_eq!(
        newer["findings"][0]["connections"][0]["standing"],
        "recheck"
    );
    assert!(evidence(&newer, "second_prefix").is_none());
    assert_eq!(evidence(&newer, "input_again"), Some(11));
}
#[test]
fn either_reader_can_have_the_larger_limit_and_rebinding_breaks_the_link() {
    let d = tempdir().unwrap();
    let p = d.path();
    let s = "def first(xs, limit):\n    xs=xs[:limit]\n    return len(xs)\n\ndef finish(info, seq):\n    seq=seq[:40]\n    return (info,seq)\n\ndef run(raw, n):\n    flags=first(raw,n)\n    return finish(flags,raw)\n\ndef action(raw):\n    return run(raw,5)\n";
    let file = p.join("records.py");
    fs::write(&file, s).unwrap();
    let run = || scan(p, &["scan", "--anchor", "records.py#run"]);
    for a in [
        "records.py#run",
        "records.py:10",
        "records.py:11",
        "records.py#action",
    ] {
        let v = scan(p, &["scan", "--anchor", a, "--stateless"]);
        assert_eq!(evidence(&v, "first_prefix"), Some(2), "{v}");
        assert_eq!(evidence(&v, "second_prefix"), Some(6));
        let ask = &v["investigation"];
        assert!(ask["evidence"].as_array().unwrap().len() <= 8);
        assert!(ask["follow_up"].as_str().unwrap().contains("copies"));
    }
    let first = run();
    scan(p, &["setup"]);
    assert_eq!(first["investigation"], run()["investigation"]);
    for bad in [
        "seq=seq[::40]",
        "seq=seq[1:40]",
        "seq=other[:40]",
        "seq=seq[:40:2]",
        "seq=seq[40:]",
        "seq=seq.take(40)",
        "seq=other; seq=seq[:40]",
        "seq=info[:40]",
        "seq=other\n    seq=seq[:40]",
        "if flag:\n        seq=seq[:40]",
    ] {
        fs::write(&file, s.replace("seq=seq[:40]", bad)).unwrap();
        let q = run();
        assert!(evidence(&q, "first_prefix").is_none(), "{bad} {q}");
    }
    fs::write(file, s).unwrap();
    assert_eq!(first["investigation"], run()["investigation"]);
}

#[test]
fn other_languages_need_the_same_two_local_observations() {
    for (ext, s) in [
        (
            "js",
            "function shape(xs){\n  xs=xs.slice(0,40);\n  return xs;}\nfunction last(raw,v){\n  raw=raw.slice(0,11);\n  return [v,raw];}\nfunction run(x){\n  const a=shape(x);\n  return last(x,a);}\n",
        ),
        (
            "ts",
            "function shape(xs:number[]){\n  xs=xs.slice(0,40);\n  return xs;}\nfunction last(raw:number[],v:number[]){\n  raw=raw.slice(0,11);\n  return [v,raw];}\nfunction run(x:number[]){\n  const a=shape(x);\n  return last(x,a);}\n",
        ),
        (
            "rs",
            "fn shape(xs:&[u8])->usize{\n    let xs=&xs[..40];\n    xs.len()}\nfn last(row:&[u8],v:usize)->usize{\n    let row=&row[..11];\n    row.len()+v}\nfn run(raw:&[u8])->usize{\n    let n=shape(raw);\n    last(raw,n)}\n",
        ),
    ] {
        let d = tempdir().unwrap();
        let p = d.path();
        let file = format!("sample.{ext}");
        fs::write(p.join(&file), s).unwrap();
        let v = scan(
            p,
            &["scan", "--stateless", "--anchor", &format!("{file}#run")],
        );
        assert_eq!(evidence(&v, "first_prefix"), Some(2), "{ext} {v}");
        assert_eq!(evidence(&v, "second_prefix"), Some(5));
    }
}
