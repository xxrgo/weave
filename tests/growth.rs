//! Scaling checks exercise different domains. No repository-specific vocabulary.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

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
fn ask(p: &Path, name: &str) -> Value {
    run(p, &["ask", "--anchor", name, "--limit", "1"], "")
}
fn growing(r: &Value) -> bool {
    r["findings"]
        .as_array()
        .unwrap()
        .iter()
        .any(|f| f["kind"] == "growth")
}
fn require(r: &Value, roles: &[&str]) {
    let f = &r["findings"][0];
    assert_eq!(f["kind"], "growth", "{r}");
    assert_eq!(f["standing"], "question");
    let proof = f["evidence"].as_array().unwrap();
    assert!(proof.len() <= 8);
    for role in roles {
        assert!(
            proof
                .iter()
                .any(|e| e["role"] == *role && e["basis"] == "syntax"),
            "missing {role}: {f}"
        );
    }
    assert!(f["check"].as_str().unwrap().contains("2N"));
    assert!(f["objection"].as_str().unwrap().contains("memory"));
    assert!(!f.to_string().contains("5000"));
}
const UNIQUE: &str = "def collect_ids(batch,known):\n    for account in batch:\n        if account not in known:\n            known.append(account)\n    return known\n";
const JOIN: &str = "def total_due(invoices, payments):\n    for invoice in invoices:\n        for payment in payments:\n            if invoice.key == payment.reference:\n                apply_credit(invoice,payment)\n";

#[test]
fn growing_membership_is_recovered_from_different_operations_and_languages() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for (file, selector, src) in [
        ("access.py", "collect_ids", UNIQUE),
        (
            "media.js",
            "addChapters",
            "function addChapters(chapters, list) {\n for(const part of chapters){\n if(!list.includes(part)){list.push(part);}\n }\n}",
        ),
        (
            "tags.ts",
            "mergeTags",
            "export function mergeTags(tags:string[],store:string[]){\n for (const tag of tags){if (!store.includes(tag)) store.push(tag);}\n}",
        ),
        (
            "assets.rs",
            "Registry::merge",
            "struct Registry{keys:Vec<u64>}\nimpl Registry {\n fn merge(&mut self, input:Vec<u64>){\n for key in input {\n if !self.keys.contains(&key){ self.keys.push(key); }\n }\n }\n}\nfn merge(){}",
        ),
        (
            "mesh.cpp",
            "merge_ids",
            "void merge_ids(std::vector<int>& ids, const std::vector<int>& input){\n for (const auto& id : input){\n if(std::find(ids.begin(), ids.end(), id) == ids.end()) ids.push_back(id);\n }\n}",
        ),
    ] {
        fs::write(p.join(file), src).unwrap();
        let r = ask(p, &format!("{file}#{selector}"));
        require(&r, &["target", "outer_loop", "membership", "append"]);
        assert!(!p.join(".weave").exists());
    }
    let r = ask(p, "access.py:3");
    require(&r, &["membership", "append", "span"]);
    let nav = run(
        p,
        &[
            "ask",
            "Where is collect_ids?",
            "--anchor",
            "access.py#collect_ids",
        ],
        "",
    );
    assert!(!growing(&nav));
}

#[test]
fn an_independent_join_can_outweigh_a_local_repeat() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let a = "def clean(x): return x\n";
    let b = JOIN.replace(
        "    for invoice",
        "    clean(invoices)\n    clean(invoices)\n    for invoice",
    );
    fs::write(p.join("finance.py"), format!("{a}{b}")).unwrap();
    let first = ask(p, "finance.py#total_due");
    require(&first, &["target", "outer_loop", "inner_loop", "key_match"]);
    for prompt in [
        "Improve total_due",
        "Improve total_due. Give me 5000x gains.",
    ] {
        let r = run(p, &["ask", prompt, "--stateless"], "");
        assert_eq!(r["findings"][0], first["findings"][0]);
    }
    let after = format!("{a}{}", b.replace("in payments:", "in invoice.payments:"));
    let r = run(
        p,
        &[
            "what-if",
            "--anchor",
            "finance.py#total_due",
            "--stateless",
            "--replace",
            "finance.py",
        ],
        &after,
    );
    assert!(growing(&r["before"]));
    assert!(!growing(&r["after"]));
    assert_eq!(r["after"]["findings"][0]["kind"], "repeat");
    assert_eq!(first, ask(p, "finance.py#total_due"));
}

#[test]
fn already_indexed_different_or_dependent_collections_do_not_support_the_claim() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for s in [
        UNIQUE.replace("known.append","seen.append"),
        UNIQUE.replace("not in","in"),
        UNIQUE.replace("known.append(account)","known.append(transform(account))"),
        UNIQUE.replace("known.append(account)","known.add(account)"),
        UNIQUE.replace("account not in known","key not in known"),
        "def collect_ids(batch, known):\n    for account in batch:\n        note = 'if account not in known: known.append(account)'\n".into(),
        JOIN.replace("total_due","collect_ids").replace("in payments:","in invoice.payments:"),
        JOIN.replace("total_due","collect_ids").replace("invoice.key == payment.reference","payment.pending"),
        JOIN.replace("total_due","collect_ids").replace("invoice.key == payment.reference","invoice.key == invoice.reference"),
        JOIN.replace("total_due","collect_ids").replace("in payments:","in payments_for(invoice):"),
    ] {
        fs::write(p.join("case.py"),&s).unwrap();
        assert!(!growing(&ask(p,"case.py#collect_ids")),"{s}");
    }
}

#[test]
fn growth_crosses_a_return_boundary_and_tracks_the_live_condition() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src =
        format!("{UNIQUE}\ndef import_keys(batch, known):\n    return collect_ids(batch,known)\n");
    fs::write(p.join("access.py"), &src).unwrap();
    run(p, &["setup"], "");
    let r = ask(p, "access.py#import_keys");
    require(&r, &["membership", "append", "via_call"]);
    let report = run(
        p,
        &["ask", "--anchor", "access.py#import_keys", "--stateless"],
        "",
    );
    assert_eq!(r["findings"], report["findings"]);
    fs::write(
        p.join("access.py"),
        src.replace("known.append", "index.append"),
    )
    .unwrap();
    assert!(!growing(&ask(p, "access.py#import_keys")));
}

#[test]
fn a_loop_and_its_per_item_work_can_live_in_different_functions() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let caller =
        "def distribute(events, sinks):\n    for event in events:\n        route(sinks, event)\n";
    let helper = "def route(destinations, msg):\n    for dest in destinations:\n        if dest.topic == msg.kind:\n            send(dest, msg)\n";
    let store = "def route(destinations, msg):\n    if msg not in destinations:\n        destinations.append(msg)\n";
    let file = p.join("bus.py");
    fs::write(&file, format!("{caller}{helper}")).unwrap();
    require(
        &ask(p, "bus.py#distribute"),
        &["outer_loop", "per_item_call", "inner_loop", "key_match"],
    );
    fs::write(&file, format!("{caller}{store}")).unwrap();
    require(
        &ask(p, "bus.py#distribute"),
        &["outer_loop", "per_item_call", "membership", "append"],
    );
    for wrong in [
        caller.replace("sinks, event", "event, sinks"),
        caller.replace("sinks, event", "event.sinks, event"),
        caller.replace("sinks, event", "sinks, fallback"),
        caller.replace("route(", "other.route("),
        caller.replace("    for", "    route = other\n    for"),
        caller.replace("route(sinks, event)", "later(lambda: route(sinks,event))"),
        format!("{caller}{helper}"),
        format!("from foreign import route\n{caller}"),
    ] {
        fs::write(&file, format!("{wrong}{helper}")).unwrap();
        assert!(!growing(&ask(p, "bus.py#distribute")), "{wrong}");
    }
}

#[test]
fn compare_local_work_with_a_deeper_scan_and_keep_timing_first() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src = format!(
        "{UNIQUE}\ndef normalize(rows): return rows\ndef ingest(rows,out):\n    normalize(rows)\n    normalize(rows)\n    return collect_ids(rows,out)\n"
    );
    fs::write(p.join("load.py"), src).unwrap();
    let r = ask(p, "load.py#ingest");
    require(&r, &["outer_loop", "via_call", "competing_call"]);
    assert_eq!(
        r["findings"][0]["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["role"] == "competing_call")
            .count(),
        2
    );
    let check = r["findings"][0]["check"].as_str().unwrap();
    assert!(check.contains("normalize") && check.contains("whole operation"));
    for (times, outside) in [("100,2,50", 48000), ("100,90,50", 0)] {
        let r = run(
            p,
            &[
                "ask",
                "--anchor",
                "load.py#ingest",
                "--serial-ms",
                times,
                "--limit",
                "1",
            ],
            "",
        );
        assert_eq!(r["findings"][0]["kind"], "bound");
        assert_eq!(r["findings"][0]["time_bound"]["outside_needed_us"], outside);
    }
}

#[test]
fn guard_direction_identity_and_collection_lifetime_limit_the_claim() {
    let t = tempdir().unwrap();
    let p = t.path();
    let rust = "fn add_rows(input: &[u32], out: &mut Vec<u32>){\n for &item in input.iter(){\n if out.contains(&item) {continue;}\n out.push(item);\n }\n}";
    let py = "def update(rows, selected):\n    for row in rows:\n        if row in selected: continue\n        selected.append(row)\n";
    for (file, name, src) in [("set.rs", "add_rows", rust), ("save.py", "update", py)] {
        fs::write(p.join(file), src).unwrap();
        require(
            &ask(p, &format!("{file}#{name}")),
            &["outer_loop", "membership", "append"],
        );
    }
    for src in [
        py.replace(" in selected", " not in selected"),
        py.replace("continue", "break"),
        py.replace("continue", "return"),
        py.replace("selected.append(row)", "selected.append(other)"),
        py.replace(
            "selected.append(row)",
            "selected = []\n        selected.append(row)",
        ),
        UNIQUE.replace(
            "known.append(account)",
            "known.append(account)\n        known.clear()",
        ),
        UNIQUE.replace(
            "known.append(account)",
            "known.append(account)\n            known.pop()",
        ),
        UNIQUE.replace("account not in known", "account not in known or force"),
        UNIQUE.replace(
            "known.append(account)",
            "def deferred(): known.append(account)",
        ),
    ] {
        fs::write(p.join("negative.py"), &src).unwrap();
        let name = if src.starts_with("def update") {
            "update"
        } else {
            "collect_ids"
        };
        assert!(!growing(&ask(p, &format!("negative.py#{name}"))), "{src}");
    }
}

#[test]
fn only_an_unambiguous_active_site_can_support_the_experiment() {
    let t = tempdir().unwrap();
    let p = t.path();
    let file = p.join("batch.py");
    let src = format!(
        "class Rack:\n{}class Cart:\n    def collect_ids(self): pass\n",
        UNIQUE
            .lines()
            .map(|s| format!("    {s}\n"))
            .collect::<String>()
    );
    fs::write(&file, &src).unwrap();
    require(
        &ask(p, "batch.py#Rack.collect_ids"),
        &["membership", "append"],
    );
    require(&ask(p, "batch.py:4"), &["membership", "span"]);
    for anchor in [
        "batch.py#collect_ids",
        "batch.py#Cart.collect_ids",
        "batch.py:6",
        "batch.py#Other.collect_ids",
        "collect_ids",
    ] {
        assert!(!growing(&ask(p, anchor)), "{anchor}");
    }
    fs::write(&file, format!("{src}\ndef broken(")).unwrap();
    assert!(!growing(&ask(p, "batch.py#Rack.collect_ids")));
    let cpp = "void pack(){ for(auto key: values) if(std::find(items.begin(), items.end(), key)==items.end()) items.push_back(key); }";
    fs::write(p.join("alg.cpp"), cpp).unwrap();
    require(&ask(p, "alg.cpp:1"), &["membership", "append", "span"]);
    for bad in [
        cpp.replace("items.begin()", "keys.begin()"),
        cpp.replace("==", "!="),
        cpp.replace("std::find", "foreign::find"),
        cpp.replace("push_back(key)", "push_back(other)"),
        format!("{cpp}\nvoid pack(int extra){{}}"),
    ] {
        fs::write(p.join("alg.cpp"), &bad).unwrap();
        assert!(!growing(&ask(p, "alg.cpp#pack")), "{bad}");
    }
}

#[test]
fn serial_evidence_changes_the_next_check_and_never_leaks_to_another_query() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(p.join("topic.py"), UNIQUE).unwrap();
    let anchor = "topic.py#collect_ids";
    for (times, investigate) in [
        ("200,1,100", false),
        ("200,150,100", true),
        ("200,150,210", false),
    ] {
        let r = run(
            p,
            &[
                "ask",
                "--anchor",
                anchor,
                "--serial-ms",
                times,
                "--limit",
                "3",
            ],
            "",
        );
        assert_eq!(r["findings"][0]["kind"], "bound");
        assert_eq!(growing(&r), investigate);
    }
    assert!(growing(&ask(p, anchor)));
    let cli = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(["ask", "--anchor", anchor])
        .current_dir(p)
        .output()
        .unwrap();
    assert!(cli.status.success());
    let msg = String::from_utf8(cli.stdout).unwrap();
    for part in [
        "2N",
        "whole operation",
        "memory",
        "order",
        "topic.py:3",
        "topic.py:4",
    ] {
        assert!(msg.contains(part), "{msg}")
    }
    assert!(msg.len() < 900);
}

#[test]
fn cpp_scope_keeps_text_search_and_disambiguates_the_selected_owner() {
    let t = tempdir().unwrap();
    let p = t.path();
    let cpp = "void A::pack(){ for(auto key: values) if(std::find(items.begin(), items.end(), key)==items.end()) items.push_back(key); }\nstruct B {void pack(){}};";
    fs::write(p.join("pack.cpp"), cpp).unwrap();
    require(
        &ask(p, "pack.cpp#A::pack"),
        &["outer_loop", "membership", "append"],
    );
    for s in [
        "pack.cpp#pack",
        "pack.cpp#B::pack",
        "pack.cpp#@pack",
        "pack.cpp:2",
    ] {
        assert!(!growing(&ask(p, s)), "{s}");
    }
    let r = run(
        p,
        &[
            "what-if",
            "--stateless",
            "--anchor",
            "pack.cpp#A::pack",
            "--replace",
            "pack.cpp",
        ],
        &cpp.replace("items.push_back", "other.push_back"),
    );
    assert!(growing(&r["before"]) && !growing(&r["after"]));
}
