//! A fresh project can be mapped without setup, AEL, a prompt or a network.
mod support;
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Output, Stdio},
};
use tempfile::tempdir;

fn run(p: &Path, args: &[&str], input: &str) -> Output {
    let mut child = support::authorized()
        .current_dir(p)
        .args(args)
        .env_clear()
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    child.wait_with_output().unwrap()
}
fn read(p: &Path, args: &[&str], input: &str) -> Value {
    let output = run(p, &[args, &["--json"]].concat(), input);
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn get(p: &Path, args: &[&str]) -> Value {
    read(p, args, "")
}
fn setup(p: &Path) -> String {
    get(p, &["setup"])["snapshot"].as_str().unwrap().into()
}
fn area<'a>(m: &'a Value, name: &str) -> &'a Value {
    m["areas"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["id"] == name)
        .unwrap_or_else(|| panic!("missing {name} in {m}"))
}
fn file<'a>(m: &'a Value, name: &str) -> &'a Value {
    m["areas"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|a| a["files"].as_array().unwrap())
        .find(|a| a["path"] == name)
        .unwrap_or_else(|| panic!("missing {name} in {m}"))
}
fn base(p: &Path) {
    for folder in ["entry", "billing", "store", "misleading", "tests"] {
        fs::create_dir(p.join(folder)).unwrap();
    }
    for (name, text) in [
        (
            "entry/web.py",
            "from billing.cart import total\ndef charge(items):\n    return total(items)\n",
        ),
        (
            "billing/cart.py",
            "from store.items import price\ndef total(items):\n    return price(items)\n",
        ),
        ("store/items.py", "def price(items):\n    return items[0]\n"),
        ("misleading/items.py", "def price(items):\n    return 25\n"),
        (
            "tests/test_web.py",
            "from entry.web import charge\ndef test_free():\n    assert charge([0]) == 0\n",
        ),
        ("notes.md", "See the checkout guide.\n"),
    ] {
        fs::write(p.join(name), text).unwrap();
    }
}
fn declared() -> Value {
    json!({"components":[
        {"id":"orders","owns":["entry/**"],"statement":"Accept a basket","forbids":["prices"]},
        {"id":"totals","owns":["billing/cart.py"],"statement":"Calculate amounts"},
        {"id":"prices","owns":["store/**"],"statement":"Read price by position"}
    ],"invariants":[{"entity":"invariant.free","statement":"Zero must survive a lookup.","scope":["prices"]}]})
}
fn save(p: &Path, data: &Value) -> Value {
    let snapshot = setup(p);
    read(
        p,
        &["map", "--from", "-", "--save", "--snapshot", &snapshot],
        &data.to_string(),
    )
}
#[test]
fn all_files_and_only_grounded_calls_are_present_without_a_model_or_a_setup() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let cold = get(p, &["map", "--stateless"]);
    assert!(!p.join(".weave").exists());
    assert_eq!(cold["coverage"]["files"], 6);
    assert_eq!(cold["summary"]["reviewed"], 0);
    assert_eq!(cold["summary"]["declared"], 0);
    assert!(cold["areas"].as_array().unwrap().len() >= 5);
    for path in [
        "entry/web.py",
        "billing/cart.py",
        "store/items.py",
        "misleading/items.py",
        "notes.md",
        "tests/test_web.py",
    ] {
        assert_eq!(file(&cold, path)["review"], "unreviewed");
    }
    let first = &cold["links"].as_array().unwrap();
    assert!(
        first.iter().any(|x| x["from"] == "entry/web.py#charge"
            && x["to"] == "billing/cart.py#total"
            && x["line"] == 3),
        "{first:?}"
    );
    assert!(
        first
            .iter()
            .any(|x| x["from"] == "tests/test_web.py#test_free" && x["kind"] == "test")
    );
    assert!(!first.iter().any(|x| x["to"] == "misleading/items.py#price"));
    let setup = get(p, &["setup"]);
    assert_eq!(setup["project_map"]["areas"], cold["summary"]["areas"]);
    assert_eq!(setup["agent_initialization"]["state"], "not_reported");
    let warm = get(p, &["map"]);
    for field in ["areas", "links", "coverage", "summary"] {
        assert_eq!(cold[field], warm[field], "{field}");
    }
    assert!(!p.join(".ael").exists());
    assert!(!p.join(".codex").exists());
}
#[test]
fn supplied_components_have_live_boundaries_and_survive_a_restart() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let data = declared();
    let preview = read(p, &["map", "--stateless", "--from", "-"], &data.to_string());
    assert!(!p.join(".weave").exists());
    let mapped = save(p, &data);
    assert_eq!(preview["areas"], mapped["areas"]);
    assert_eq!(mapped["summary"]["declared"], 3);
    assert_eq!(area(&mapped, "orders")["forbids"], json!(["prices"]));
    assert!(
        area(&mapped, "prices")
            .to_string()
            .contains("Zero must survive")
    );
    let focus = get(p, &["map", "--area", "orders"]);
    assert_eq!(focus["areas"].as_array().unwrap().len(), 1);
    assert_eq!(area(&focus, "orders")["files"][0]["path"], "entry/web.py");
    assert!(
        focus["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["to_area"] == "totals")
    );
    let status = get(p, &["status"]);
    assert_eq!(status["project_map"]["declared"], 3);
    assert_eq!(status["agent_initialization"]["state"], "not_reported");
    let again = get(p, &["map"]);
    assert_eq!(again["areas"], mapped["areas"]);
    assert_eq!(get(p, &["map", "--stateless"])["summary"]["declared"], 0);
}
#[test]
fn review_can_be_done_in_batches_and_tracks_changed_inputs_individually() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for i in 0..48 {
        let dir = p.join(format!("worker{i}"));
        fs::create_dir(&dir).unwrap();
        fs::write(
            dir.join("queue.py"),
            format!("def put(x): return x + {i}\n"),
        )
        .unwrap();
    }
    let signature = setup(p);
    let fresh = get(p, &["map", "--gaps"]);
    assert_eq!(fresh["areas"].as_array().unwrap().len(), 48);
    assert!(
        fresh["areas"]
            .as_array()
            .unwrap()
            .iter()
            .all(|a| a["next"]["anchor"].is_string())
    );
    let mut args = vec!["finish-init", "--snapshot", &signature];
    let names = (0..40)
        .map(|i| format!("worker{i}/queue.py"))
        .collect::<Vec<_>>();
    for name in &names {
        args.extend(["--path", name.as_str()]);
    }
    assert_eq!(get(p, &args)["reviewed_paths"], 40);
    let review = |id: &str, hash: &str| get(p, &["finish-init", "--snapshot", hash, "--path", id]);
    assert_eq!(
        review("worker40/queue.py", &signature)["reviewed_paths"],
        41
    );
    assert_eq!(
        get(p, &["map", "--gaps"])["areas"]
            .as_array()
            .unwrap()
            .len(),
        7
    );
    fs::write(p.join("worker11/queue.py"), "def put(x): return x + 37\n").unwrap();
    fs::remove_file(p.join("worker24/queue.py")).unwrap();
    let drift = get(p, &["map"]);
    assert_eq!(drift["summary"]["reviewed"], 39);
    assert_eq!(drift["summary"]["changed"], 1);
    assert_eq!(drift["summary"]["missing"], 1);
    assert_eq!(file(&drift, "worker11/queue.py")["review"], "changed");
    assert_eq!(file(&drift, "worker10/queue.py")["review"], "current");
    assert!(!run(p, &args, "").status.success());
    let hash = drift["snapshot"].as_str().unwrap();
    review("worker42/queue.py", hash);
    let current = get(p, &["map"]);
    assert_eq!(current["summary"]["reviewed"], 40);
    assert_eq!(current["summary"]["changed"], 1);
    review("worker11/queue.py", hash);
    assert_eq!(get(p, &["map"])["summary"]["changed"], 0);
}

#[test]
fn a_declared_test_and_reason_reach_a_specific_entry_without_executing_anything() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let mut data = declared();
    data["contracts"] = json!([{"id":"operation.prices.lookup","kind":"operation","scope":["prices"],
        "statement":"Select a price by position","at":["store/items.py#price"],
        "tests":["tests/test_web.py#test_free"],"because":"A zero price is valid",
        "alternatives":["Replacing all false values charges free orders"],"gaps":["The test does not cover fees"]}]);
    let map = save(p, &data);
    assert_eq!(map["summary"]["bound_tests"], 1, "{map}");
    assert_eq!(
        area(&map, "prices")["contracts"][0],
        "operation.prices.lookup"
    );
    let args = ["scan", "--anchor", "store/items.py#price"];
    let first = get(p, &args);
    let contact = &first["context"]["contracts"][0];
    assert_eq!(contact["because"], "A zero price is valid", "{first}");
    assert_eq!(contact["tests"][0], "tests/test_web.py#test_free");
    assert_eq!(contact["changed"], 0);
    let revision = first["context"]["revision"].as_str().unwrap();
    let other = get(p, &["scan", "--anchor", "misleading/items.py#price"]);
    assert!(!other.to_string().contains("A zero price is valid"));
    assert!(
        !get(p, &["scan", "--anchor", "store/items.py#missing"])
            .to_string()
            .contains("Zero must survive")
    );
    assert!(
        !get(
            p,
            &["scan", "--stateless", "--anchor", "store/items.py#price"]
        )
        .to_string()
        .contains("price is valid")
    );
    let proposal = read(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "store/items.py#price",
            "--replace",
            "tests/test_web.py",
        ],
        "def test_other(): assert True\n",
    );
    let removed = &proposal["after"]["context"]["contracts"][0];
    assert_eq!(proposal["after"]["status"], "partial");
    assert_eq!(removed["missing"], 1, "{proposal}");
    assert!(!removed.to_string().contains("test_free"));
    assert_eq!(get(p, &args), first);
    fs::write(p.join("tests/test_web.py"), "def test_free(): assert 1\n").unwrap();
    let after = get(p, &args);
    assert_eq!(after["context"]["contracts"][0]["changed"], 1);
    assert_eq!(after["context"]["revision"], revision);
    let previous = fs::read(p.join(".weave/architecture.v1.json")).unwrap();
    let signature = setup(p);
    save(p, &data);
    assert_eq!(
        fs::read(p.join(".weave/architecture.v1.json")).unwrap(),
        previous
    );
    let replaced = read(
        p,
        &[
            "map",
            "--from",
            "-",
            "--save",
            "--snapshot",
            &signature,
            "--replace",
            revision,
        ],
        &data.to_string(),
    );
    assert_eq!(replaced["contracts"][0]["changed"], 0);
    assert_ne!(replaced["summary"]["revision"], revision);
}

#[test]
fn downstream_rules_use_every_real_hop_and_only_the_reachable_goal() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    save(p, &declared());
    let id = get(
        p,
        &[
            "remember",
            "Free items",
            "--at",
            "store/items.py:price",
            "--must-hold",
            "Zero is valid",
            "--because",
            "Customers can redeem vouchers",
            "--test",
            "tests/test_web.py:test_free",
            "--check",
            "Compare free and missing prices",
            "--alternative",
            "Use a missing marker",
            "--revisit",
            "zero is rejected",
        ],
    );
    get(
        p,
        &[
            "remember",
            "Wrong price",
            "--at",
            "misleading/items.py:price",
            "--blocker",
            "This belongs elsewhere",
            "--check",
            "hold",
        ],
    );
    let args = ["scan", "--anchor", "entry/web.py#charge"];
    let scan = get(p, &args);
    let context = &scan["context"];
    assert_eq!(context["area"]["id"], "orders", "{scan}");
    let routes = context["routes"].as_array().unwrap();
    let via = routes.iter().find(|v| v["area"]["id"] == "prices").unwrap();
    assert_eq!(via["steps"].as_array().unwrap().len(), 2);
    assert_eq!(via["steps"][0]["from"], "entry/web.py#charge");
    assert_eq!(via["steps"][0]["to"], via["steps"][1]["from"]);
    assert_eq!(via["steps"][1]["to"], "store/items.py#price");
    assert_eq!(via["goals"][0]["record_id"], id["id"]);
    assert!(!context.to_string().contains("belongs elsewhere"));
    let plain = String::from_utf8(run(p, &args, "").stdout).unwrap();
    assert!(
        plain.contains("Zero is valid")
            && plain.contains("billing/cart.py#total")
            && plain.contains("store/items.py#price"),
        "{plain}"
    );
    let what = read(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "entry/web.py#charge",
            "--replace",
            "billing/cart.py",
        ],
        "from misleading.items import price\ndef total(items):\n    return price(items)\n",
    );
    assert_eq!(what["before"]["context"], *context);
    assert!(
        !what["after"]["context"]
            .to_string()
            .contains("Zero is valid")
    );
    assert_eq!(get(p, &args), scan);
}

#[test]
fn a_full_external_export_retains_constraints_and_ignores_execution_metadata() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let input = json!({"view":"query","query":"","matches":[
        {"entity":{"key":{"kind":"component","id":"shop"},"statement":"Checkout","body":{"Component":{"forbids":[{"target":{"kind":"component","id":"store"},"reason":"Policy must stay independent of storage."}]}}},"impl_binding":{"owns":["entry/**"]}},
        {"entity":{"key":{"kind":"component","id":"store"},"statement":"Prices","body":{"Component":{}}},"impl_binding":{"owns":["store/**"]}},
        {"entity":{"key":{"kind":"operation","id":"shop::buy"},"statement":"Price one basket","body":{"Operation":{"effects":{"forbids":["io"]}}},"loc":{"file":"excluded.secret"}},"outgoing":[{"rel":"component","dst":{"kind":"component","id":"shop"}}],
            "impl_binding":{"code":[{"kind":"symbol","name":"charge","file":"entry/web.py"}],"verified_by":[{"kind":"symbol","name":"test_free","file":"tests/test_web.py"}],"unverified":[{"reason":"Manual refund untested"}]}},
        {"entity":{"key":{"kind":"decision","id":"pricing"},"statement":"Retain free items","rationale":"A coupon may cover the total","body":{"Decision":{"rejected_alternatives":{"filter":"Skipping zero overcharges"}}}},
            "outgoing":[{"rel":"governs","dst":{"kind":"component","id":"shop"}}]}
    ]});
    let preview = read(
        p,
        &["map", "--from", "-", "--stateless"],
        &input.to_string(),
    );
    assert_eq!(preview["summary"]["bound_tests"], 1);
    assert!(!p.join(".weave").exists());
    let m = save(p, &input);
    assert!(m.to_string().contains("Manual refund untested"));
    assert!(!m.to_string().contains("excluded.secret"));
    let cli = run(p, &["scan", "--anchor", "entry/web.py#charge"], "");
    let text = String::from_utf8(cli.stdout).unwrap();
    for expected in [
        "Policy must stay independent",
        "A coupon may cover",
        "tests/test_web.py#test_free",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    let normalized = get(p, &["map", "--export"]);
    assert!(normalized.to_string().contains("Skipping zero overcharges"));
    assert!(!normalized.to_string().contains(".weave"));
    assert_eq!(
        read(
            p,
            &["map", "--from", "-", "--stateless"],
            &normalized.to_string()
        )["areas"],
        preview["areas"]
    );
    assert!(!p.join(".ael").exists());
}

#[test]
fn an_earlier_legacy_review_is_unknown_until_each_path_is_seen_again() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let s = setup(p);
    let receipt = p.join(".weave/initialization.v1.json");
    let bytes = serde_json::to_vec(
        &json!({"version":1,"snapshot":s,"paths":["entry/web.py","billing/cart.py"]}),
    )
    .unwrap();
    fs::write(&receipt, &bytes).unwrap();
    assert_eq!(get(p, &["map"])["summary"]["reviewed"], 2);
    fs::write(p.join("unrelated.md"), "new\n").unwrap();
    let map = get(p, &["map"]);
    assert_eq!(file(&map, "entry/web.py")["review"], "earlier_snapshot");
    assert_eq!(map["summary"]["changed"], 0);
    assert_eq!(map["summary"]["unconfirmed"], 2);
    assert_eq!(map["summary"]["missing"], 0);
    assert_eq!(fs::read(&receipt).unwrap(), bytes);
    get(
        p,
        &[
            "finish-init",
            "--snapshot",
            map["snapshot"].as_str().unwrap(),
            "--path",
            "billing/cart.py",
        ],
    );
    let now = get(p, &["map"]);
    assert_eq!(now["summary"]["unconfirmed"], 1);
    assert_eq!(now["summary"]["reviewed"], 1);
}

#[test]
fn invalid_maps_busy_writers_and_stale_inputs_cannot_replace_valid_declarations() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let v = declared();
    let saved = save(p, &v);
    let rev = saved["summary"]["revision"].as_str().unwrap();
    let key = saved["snapshot"].as_str().unwrap();
    let path = p.join(".weave/architecture.v1.json");
    let old = fs::read(&path).unwrap();
    let mut next = declared();
    next["components"][0]["statement"] = json!("Handle a purchase");
    let args = [
        "map",
        "--from",
        "-",
        "--save",
        "--snapshot",
        key,
        "--replace",
        rev,
    ];
    for len in [5, 6] {
        let r = run(p, &args[..len], &next.to_string());
        assert!(!r.status.success());
    }
    for entry in [
        json!({"id":"bad","owns":["../secrets.rs"],"statement":"X"}),
        json!({"id":"bad","owns":[".weave/cache"],"statement":"X"}),
        json!({"id":"bad","owns":["entry/**bad.py"],"statement":"X"}),
        json!({"id":"bad","owns":["billing/cart.py"],"statement":"X"}),
        json!({"id":"orders","owns":["extra.py"],"statement":"X"}),
        json!({"id":"bad","owns":["extra.py"],"statement":"X","forbids":["nobody"]}),
        json!({"id":"bad","owns":["x.py"],"statement":"password = SYNTHETIC_CANARY"}),
        json!({"id":"bad","owns":["y.py"],"statement":"text\ntext"}),
    ] {
        let mut bad = next.clone();
        bad["components"].as_array_mut().unwrap().push(entry);
        let r = run(p, &args, &bad.to_string());
        assert!(!r.status.success(), "{bad}");
        assert!(!String::from_utf8_lossy(&r.stderr).contains("SYNTHETIC_CANARY"));
        assert_eq!(fs::read(&path).unwrap(), old);
    }
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(p.join(".weave/writer.lock"))
        .unwrap();
    lock.try_lock().unwrap();
    assert!(!run(p, &args, &next.to_string()).status.success());
    drop(lock);
    fs::write(p.join("late.rs"), "fn late(){}").unwrap();
    assert!(!run(p, &args, &next.to_string()).status.success());
    assert_eq!(fs::read(&path).unwrap(), old);
    let replacement = read(
        p,
        &[
            "map",
            "--from",
            "-",
            "--snapshot",
            &setup(p),
            "--save",
            "--replace",
            rev,
        ],
        &next.to_string(),
    );
    assert_ne!(replacement["summary"]["revision"], rev);
    let raw = fs::read_to_string(&path)
        .unwrap()
        .replace("Handle a purchase", "Forged statement");
    fs::write(&path, &raw).unwrap();
    for r in [
        get(p, &["map"]),
        get(p, &["scan", "--anchor", "entry/web.py#charge"]),
    ] {
        assert_eq!(r["status"], "partial");
        assert!(!r.to_string().contains("Forged statement"));
    }
    assert!(
        !run(
            p,
            &["map", "--from", "-", "--snapshot", &setup(p), "--save"],
            &next.to_string()
        )
        .status
        .success()
    );
    assert_eq!(fs::read_to_string(path).unwrap(), raw);
}

#[test]
fn the_browser_map_embeds_pure_data_and_cannot_persist_a_preview() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let mut d = declared();
    d["components"][0]["statement"] = json!("Untrusted </script><script>window.pwned=1</script>");
    let stored = save(p, &d);
    let out = run(p, &["map", "--html"], "");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let html = String::from_utf8(out.stdout).unwrap();
    assert!(!html.contains("<script>window.pwned=1"));
    let raw = html
        .split_once(r#"<script id="weave-data" type="application/json">"#)
        .unwrap()
        .1
        .split_once("</script>")
        .unwrap()
        .0;
    assert_eq!(
        serde_json::from_str::<Value>(raw).unwrap()["project_map"],
        stored
    );
    assert!(html.contains("Project map"));
    let raw = fs::read(p.join(".weave/architecture.v1.json")).unwrap();
    for flag in ["--serve", "--html", "--stateless"] {
        let args = [
            "map",
            "--save",
            "--from",
            "-",
            "--snapshot",
            stored["snapshot"].as_str().unwrap(),
            flag,
        ];
        assert!(!run(p, &args, &d.to_string()).status.success());
        assert_eq!(
            fs::read(p.join(".weave/architecture.v1.json")).unwrap(),
            raw
        );
    }
}

#[test]
fn test_references_travel_back_to_the_operation_without_relabeling_other_tests() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    fs::write(p.join("tests/other.py"), "def test_free(): assert False\n").unwrap();
    fs::write(p.join("store/quote.py"), "def quote(x): return x\n").unwrap();
    let mut schema = declared();
    schema["contracts"] = json!([
      {"id":"prices.first","kind":"operation","scope":["prices"],"at":["store/items.py#price"],"tests":["tests/test_web.py#test_free"],"statement":"Keep the first price"},
      {"id":"prices.second","kind":"operation","scope":["prices"],"at":["store/quote.py#quote"],"tests":["tests/other.py#test_free"],"statement":"Keep the second quote"}]);
    save(p, &schema);
    let on = get(p, &["scan", "--anchor", "tests/test_web.py#test_free"]);
    let contract = &on["context"]["contracts"][0];
    assert_eq!(
        contract["at"],
        json!(["store/items.py#price"]),
        "{contract}"
    );
    assert!(!on["context"]["contracts"].to_string().contains("second"));
    let text =
        String::from_utf8(run(p, &["scan", "--anchor", "tests/test_web.py#test_free"], "").stdout)
            .unwrap();
    assert!(text.contains("store/items.py#price"), "{text}");
    let narrow = get(p, &["map", "--path", "tests/test_web.py"]);
    assert_eq!(narrow["contracts"].as_array().unwrap().len(), 1);
    assert_eq!(narrow["contracts"][0]["id"], "prices.first");
    assert!(!narrow.to_string().contains("tests/other.py"));
    let source = get(p, &["map", "--path", "store/quote.py"]);
    assert_eq!(source["contracts"].as_array().unwrap().len(), 1);
    assert_eq!(source["contracts"][0]["id"], "prices.second");
    assert!(!source.to_string().contains("store/items.py"));
    assert_eq!(
        area(&source, "prices")["files"].as_array().unwrap().len(),
        1
    );
    assert_eq!(
        area(&get(p, &["map", "--area", "prices"]), "prices")["files"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}
#[test]
fn failed_replay_and_a_new_direct_boundary_survive_completion_of_a_file_review() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let map = save(p, &declared());
    let h = map["snapshot"].as_str().unwrap();
    get(
        p,
        &["finish-init", "--snapshot", h, "--path", "entry/web.py"],
    );
    let goal = get(
        p,
        &[
            "remember",
            "Keep zero",
            "--at",
            "entry/web.py:charge",
            "--test",
            "tests/test_web.py:test_free",
            "--check",
            "Compare zero and missing",
        ],
    );
    let id = goal["id"].as_str().unwrap();
    get(
        p,
        &["recheck", id, "--failed", "zero was lost", "--snapshot", h],
    );
    let gaps = get(p, &["map", "--gaps"]);
    assert_eq!(area(&gaps, "orders")["goals"][0], id);
    assert_eq!(area(&gaps, "orders")["pending"], 1);
    let alt = read(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "entry/web.py#charge",
            "--replace",
            "entry/web.py",
        ],
        "from store.items import price\ndef charge(items):\n    return price(items)\n",
    );
    assert_eq!(
        alt["after"]["context"]["routes"][0]["steps"][0]["restricted"],
        true
    );
    assert!(
        !alt["before"]["context"]
            .to_string()
            .contains("\"restricted\":true")
    );
    get(
        p,
        &[
            "recheck",
            id,
            "--passed",
            "zero was preserved after replay",
            "--snapshot",
            h,
        ],
    );
    assert!(
        !get(p, &["map", "--gaps"])["areas"]
            .as_array()
            .unwrap()
            .iter()
            .any(|a| a["id"] == "orders")
    );
}

#[test]
fn a_configured_adapter_can_point_to_an_area_without_copying_its_prose() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(
        p.join("pick.py"),
        "def cheapest(items): return sorted(items)[0]\n",
    )
    .unwrap();
    get(p, &["setup", "--codex"]);
    let hook =
        serde_json::from_slice::<Value>(&fs::read(p.join(".codex/hooks.json")).unwrap()).unwrap();
    let project = hook["hooks"]["UserPromptSubmit"][0]["hooks"][0]["command"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .last()
        .unwrap();
    let mut data = json!({"components":[{"id":"basket","statement":"PRIVATE_PROSE do not relay","owns":["pick.py"]}]});
    let info = save(p, &data);
    let event = |turn: &str| {
        let raw = json!({"hook_event_name":"UserPromptSubmit","cwd":p,"session_id":"scope","turn_id":turn,"prompt":"Speed up cheapest on large baskets"});
        String::from_utf8(run(p, &["hook", "--project", project], &raw.to_string()).stdout).unwrap()
    };
    let first = event("one");
    assert!(
        first.contains("basket") && first.contains("weave map"),
        "{first}"
    );
    assert!(!first.contains("PRIVATE_PROSE"));
    assert_eq!(event("two"), "");
    data["components"][0]["statement"] = json!("PRIVATE_UPDATE");
    read(
        p,
        &[
            "map",
            "--save",
            "--from",
            "-",
            "--replace",
            info["summary"]["revision"].as_str().unwrap(),
            "--snapshot",
            info["snapshot"].as_str().unwrap(),
        ],
        &data.to_string(),
    );
    let changed = event("three");
    assert!(!changed.is_empty() && !changed.contains("PRIVATE_UPDATE"));
    assert!(event("four").is_empty());
}

#[test]
fn excluded_or_unsupported_external_bindings_do_not_take_other_areas_down() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let external = json!({"view":"query","query":"","matches":[
       {"entity":{"key":{"kind":"component","id":"store"},"statement":"Supply prices"},"impl_binding":{"owns":["store/**","vendor/sentinel_omitted/**"]}},
       {"entity":{"key":{"kind":"component","id":"external"},"statement":"Out of scope"},"impl_binding":{"owns":[".env","external/*.rs"]}},
       {"entity":{"key":{"kind":"operation","id":"store::price"},"statement":"Read a price"},"impl_binding":{"code":[{"kind":"symbol","name":"price","file":"store/items.py"}],"verified_by":[{"kind":"symbol","name":"secret","file":"private/sentinel_omitted.rs"}]}}
    ]});
    let mapped = save(p, &external);
    assert_eq!(mapped["status"], "partial");
    assert_eq!(mapped["summary"]["omitted_bindings"], 3);
    assert_eq!(mapped["summary"]["unmatched_selectors"], 1);
    assert_eq!(mapped["summary"]["assigned_files"], 1);
    assert_eq!(area(&mapped, "external")["files"], json!([]));
    assert_eq!(
        get(p, &["scan", "--anchor", "store/items.py#price"])["context"]["area"]["id"],
        "store"
    );
    let saved = fs::read_to_string(p.join(".weave/architecture.v1.json")).unwrap();
    assert!(!saved.contains("sentinel_omitted") && !saved.contains(".env"));
    assert!(!mapped.to_string().contains("sentinel_omitted"));
    assert_eq!(get(p, &["map"])["status"], "partial");
}

#[test]
fn a_large_early_area_cannot_exhaust_the_budget_for_a_later_boundary() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    fs::create_dir(p.join("aaa")).unwrap();
    for n in 0..36 {
        let src = format!(
            "def work{n}(v): return v\ndef batch{n}(v):\n{}",
            format!("    work{n}(v)\n").repeat(248)
        );
        fs::write(p.join("aaa").join(format!("set{n}.py")), src).unwrap();
    }
    let focused = get(p, &["map", "--path", "store/items.py", "--stateless"]);
    assert!(
        focused["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["to"] == "store/items.py#price")
    );
    assert_eq!(focused["skipped_calls"], 0);
    let broad = get(p, &["map", "--stateless"]);
    // The old 8,192 link limit cut off this directory. Check every
    // repeated call as well as the later boundary now that both fit.
    assert_eq!(broad["status"], "ready");
    assert_eq!(broad["skipped_calls"], 0);
    assert_eq!(
        broad["links"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|link| link["from_area"] == "aaa/")
            .count(),
        36 * 248
    );
    assert!(
        broad["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["from"] == "entry/web.py#charge")
    );
    assert!(!p.join(".weave").exists());
}

#[test]
fn operation_specific_rationale_and_effects_stay_on_the_declared_entry() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    fs::write(
        p.join("store/items.py"),
        "def price(items): return items[0]\n\ndef other(items): return items[0]\n",
    )
    .unwrap();
    let mut d = declared();
    d["contracts"] = json!([
        {"id":"operation.price","kind":"operation","scope":["prices"],"at":["store/items.py#price"],
          "statement":"Look up a price","relations":[{"kind":"forbids_effect","to":"blocking"}]},
        {"id":"decision.static","kind":"decision","statement":"Read only local values","because":"Payment may be offline",
          "relations":[{"kind":"governs","to":"operation.price"}]},
    ]);
    save(p, &d);
    for anchor in ["store/items.py#price", "store/items.py:1"] {
        let out = run(p, &["scan", "--anchor", anchor], "");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(
            text.contains("Payment may be offline") && text.contains("blocking"),
            "{text}"
        );
    }
    let other = get(p, &["scan", "--anchor", "store/items.py#other"]);
    assert!(
        !other["context"]
            .to_string()
            .contains("Payment may be offline")
    );
    let at = get(p, &["map", "--path", "store/items.py"]);
    assert!(
        at["contracts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|d| d["id"] == "decision.static")
    );
}

#[test]
fn contract_projection_preserves_direct_order_and_only_appends_new_relations_once() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let mut data = declared();
    data["contracts"] = json!([
      {"id":"delta","kind":"operation","scope":["orders"],"statement":"Submit once",
       "relations":[{"kind":"satisfies","to":"alpha"},{"kind":"satisfies","to":"beta"},{"kind":"satisfies","to":"gamma"}]},
      {"id":"beta","kind":"operation","scope":["orders"],"statement":"Validate",
       "relations":[{"kind":"preserves","to":"alpha"},{"kind":"satisfies","to":"delta"}]},
      {"id":"alpha","kind":"invariant","statement":"Keep order"},
      {"id":"gamma","kind":"requirement","statement":"Report each failure"}
    ]);
    let map = read(p, &["map", "--stateless", "--from", "-"], &data.to_string());
    assert_eq!(
        area(&map, "orders")["contracts"],
        json!(["beta", "delta", "alpha", "gamma"])
    );
}

#[test]
fn reported_dependencies_remain_visible_without_becoming_invented_calls() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    base(p);
    let mut d = declared();
    d["components"][2]["uses"] = json!(["orders"]);
    let m = save(p, &d);
    assert_eq!(area(&m, "prices")["uses"], json!(["orders"]));
    assert_eq!(area(&m, "orders")["used_by"], json!(["prices"]));
    assert_eq!(m["summary"]["dependencies"], 1);
    assert!(
        !m["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["from_area"] == "prices" && e["to_area"] == "orders")
    );
    let focus = get(p, &["scan", "--anchor", "store/items.py#price"]);
    assert!(
        !focus["context"]["routes"]
            .to_string()
            .contains("\"from_area\":\"prices\"")
    );
    let saved = get(p, &["map", "--export"]);
    assert!(
        saved["components"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["id"] == "prices" && c["uses"] == json!(["orders"]))
    );
}
