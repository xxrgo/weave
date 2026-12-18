//! A changed evidence set is never an acceptance signal.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;
fn call(p: &Path, args: &[&str], body: &str) -> std::process::Output {
    let mut q = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .current_dir(p)
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    q.stdin.take().unwrap().write_all(body.as_bytes()).unwrap();
    let out = q.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out
}
fn run(p: &Path, args: &[&str], body: &str) -> Value {
    let mut a = args.to_vec();
    a.push("--json");
    serde_json::from_slice(&call(p, &a, body).stdout).unwrap()
}
#[test]
fn recheck_the_claim_even_when_the_evidence_id_or_the_selected_path_disappears() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    let base = "def choose(data): return sorted(data)[0]\n";
    fs::write(p.join("select.py"), base).unwrap();
    let args = [
        "what-if",
        "--scan",
        "--anchor",
        "select.py#choose",
        "--replace",
        "select.py",
    ];
    let preview = |body: &str| run(p, &args, body);
    assert!(preview(base).get("challenges").is_none());
    let moved = preview(&format!("\n{base}"));
    assert_eq!(moved["withdrawn"].as_array().unwrap().len(), 1);
    assert_eq!(moved["challenges"][0]["reason"], "same_question", "{moved}");
    let reduced = preview("def changed(data): return 12\n");
    assert_eq!(
        reduced["challenges"][0]["reason"], "coverage_changed",
        "{reduced}"
    );
    assert_eq!(
        preview("def choose(data): return (\n")["challenges"][0]["reason"],
        "coverage_changed"
    );
    let proposal = "def choose(data): return min(data)\n";
    let plain = preview(proposal);
    let c = &plain["challenges"][0];
    assert_eq!(c["reason"], "not_listed");
    assert_eq!(c["previous"], plain["before"]["findings"][0]["id"]);
    assert_eq!(c["check"], plain["before"]["findings"][0]["check"]);
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], "");
    run(
        p,
        &[
            "remember",
            "select first",
            "--at",
            "select.py:choose",
            "--must-hold",
            "keep empty input error",
            "--blocker",
            "min raises a different error",
            "--check",
            "replay no rows",
        ],
        "",
    );
    let cache = fs::read(p.join(".weave/graph.v1")).unwrap();
    let notes = fs::read(p.join(".weave/records.v1.json")).unwrap();
    let changed = preview(proposal);
    let contract = &changed["challenges"][0]["obligations"][0];
    assert_eq!(contract["must_hold"], "keep empty input error", "{changed}");
    assert_eq!(contract["check"], "replay no rows");
    let text = String::from_utf8(call(p, &args, proposal).stdout).unwrap();
    assert!(
        text.contains("replay no rows") && text.contains("Challenge"),
        "{text}"
    );
    let web =
        String::from_utf8(call(p, &[&args[..], &["--html"]].concat(), proposal).stdout).unwrap();
    assert!(web.contains("not_listed") && web.contains("replay no rows"));
    assert_eq!(fs::read(p.join(".weave/graph.v1")).unwrap(), cache);
    assert_eq!(fs::read(p.join(".weave/records.v1.json")).unwrap(), notes);
    assert_eq!(fs::read_to_string(p.join("select.py")).unwrap(), base);
}

#[test]
fn lookup_keeps_the_rejection_and_retry_condition_even_without_a_structural_finding() {
    let root = tempdir().unwrap();
    let p = root.path();
    fs::write(p.join("read.py"), "def fetch(xs): return xs[0]\n").unwrap();
    run(p, &["setup"], "");
    let saved = run(
        p,
        &[
            "remember",
            "Preserve selection",
            "--at",
            "read.py:fetch",
            "--alternative",
            "use existing queue",
            "--blocker",
            "queue reverses ties",
            "--caveat",
            "empty queue raises",
            "--revisit",
            "earliest equal item survives",
            "--must-hold",
            "return the same object",
            "--check",
            "compare two equal entries",
        ],
        "",
    );
    let args = [
        "what-if",
        "--scan",
        "--anchor",
        "read.py#fetch",
        "--replace",
        "read.py",
    ];
    let q = run(p, &args, "def fetch(xs): return xs[-1]\n");
    let o = &q["challenges"][0]["obligations"][0];
    assert_eq!(o["record_id"], saved["id"], "{q}");
    assert_eq!(o["blocker"], "queue reverses ties");
    assert_eq!(o["alternative"], "use existing queue");
    assert_eq!(o["caveat"], "empty queue raises");
    assert_eq!(o["revisit"], "earliest equal item survives");
    let text = String::from_utf8(call(p, &args, "def fetch(xs): return xs[-1]\n").stdout).unwrap();
    for term in [
        "Challenge",
        "use existing queue",
        "queue reverses ties",
        "empty queue raises",
        "earliest equal item survives",
    ] {
        assert!(text.contains(term), "{text}");
    }
    assert!(
        run(p, &args, "def fetch(xs): return xs[0]\n")
            .get("challenges")
            .is_none()
    );
}

#[test]
fn a_reported_alternative_tracks_only_its_selected_route_and_independent_checks() {
    let root = tempdir().unwrap();
    let p = root.path();
    let write = |name: &str, text: &str| fs::write(p.join(name), text).unwrap();
    write(
        "use.py",
        "from reader import first as get\ndef issue(xs): return get(xs)\ndef unrelated(xs): return xs\n",
    );
    write("reader.py", "def first(xs): return sorted(xs)[0]\n");
    write(
        "candidate.py",
        "from bridge import order as select\ndef reuse(xs): return select(xs)\n",
    );
    let bridge = "from table import lookup as fetch\ndef order(xs): return fetch(xs)\n";
    write("bridge.py", bridge);
    let old = "def lookup(xs): return xs[-1]\n";
    let new = "def lookup(xs): return xs[0]\n";
    write("table.py", old);
    write("decoy.py", old);
    write(
        "checks.py",
        "def tie(): return True\ndef empty(): return True\n",
    );
    let scan = |name: &str| run(p, &["scan", "--anchor", name, "--limit", "1"], "");
    let goal = "use.py#issue";
    assert_eq!(scan(goal)["findings"][0]["kind"], "demand");
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], "");
    let mut ids = vec![];
    for (title, check) in [("keep identity", "tie"), ("preserve errors", "empty")] {
        let r = run(
            p,
            &[
                "remember",
                title,
                "--at",
                "reader.py#first",
                "--alternative",
                "read the existing index",
                "--alternative-at",
                "candidate.py#reuse",
                "--watch-calls",
                "2",
                "--must-hold",
                title,
                "--blocker",
                "later item wins",
                "--revisit",
                "first equal row wins",
                "--test",
                &format!("checks.py:{check}"),
                "--check",
                check,
            ],
            "",
        );
        ids.push(r["id"].as_str().unwrap().to_owned());
    }
    let book = fs::read(p.join(".weave/records.v1.json")).unwrap();
    let current = scan(goal);
    let links = &current["findings"][0]["connections"];
    assert_eq!(links.as_array().unwrap().len(), 2, "{current}");
    assert_eq!(links[0]["standing"], "reported");
    let path = &links[0]["foundations"]["reasoning"]["alternative_evidence"];
    assert_eq!(path[0]["path"], "candidate.py");
    assert_eq!(path[1]["path"], "bridge.py");
    assert_eq!(path[2]["path"], "table.py");
    assert!(current["follow"].to_string().contains("candidate.py"));
    assert!(
        !scan("use.py#unrelated")
            .to_string()
            .contains("later item wins")
    );
    assert!(
        !scan("decoy.py#lookup")
            .to_string()
            .contains("later item wins")
    );
    write("decoy.py", new);
    assert_eq!(scan(goal)["findings"], current["findings"]);
    let args = [
        "what-if",
        "--scan",
        "--anchor",
        goal,
        "--replace",
        "table.py",
    ];
    let proposal = run(p, &args, new);
    let c = &proposal["challenges"][0];
    assert_eq!(c["obligations"].as_array().unwrap().len(), 2, "{proposal}");
    assert_eq!(c["reason"], "alternative_changed");
    assert_eq!(c["obligations"][0]["changed"][0]["path"], "table.py");
    assert_eq!(scan(goal)["findings"], current["findings"]);
    write("table.py", new);
    let reopened = scan(goal);
    assert_eq!(
        reopened["findings"][0]["connections"][0]["standing"],
        "recheck"
    );
    assert_eq!(
        run(p, &["impact"], "")["findings"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert!(
        scan("table.py#lookup")
            .to_string()
            .contains("later item wins")
    );
    run(
        p,
        &[
            "recheck",
            &ids[0],
            "--snapshot",
            reopened["snapshot"].as_str().unwrap(),
            "--passed",
            "earlier object retained",
        ],
        "",
    );
    let impact = run(p, &["impact"], "");
    assert_eq!(impact["findings"].as_array().unwrap().len(), 1);
    assert_eq!(impact["findings"][0]["record_id"], ids[1]);
    write("bridge.py", &bridge.replace("table", "decoy"));
    let rebound = scan(goal);
    assert!(
        rebound["findings"][0]["connections"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v["standing"] == "recheck")
    );
    assert!(
        !scan("table.py#lookup")
            .to_string()
            .contains("later item wins")
    );
    write("bridge.py", &bridge.replace("table", "absent"));
    let broken = scan(goal);
    assert!(!broken.to_string().contains("later item wins"));
    assert!(
        broken["coverage"]["reasons"]
            .to_string()
            .contains("unresolved")
    );
    assert_eq!(fs::read(p.join(".weave/records.v1.json")).unwrap(), book);
}

#[test]
fn a_proposal_that_selects_one_arm_must_still_exercise_the_displaced_contract() {
    let root = tempdir().unwrap();
    let p = root.path();
    let prefix = "from original import replay as slow\nfrom compact import restore as fast\n";
    let base = format!(
        "{prefix}def recover(xs,history):\n    if history:\n        return slow(xs)\n    else:\n        return fast(xs)\n"
    );
    fs::write(p.join("gate.py"), &base).unwrap();
    fs::write(p.join("original.py"), "def replay(xs): return xs.copy()\n").unwrap();
    fs::write(p.join("compact.py"), "def restore(xs): return xs[-1:]\n").unwrap();
    fs::write(p.join("other.py"), "def restore(xs): return xs\n").unwrap();
    let args = [
        "what-if",
        "--scan",
        "--anchor",
        "gate.py#recover",
        "--replace",
        "gate.py",
    ];
    for (keep, want, lost) in [
        ("fast", "compact.py", "original.py"),
        ("slow", "original.py", "compact.py"),
    ] {
        let body = format!("{prefix}def recover(xs,history): return {keep}(xs)\n");
        for flags in [vec!["--stateless"], vec![]] {
            let r = run(p, &[args.as_slice(), &flags].concat(), &body);
            let c = &r["challenges"][0];
            assert_eq!(c["reason"], "branch_removed", "{r}");
            assert_eq!(c["branch"]["guard"]["line"], 4);
            assert_eq!(c["branch"]["displaced"]["path"], lost);
            assert_eq!(c["branch"]["selected"]["path"], want);
            assert_eq!(c["branch"]["proposed_call"]["line"], 3);
        }
        if !p.join(".weave").exists() {
            run(p, &["setup"], "");
        }
    }
    let body = format!("{prefix}def recover(xs,history): return fast(xs)\n");
    for wrong in [
        body.replace("compact", "other"),
        body.replace("fast(xs)", "fast(history)"),
        body.replace("fast(xs)", "unknown.fast(xs)"),
        body.replace("xs,history", "xs,fast"),
        body.replace("return fast(xs)", "return lambda: fast(xs)"),
        base.clone(),
    ] {
        let r = run(p, &args, &wrong);
        assert!(r["challenges"][0].get("branch").is_none(), "{r}");
    }
    assert_eq!(fs::read_to_string(p.join("gate.py")).unwrap(), base);
}

#[test]
fn redirect_to_a_rejected_option_identifies_the_proposed_call_without_conflating_a_decoy() {
    let d = tempdir().unwrap();
    let p = d.path();
    let base = "from batch import first as fast\ndef choose(xs): return sorted(xs)[0]\n";
    fs::write(p.join("old.py"), base).unwrap();
    for file in ["batch.py", "decoy.py"] {
        fs::write(p.join(file), "def first(xs): return min(xs)\n").unwrap();
    }
    run(p, &["setup"], "");
    run(
        p,
        &[
            "remember",
            "order",
            "--at",
            "old.py:choose",
            "--alternative-at",
            "batch.py:first",
            "--blocker",
            "empty inputs changed errors",
            "--must-hold",
            "IndexError on empty",
            "--check",
            "pass an empty list",
        ],
        "",
    );
    let args = [
        "what-if",
        "--scan",
        "--anchor",
        "old.py#choose",
        "--replace",
        "old.py",
    ];
    let proposed = base.replace("sorted(xs)[0]", "fast(xs)");
    let r = run(p, &args, &proposed);
    let c = &r["challenges"][0];
    assert_eq!(c["reason"], "prior_option_selected", "{r}");
    let proof = &c["obligations"][0]["proposed_use"];
    assert_eq!(proof["call"]["path"], "old.py");
    assert_eq!(proof["target"]["path"], "batch.py");
    assert_eq!(proof["call"]["line"], 2);
    for bad in [
        proposed.replace("batch", "decoy"),
        proposed.replace("fast(xs)", "lambda: fast(xs)"),
        proposed.replace("fast(xs)", "obj.fast(xs)"),
        proposed.replace("batch", "absent"),
        proposed.replace("choose(xs)", "choose(xs,fast)"),
    ] {
        let r = run(p, &args, &bad);
        assert!(
            r["challenges"][0]["obligations"][0]
                .get("proposed_use")
                .is_none(),
            "{r}"
        );
    }
}

#[test]
fn a_watch_refuses_ambiguous_or_deferred_paths_without_writing_anything() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("policy.py"), "def order(xs): return sorted(xs)[0]\n").unwrap();
    run(p, &["setup"], "");
    for bad in [
        "return lambda: order(xs)",
        "return obj.order(xs)",
        "return cb(order)",
        "return order()",
        "return order(xs) if xs else 3",
        "return unknown(xs)",
        "order=other; return order(xs)",
    ] {
        fs::write(
            p.join("gate.py"),
            format!("from policy import order\ndef entry(xs): {bad}\n"),
        )
        .unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(p)
            .env("PATH", "")
            .args([
                "remember",
                "fallback",
                "--at",
                "policy.py:order",
                "--alternative-at",
                "gate.py:entry",
                "--watch-calls",
                "1",
                "--check",
                "test invalid input",
            ])
            .output()
            .unwrap();
        assert!(!output.status.success(), "accepted {bad}");
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("returned call"),
            "{bad} {:?}",
            output.stderr
        );
        assert!(!p.join(".weave/records.v1.json").exists());
    }
}

#[test]
fn a_strong_local_question_keeps_a_relevant_returned_policy_at_limit_one() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("terms.py"),
        "def charge(x): return len(x)\ndef cached(x): return x\n",
    )
    .unwrap();
    let source = "from terms import charge\ndef bill(xs,seen):\n    for x in xs:\n        if x not in seen:\n            seen.append(x)\n    return charge(seen)\n";
    fs::write(p.join("gate.py"), source).unwrap();
    run(p, &["setup"], "");
    run(
        p,
        &[
            "remember",
            "order of fees",
            "--at",
            "terms.py:charge",
            "--alternative-at",
            "terms.py:cached",
            "--blocker",
            "stale total",
            "--check",
            "vary one fee",
        ],
        "",
    );
    let args = ["scan", "--anchor", "gate.py#bill", "--limit", "1"];
    let r = run(p, &args, "");
    let f = &r["findings"][0];
    assert_eq!(f["kind"], "growth", "{r}");
    assert_eq!(f["connections"][0]["check"], "vary one fee", "{r}");
    assert!(f["evidence"].as_array().unwrap().len() <= 8);
    assert!(
        !run(p, &["scan", "--anchor", "gate.py:3", "--limit", "1"], "")
            .to_string()
            .contains("stale total")
    );
    for bad in [
        source.replace("return charge(seen)", "charge(seen)\n    return seen"),
        source.replace("from terms", "from missing"),
        source.replace("charge(seen)", "foreign.charge(seen)"),
    ] {
        fs::write(p.join("gate.py"), &bad).unwrap();
        let other = run(p, &args, "");
        // A real side call can still be navigated in project context.
        // It cannot support the claim that the local result is returned through it.
        assert!(other["findings"][0].get("connections").is_none(), "{other}");
        assert!(!other["findings"].to_string().contains("returned_call"));
        if bad.contains("return charge") || bad.contains("foreign.") {
            assert!(!other.to_string().contains("stale total"), "{other}");
        } else {
            assert!(other["context"].to_string().contains("terms.py#charge"));
        }
    }
}

#[test]
fn losing_a_watched_hop_warns_only_a_caller_that_still_reaches_the_primary() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("main.py"),"from worker import retrieve\ndef submit(xs): return retrieve(xs)\ndef local(xs): return xs\n").unwrap();
    fs::write(p.join("worker.py"), "def retrieve(xs): return xs\n").unwrap();
    fs::write(
        p.join("second.py"),
        "from data import copy\ndef reuse(xs): return copy(xs)\n",
    )
    .unwrap();
    fs::write(p.join("data.py"), "def copy(xs): return xs.copy()\n").unwrap();
    run(p, &["setup"], "");
    run(
        p,
        &[
            "remember",
            "selection",
            "--at",
            "worker.py:retrieve",
            "--alternative-at",
            "second.py:reuse",
            "--watch-calls",
            "1",
            "--blocker",
            "stale data",
            "--check",
            "swap elements",
        ],
        "",
    );
    let scan = |entry: &str| run(p, &["scan", "--anchor", entry], "");
    assert!(scan("main.py#submit").to_string().contains("stale data"));
    fs::write(
        p.join("second.py"),
        "from missing import copy\ndef reuse(xs): return copy(xs)\n",
    )
    .unwrap();
    let r = scan("main.py#submit");
    assert!(!r.to_string().contains("stale data"));
    assert!(
        r["coverage"]["reasons"].to_string().contains("unresolved"),
        "{r}"
    );
    assert!(
        !scan("main.py#local")["coverage"]["reasons"]
            .to_string()
            .contains("unresolved")
    );
}
