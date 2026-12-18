use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
fn scan(p: &Path, args: &[&str]) -> Vec<Value> {
    let data = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(["scan", "--json", "--stateless", "--limit", "5"])
        .args(args)
        .output()
        .unwrap();
    assert!(data.status.success());
    serde_json::from_slice::<Value>(&data.stdout).unwrap()["findings"]
        .as_array()
        .unwrap()
        .clone()
}

#[test]
fn check_drivers_do_not_fill_the_first_page_before_active_code() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let checks = "def combine(xs,ys):\n    for x in xs:\n        if x not in ys:\n            ys.append(x)\n\ndef last(v): return sorted(v)[-1]\ndef check_one():\n    assert replay(combine, [])\n    assert run(combine, 3)\ndef measure():\n    code = inspect_it(last)\n    assert code\n    assert run(last, [])\n";
    // No directory names or file suffixes distinguish the two implementations.
    fs::write(p.join("alpha.py"), checks).unwrap();
    fs::write(
        p.join("beta.py"),
        "def dispatch(xs): return sorted(xs)[0]\n",
    )
    .unwrap();
    for args in [vec![], vec!["--metric", "time"]] {
        let r = scan(p, &args);
        assert_eq!(r[0]["evidence"][0]["symbol"], "dispatch", "{r:?}");
        assert!(!r.iter().any(|h| h["evidence"][0]["path"] == "alpha.py"));
    }
    let data = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(["scan", "--stateless", "--json"])
        .output()
        .unwrap();
    let r: Value = serde_json::from_slice(&data.stdout).unwrap();
    let exercise = r["follow"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["relation"] == "check_example")
        .unwrap();
    assert_eq!(exercise["anchor"], "alpha.py#combine");
    assert_eq!(
        scan(p, &["--anchor", exercise["anchor"].as_str().unwrap()])[0]["kind"],
        "growth"
    );
    for args in [["--path", "alpha.py"], ["--anchor", "alpha.py#combine"]] {
        assert_eq!(scan(p, &args)[0]["kind"], "growth");
    }
    // An unrelated operation in the same module is not a test fixture.
    fs::write(
        p.join("alpha.py"),
        format!("{checks}\ndef unrelated(data): return sorted(data)[0]\n"),
    )
    .unwrap();
    assert!(
        scan(p, &[])
            .iter()
            .any(|h| h["evidence"][0]["symbol"] == "unrelated")
    );
    fs::write(
        p.join("alpha.py"),
        format!("{checks}\ndef import_batch(x,y): return combine(x,y)\n"),
    )
    .unwrap();
    assert!(
        scan(p, &[])
            .iter()
            .any(|h| h["evidence"][0]["symbol"] == "combine")
    );
    fs::write(p.join("alpha.py"), checks).unwrap();
    // Independent production use counts against the example explanation.
    fs::write(
        p.join("gamma.py"),
        "from alpha import combine\ndef adopt(a,b): combine(a,b)\n",
    )
    .unwrap();
    assert_eq!(scan(p, &[])[0]["kind"], "growth");
    fs::remove_file(p.join("gamma.py")).unwrap();
    fs::write(p.join("alpha.py"), checks.replace("assert ", "")).unwrap();
    assert_eq!(scan(p, &[])[0]["kind"], "growth");
}

#[test]
fn a_nested_candidate_and_its_peer_do_not_spend_two_slots_on_one_comparison() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("scene.py"),"def gather(items,codes):\n    for key in codes:\n        show(select(items,key))\ndef select(items,key):\n    for x in items:\n        if x.id == key: return x\n    return None\ndef convert(items): return {x.id:x for x in items}\n").unwrap();
    let r = scan(p, &[]);
    assert_eq!(r[0]["kind"], "amplification", "{r:?}");
    assert_eq!(
        r.iter()
            .filter(|h| h["evidence"].to_string().contains("alternative_definition"))
            .count(),
        1,
        "{r:?}"
    );
}

#[test]
fn a_consumed_count_over_the_same_input_requires_the_whole_key() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let source = "fn show(rows:&[Row]){for row in rows { if rows.iter().filter(|r| r.id == row.id && r.owner == row.owner).count() == 1 { emit(row); } }}";
    fs::write(p.join("grid.rs"), source).unwrap();
    let result = scan(p, &["--anchor", "grid.rs#show"]);
    assert_eq!(result[0]["kind"], "scan", "{result:?}");
    assert!(result[0]["check"].as_str().unwrap().contains("key"));
    for wrong in [
        source.replace("&&", "||"),
        source.replace("== row.owner", "== unrelated.owner"),
        source.replace(".count()", ""),
        source.replace("rows.iter()", "row.parts.iter()"),
        source.replace("r.id == row.id", "r.id != row.id"),
    ] {
        fs::write(p.join("grid.rs"), wrong).unwrap();
        assert!(
            !scan(p, &["--anchor", "grid.rs#show"])
                .iter()
                .any(|f| f["kind"] == "scan")
        );
    }
}

#[test]
fn follow_links_round_trip_when_local_caller_names_conflict() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let code = "void flush_all(){}\nvoid post(){flush_all();}\nvoid Queue::post(){}\nvoid single(){flush_all();}\nvoid duplicate(){flush_all();}\nvoid duplicate(int i){flush_all();}\n";
    fs::write(p.join("links.cpp"), code).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args([
            "scan",
            "--stateless",
            "--json",
            "--anchor",
            "links.cpp#flush_all",
        ])
        .output()
        .unwrap();
    let view: Value = serde_json::from_slice(&out.stdout).unwrap();
    let links = view["follow"].as_array().unwrap();
    assert!(links.iter().any(|e| e["anchor"] == "links.cpp#single"));
    assert!(
        !links
            .iter()
            .any(|e| e["anchor"] == "links.cpp#post" || e["anchor"] == "links.cpp#duplicate"),
        "{view}"
    );
    for link in links {
        let r = scan(p, &["--anchor", link["anchor"].as_str().unwrap()]);
        assert!(!r.is_empty(), "{}", link["anchor"]);
    }
}

#[test]
fn a_different_collection_per_row_is_not_the_same_as_querying_shared_data() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let lib = "def resolve(port, ports):\n    for other in ports:\n        if other.code == port.code: return other.name\n    return None\n";
    let caller = "def visit(orders, directory):\n    for order in orders:\n        result = resolve(order, directory)\n        book(result)\n";
    fs::write(p.join("route.py"), format!("{lib}{caller}")).unwrap();
    let lead = &scan(p, &[])[0];
    assert_eq!(lead["kind"], "amplification");
    assert!(lead["summary"].as_str().unwrap().contains("directory"));
    for body in [
        caller.replace("order, directory", "order, order.stops"),
        caller.replace("result =", "directory = order.stops\n        result ="),
        caller.replace("result =", "directory = load(order)\n        result ="),
        caller.replace("order, directory", "order, stops(order)"),
        caller
            .replace("for order in orders", "for directory in orders")
            .replace("resolve(order,", "resolve(directory,"),
    ] {
        fs::write(p.join("route.py"), format!("{lib}{body}")).unwrap();
        for r in [scan(p, &[]), scan(p, &["--anchor", "route.py#visit"])] {
            assert!(
                !r.iter().any(|h| h["kind"] == "amplification"),
                "{body} {r:?}"
            );
        }
    }
    fs::write(
        p.join("route.py"),
        format!(
            "{}{caller}",
            lib.replace("for other in ports", "for other in port.local")
        ),
    )
    .unwrap();
    assert!(!scan(p, &[]).iter().any(|h| h["kind"] == "amplification"));
}

#[test]
fn ordinary_accessors_and_disjoint_data_are_navigation_not_project_findings() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let module = "def show(nodes, page):\n    for item in nodes:\n        row = page.read(item)\n        emit(row)\n\ndef paint(xs):\n    for x in xs:\n        widget = x.active\n        query(widget, x)\n\ndef query(current, x):\n    for y in current.parts:\n        update(y, x)\n";
    fs::write(p.join("ui.py"), module).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(["scan", "--stateless", "--json"])
        .output()
        .unwrap();
    let view: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert!(view["findings"].as_array().unwrap().is_empty(), "{view}");
    assert!(
        view["follow"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["relation"] == "loop_call"),
        "{view}"
    );
    assert!(!scan(p, &["--anchor", "ui.py#paint"]).is_empty());
}

#[test]
fn shared_helpers_are_navigation_until_the_caller_policies_differ() {
    let d = tempdir().unwrap();
    let p = d.path();
    let sources = "def apply_policy(value, preview): return value\ndef first(x): return apply_policy(x, False)\ndef second(x): return apply_policy(x, False)\n";
    fs::write(p.join("ops.py"), sources).unwrap();
    assert!(scan(p, &[]).is_empty());
    let view = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(["scan", "--json", "--stateless"])
        .output()
        .unwrap();
    let r: Value = serde_json::from_slice(&view.stdout).unwrap();
    assert!(r["follow"].to_string().contains("ops.py#apply_policy"));
    fs::write(
        p.join("ops.py"),
        sources.replace(
            "def second(x): return apply_policy(x, False)",
            "def second(x): return apply_policy(x, True)",
        ),
    )
    .unwrap();
    let hits = scan(p, &[]);
    assert_eq!(hits[0]["kind"], "reuse", "{hits:?}");
    assert!(hits[0]["summary"].as_str().unwrap().contains("argument"));
    for line in [
        "def second(x): return apply_policy(x, x.ready)",
        "def second(x): return other.apply_policy(x, True)",
        "def second(x):\n    apply_policy(x, True)\n    return x",
    ] {
        fs::write(
            p.join("ops.py"),
            sources.replace("def second(x): return apply_policy(x, False)", line),
        )
        .unwrap();
        assert!(scan(p, &[]).is_empty(), "{line}");
    }
}

#[test]
fn a_mixed_item_call_can_pass_a_separate_input_to_an_inner_producer() {
    let t = tempdir().unwrap();
    let p = t.path();
    let lib = "def read_profile(src): return external.read(src)\ndef decorate(entry, palette='main'):\n    spec = read_profile(palette)\n    return spec.apply(entry)\n";
    let outer = "def build(rows, config='main'):\n    out=[]\n    for row in rows:\n        out.append(decorate(row,config))\n    return out\n";
    fs::write(p.join("cards.py"), format!("{lib}{outer}")).unwrap();
    for args in [
        vec![],
        vec!["--anchor", "cards.py#build"],
        vec!["--anchor", "cards.py#decorate"],
        vec!["--anchor", "cards.py:8"],
    ] {
        let r = scan(p, &args);
        let h = &r[0];
        assert_eq!(h["standing"], "question", "{r:?}");
        for role in [
            "outer_loop",
            "per_item_call",
            "per_item_definition",
            "batch_call",
            "candidate_definition",
        ] {
            assert!(
                h["evidence"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|e| e["role"] == role),
                "{role} {h}"
            );
        }
        assert!(h["check"].as_str().unwrap().contains("change"));
    }
    let base = format!("{lib}{outer}");
    for bad in [
        base.replace("decorate(row,config)", "decorate(row,row.theme)"),
        base.replace("decorate(row,config)", "decorate(row)"),
        base.replace("read_profile(palette)", "read_profile(entry)"),
        base.replace("spec = read_profile(palette)", "read_profile(palette)"),
        base.replace("spec =", "palette = entry.id\n    spec ="),
        base.replace("spec =", "if entry.visible:\n        spec ="),
        base.replace("out.append", "config = row.name\n        out.append"),
        base.replace(
            "spec = read_profile(palette)",
            "spec = later(lambda: read_profile(palette))",
        ),
        base.replace("read_profile(palette)", "other.read_profile(palette)"),
    ] {
        fs::write(p.join("cards.py"), &bad).unwrap();
        let result = scan(p, &[]);
        assert!(
            !serde_json::to_string(&result)
                .unwrap()
                .contains("batch_call"),
            "{bad} {result:?}"
        );
    }
}

#[test]
fn preparation_and_scanning_agree_about_checks_that_exercise_a_connected_group() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    let body = "def resolve(x): return x or 3\ndef preview(x): return resolve(x)\ndef save(x): return resolve(x)\ndef verify():\n    for callback in [resolve, preview, save]:\n        assert probe(callback)\ndef examine():\n    assert probe(preview)\n";
    fs::write(p.join("module.py"), body).unwrap();
    let status = |command: &str| {
        let out = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(p)
            .args([command, "--json"])
            .output()
            .unwrap();
        assert!(out.status.success());
        serde_json::from_slice::<Value>(&out.stdout).unwrap()["opportunities"].clone()
    };
    assert_eq!(status("setup"), serde_json::json!([]));
    assert_eq!(status("status"), serde_json::json!([]));
    assert!(scan(p, &[]).is_empty());
    assert_eq!(scan(p, &["--path", "module.py"])[0]["kind"], "opportunity");
    fs::write(
        p.join("app.py"),
        "from module import save\ndef write(x): return save(x)\n",
    )
    .unwrap();
    assert_eq!(status("status")[0]["kind"], "opportunity");
    assert_eq!(scan(p, &[])[0]["kind"], "opportunity");
}
