//! In-memory exports, fresh consoles, no access to an AEL executable.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;
fn command(p: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(args)
        .env_clear()
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let _ = child.stdin.take().unwrap().write_all(input);
    child.wait_with_output().unwrap()
}
fn run(p: &Path, args: &[&str], input: &Value) -> Value {
    let v = command(
        p,
        &[args, &["--json"]].concat(),
        &serde_json::to_vec(input).unwrap(),
    );
    assert!(
        v.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&v.stderr)
    );
    serde_json::from_slice(&v.stdout).unwrap()
}
fn save(p: &Path, data: &Value) -> Value {
    let s = run(p, &["setup"], &Value::Null);
    run(
        p,
        &[
            "map",
            "--from",
            "-",
            "--save",
            "--snapshot",
            s["snapshot"].as_str().unwrap(),
        ],
        data,
    )
}
fn member<'a>(a: &'a Value, k: &str, id: &str) -> &'a Value {
    a[k].as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == id)
        .unwrap_or_else(|| panic!("{id} absent from {k}"))
}
fn fixture(p: &Path) {
    for (path, src) in [
        (
            "cart/screens/total.py",
            "from private_api.gateway import charge\ndef total(x): return charge(x)\n",
        ),
        ("cart/screens/other.py", "def other(x): return x\n"),
        ("cart/screens/nested/deep.py", "def deep(x): return x\n"),
        (
            "cart/screens/panel.js",
            "export function total(x) {return x;}\n",
        ),
        ("private_api/gateway.py", "def charge(x): return x\n"),
        ("tests/test_ui.py", "def test_total(): assert True\n"),
        ("tools/audit.py", "def check(): pass\n"),
        ("spec.md", "Reviewed by the release manager\n"),
    ] {
        let f = p.join(path);
        fs::create_dir_all(f.parent().unwrap()).unwrap();
        fs::write(f, src).unwrap();
    }
}
fn gate() -> Value {
    json!({"config":{"kind":"config","id":"orders::automatic"},"any_of":["enabled","preview"]})
}
fn compact() -> Value {
    json!({"system":"Inventory","corpus_status":"complete","components":[
        {"id":"orders","statement":"Take orders","owns":["cart/**"],"forbids":["network"]},
        {"id":"screens","parent":"orders","statement":"Present totals","owns":["cart/screens/*.py"]},
        {"id":"network","statement":"Access services"},
        {"id":"payments","parent":"network","statement":"Charge a card","owns":["private_api/gateway.py"]}],
        "constraints":[{"entity":"constraint.minimum","category":"resource","description":"Automatic requests only.",
            "scope":["screens"],"when":[gate()],"statement":"Respect the polling interval",
            "bounds":[{"owner":{"kind":"constraint","id":"minimum"},"measure":{"kind":"measure","id":"delay"},"unit":"seconds","op":">=","limit":90.0}]}],
        "forbidden_effects":[{"entity":"operation.screens::paint","effects":["io"]}]})
}
fn full() -> Value {
    json!({"view":"query","query":"","matches":[
        {"entity":{"key":{"kind":"component","id":"orders"},"statement":"Take orders","body":{"Component":{"forbids":[{"target":{"kind":"component","id":"network"},"reason":"Keep user interaction offline."}]}}},"impl_binding":{"owns":["cart/**"]}},
        {"entity":{"key":{"kind":"component","id":"screens"},"statement":"Present totals","body":{"Component":{"parent":{"kind":"component","id":"orders"}}}},
         "impl_binding":{"owns":["cart/screens/*.py"],"code":[{"kind":"file","path":"spec.md","purpose":"Document the behavior"},{"kind":"symbol","file":"cart/screens/other.py","name":"other"}],
             "verified_by":[{"kind":"file","path":"tools/audit.py","purpose":"Exercise the shipping policy"},{"kind":"symbol","file":"tests/test_ui.py","name":"test_total"}]}},
        {"entity":{"key":{"kind":"component","id":"network"},"statement":"Access services"}},
        {"entity":{"key":{"kind":"component","id":"payments"},"statement":"Charge a card","body":{"Component":{}}},"outgoing":[{"rel":"parent","dst":{"kind":"component","id":"network"}}],"impl_binding":{"owns":["private_api/gateway.py"]}},
        {"entity":{"key":{"kind":"constraint","id":"minimum"},"statement":"Respect the polling interval","body":{"Constraint":{"when":[gate()]}}},"outgoing":[{"rel":"scope","dst":{"kind":"component","id":"screens"}}]},
        {"entity":{"key":{"kind":"operation","id":"screens::paint"},"statement":"Calculate a total","body":{"Operation":{"when":[gate()],"pre":["Read a complete basket"],"post":["Return the total"],"errors":{"Unavailable":"Keep the last published value."}}}},
        "outgoing":[{"rel":"component","dst":{"kind":"component","id":"screens"}}],"impl_binding":{"code":[{"kind":"symbol","file":"cart/screens/total.py","name":"total"}],"verified_by":[{"kind":"file","path":"tests/test_ui.py"}]}}
    ]})
}
#[test]
fn both_export_formats_keep_a_conditional_child_policy_and_a_direct_child_match() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fixture(p);
    for export in [compact(), full()] {
        let m = run(p, &["map", "--from", "-", "--stateless"], &export);
        let screens = member(&m, "areas", "screens");
        assert_eq!(screens["parent"], "orders");
        assert_eq!(screens["files"].as_array().unwrap().len(), 2);
        assert_eq!(
            member(&m, "areas", "orders")["files"]
                .as_array()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(screens["forbids"], json!(["network"]));
        assert_eq!(screens["inherited"]["network"], "orders");
        assert_eq!(
            screens["rules"][0]["when"][0]["config"],
            "config.orders::automatic"
        );
        assert_eq!(
            screens["rules"][0]["when"][0]["any_of"],
            json!(["enabled", "preview"])
        );
        assert!(
            m["links"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["from_area"] == "screens"
                    && e["to_area"] == "payments"
                    && e["restricted"] == true)
        );
        let normalized = run(p, &["map", "--from", "-", "--export"], &export);
        assert_eq!(
            run(p, &["map", "--from", "-", "--stateless"], &normalized)["areas"],
            m["areas"]
        );
        assert!(!p.join(".weave").exists());
    }
}
#[test]
fn aggregate_counts_include_component_and_file_bindings_and_resolve_in_both_directions() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fixture(p);
    let data = full();
    let info = save(p, &data);
    let s = &info["summary"];
    assert_eq!(s["code_bindings"]["resolved"], 3, "{s}");
    assert_eq!(s["test_bindings"]["resolved"], 3);
    assert_eq!(s["bound_tests"], 3);
    let c = member(&info, "contracts", "component.screens");
    assert_eq!(
        c["purposes"]["tools/audit.py"],
        "Exercise the shipping policy"
    );
    let op = member(&info, "contracts", "operation.screens::paint");
    assert_eq!(
        op["errors"]["Unavailable"],
        "Keep the last published value."
    );
    assert_eq!(op["pre"][0], "Read a complete basket");
    let reverse = run(p, &["map", "--path", "tools/audit.py"], &Value::Null);
    assert_eq!(reverse["contracts"][0]["id"], "component.screens");
    fs::write(p.join("tools/audit.py"), "def check(): return False\n").unwrap();
    assert_eq!(
        run(p, &["map"], &Value::Null)["summary"]["test_bindings"]["changed"],
        1
    );
    fs::remove_file(p.join("tools/audit.py")).unwrap();
    let missing = run(p, &["map"], &Value::Null);
    assert_eq!(missing["summary"]["test_bindings"]["missing"], 1);
    assert!(!missing.to_string().contains("tools/audit.py"));
    assert!(!missing.to_string().contains("Exercise the shipping policy"));
}
#[test]
fn explicit_input_reaches_the_first_investigation_and_renders_its_condition() {
    let d = tempdir().unwrap();
    let p = d.path();
    fixture(p);
    for input in [compact(), full()] {
        let args = [
            "scan",
            "--stateless",
            "--from",
            "-",
            "--anchor",
            "cart/screens/total.py#total",
        ];
        let query = run(p, &args, &input);
        assert_eq!(query["context"]["area"]["id"], "screens");
        let plain =
            String::from_utf8(command(p, &args, &serde_json::to_vec(&input).unwrap()).stdout)
                .unwrap();
        assert!(
            plain.contains("orders::automatic")
                && plain.contains("preview")
                && plain.contains("enabled"),
            "{plain}"
        );
        assert!(plain.contains("network"), "{plain}");
        assert!(!p.join(".weave").exists());
    }
    let plain = String::from_utf8(
        command(
            p,
            &["map", "--from", "-", "--area", "screens"],
            &serde_json::to_vec(&compact()).unwrap(),
        )
        .stdout,
    )
    .unwrap();
    assert!(
        plain.contains("seconds") && plain.contains("90") && plain.contains("io"),
        "{plain}"
    );
}
#[test]
fn invalid_parents_gates_and_overbroad_selectors_fail_closed() {
    let t = tempdir().unwrap();
    let p = t.path();
    fixture(p);
    let good = save(p, &full());
    let file = p.join(".weave/architecture.v1.json");
    let original = fs::read(&file).unwrap();
    let args = [
        "map",
        "--from",
        "-",
        "--save",
        "--replace",
        good["summary"]["revision"].as_str().unwrap(),
        "--snapshot",
        good["snapshot"].as_str().unwrap(),
    ];
    for (ptr, value) in [
        ("/components/0/parent", json!("screens")),
        ("/components/1/parent", json!("missing")),
        ("/constraints/0/when/0/any_of", json!([])),
        ("/constraints/0/when/0/config", json!({})),
        ("/components/1/owns/0", json!("cart/../*.py")),
        ("/components/1/owns/0", json!("**/../*.py")),
    ] {
        let mut bad = compact();
        let key = ptr.rsplit_once('/').unwrap();
        if let Some(slot) = bad.pointer_mut(ptr) {
            *slot = value;
        } else {
            bad.pointer_mut(key.0).unwrap()[key.1] = value;
        }
        let r = command(p, &args, &serde_json::to_vec(&bad).unwrap());
        assert!(!r.status.success(), "{bad}");
        assert_eq!(fs::read(&file).unwrap(), original);
    }
}

#[test]
fn a_bound_uses_its_own_measure_even_when_the_measure_comes_later() {
    let t = tempdir().unwrap();
    let p = t.path();
    fixture(p);
    let mut data = full();
    data["matches"][4]["entity"]["body"]["Constraint"]["bounds"] = json!([
        {"measure":{"kind":"measure","id":"delay"},"op":">=","limit":90}]);
    let args = ["map", "--stateless", "--from", "-"];
    assert!(
        !command(p, &args, &serde_json::to_vec(&data).unwrap())
            .status
            .success()
    );
    data["matches"].as_array_mut().unwrap().push(json!({"entity":{"key":{"kind":"measure","id":"delay"},"statement":"Observe each cycle","body":{"Measure":{"unit":"seconds"}}}}));
    let m = run(p, &args, &data);
    assert_eq!(
        member(&m, "contracts", "constraint.minimum")["bounds"][0]["unit"],
        "seconds"
    );
    data["matches"][4]["entity"]["body"]["Constraint"]["bounds"][0]["unit"] = json!("minutes");
    assert!(
        !command(p, &args, &serde_json::to_vec(&data).unwrap())
            .status
            .success()
    );
}

#[test]
fn a_legacy_relationship_without_allowed_values_never_becomes_an_unconditional_rule() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(p.join("units.py"), "def read(): return 1\n").unwrap();
    let setup = run(p, &["setup"], &Value::Null);
    // Generated in a clean project by the previous binary (a5b5a28caa).
    let legacy=br#"{"version":1,"snapshot":"4f953c47eea5fa00f1eddf2b24c902adea117ec3f01b8e374a105622791c3844","revision":"5c11b51cdc6856e7bf31","captured":{},"data":{"components":[{"id":"quota","owns":["units.py"],"statement":"Read amounts"}],"contracts":[{"id":"constraint.floor","kind":"constraint","statement":"Reject small amounts","scope":["quota"],"relations":[{"kind":"when","to":"config.quota::mode"}]}],"constraints":[{"entity":"constraint.floor","statement":"Reject small amounts","scope":["quota"]}]}}"#;
    let path = p.join(".weave/architecture.v1.json");
    fs::write(&path, legacy).unwrap();
    let before = run(p, &["map"], &Value::Null);
    assert_eq!(before["summary"]["revision"], "5c11b51cdc6856e7bf31");
    assert_eq!(before["summary"]["needs_refresh"], true);
    for query in [
        before,
        run(p, &["scan", "--anchor", "units.py#read"], &Value::Null),
    ] {
        assert_eq!(query["status"], "partial");
        assert!(!query.to_string().contains("Reject small amounts"));
    }
    assert_eq!(fs::read(&path).unwrap(), legacy);
    let mut updated: Value = serde_json::from_slice::<Value>(legacy).unwrap()["data"].clone();
    let args = [
        "map",
        "--save",
        "--snapshot",
        setup["snapshot"].as_str().unwrap(),
        "--from",
        "-",
        "--replace",
        "5c11b51cdc6856e7bf31",
    ];
    assert!(
        !command(p, &args, &serde_json::to_vec(&updated).unwrap())
            .status
            .success()
    );
    assert_eq!(fs::read(&path).unwrap(), legacy);
    for collection in ["contracts", "constraints"] {
        updated[collection][0]["when"] =
            json!([{"config":"config.quota::mode","any_of":["strict"]}]);
    }
    let current = run(p, &args, &updated);
    assert_eq!(current["summary"]["needs_refresh"], false);
    let scan = command(p, &["scan", "--anchor", "units.py#read"], b"");
    assert!(
        String::from_utf8(scan.stdout)
            .unwrap()
            .contains("When config.quota::mode in [strict]")
    );
}

#[test]
fn glob_resolution_withholds_ties_and_respects_exact_and_recursive_ownership() {
    let d = tempdir().unwrap();
    let p = d.path();
    fixture(p);
    let mut data = compact();
    data["components"].as_array_mut().unwrap().push(
        json!({"id":"overlay","statement":"Also targets a subset","owns":["cart/screens/t*.py"]}),
    );
    let first = run(p, &["map", "--stateless", "--from", "-"], &data);
    assert_eq!(first["summary"]["ambiguous_owners"], 1);
    assert_eq!(first["status"], "partial");
    assert_eq!(
        member(&first, "areas", "screens")["files"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let ask = run(
        p,
        &[
            "scan",
            "--stateless",
            "--from",
            "-",
            "--anchor",
            "cart/screens/total.py#total",
        ],
        &data,
    );
    assert_ne!(ask["context"]["area"]["basis"], "reported");
    assert!(!ask.to_string().contains("Respect the polling"));
    data["components"][4]["owns"] = json!(["cart/screens/total.py"]);
    let exact = run(p, &["map", "--stateless", "--from", "-"], &data);
    assert_eq!(exact["summary"]["ambiguous_owners"], 0);
    assert_eq!(
        member(&exact, "areas", "overlay")["files"][0]["path"],
        "cart/screens/total.py"
    );
    data["components"][4]["owns"] = json!(["cart/screens/**/*.js"]);
    assert_eq!(
        member(
            &run(p, &["map", "--stateless", "--from", "-"], &data),
            "areas",
            "overlay"
        )["files"][0]["path"],
        "cart/screens/panel.js"
    );
    assert!(!p.join(".weave").exists());
}

#[test]
fn supplied_maps_are_one_query_only_even_for_prepared_lookups_and_proposals() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fixture(p);
    let local = declared_map();
    save(p, &local);
    let read_local = || {
        run(
            p,
            &["scan", "--anchor", "cart/screens/total.py#total"],
            &Value::Null,
        )
    };
    let previous = read_local();
    let image = || {
        ["graph.v1", "architecture.v1.json"]
            .map(|name| fs::read(p.join(".weave").join(name)).unwrap())
    };
    let before = image();
    let current = full();
    for command_name in ["scan", "ask"] {
        let q = run(
            p,
            &[
                command_name,
                "--from",
                "-",
                "--anchor",
                "cart/screens/total.py#total",
            ],
            &current,
        );
        assert_eq!(q["context"]["area"]["id"], "screens");
        assert_eq!(q["context"]["transient"], true);
        assert!(q.to_string().contains("orders::automatic"));
        assert_eq!(image(), before);
        assert_eq!(read_local(), previous);
    }
    let other = tempdir().unwrap();
    let proposal = other.path().join("draft.py");
    fs::write(&proposal, "def total(x): return 0\n").unwrap();
    let c = run(
        p,
        &[
            "what-if",
            "--scan",
            "--from",
            "-",
            "--with",
            proposal.to_str().unwrap(),
            "--anchor",
            "cart/screens/total.py#total",
            "--replace",
            "cart/screens/total.py",
        ],
        &current,
    );
    assert_eq!(c["before"]["context"]["contracts"][0]["changed"], 0);
    assert_eq!(c["after"]["context"]["contracts"][0]["changed"], 1);
    assert_eq!(image(), before);
    assert!(
        !command(
            p,
            &[
                "what-if",
                "--scan",
                "--from",
                "-",
                "--replace",
                "cart/screens/total.py"
            ],
            b"{}"
        )
        .status
        .success()
    );
    fs::write(p.join("late.py"), "def changed(): pass\n").unwrap();
    run(
        p,
        &[
            "scan",
            "--from",
            "-",
            "--anchor",
            "cart/screens/total.py#total",
        ],
        &current,
    );
    assert_eq!(image(), before);
}
fn declared_map() -> Value {
    json!({"components":[{"id":"local","owns":["cart/**"],"statement":"Local notes"}]})
}

#[test]
fn a_reference_outside_the_index_is_a_different_gap_from_an_unresolved_symbol() {
    let d = tempdir().unwrap();
    let p = d.path();
    fixture(p);
    let mut data = full();
    data["matches"][5]["impl_binding"]["verified_by"] = json!([
        {"kind":"symbol","name":"not_here","file":"tests/test_ui.py"},
        {"kind":"file","path":"deleted.py"},
        {"kind":"file","path":".hidden/do_not_echo.rs"},
        {"kind":"file","path":"tools/audit.py"}]);
    let v = run(p, &["map", "--from", "-", "--stateless"], &data);
    let n = &v["summary"]["test_bindings"];
    assert_eq!(n["resolved"], 3);
    assert_eq!(n["total"], 6);
    assert_eq!(n["file_unavailable"], 1);
    assert_eq!(n["selector_unresolved"], 1);
    assert_eq!(n["omitted"], 1);
    assert_eq!(v["summary"]["bound_tests"], 2);
    for secret in ["not_here", "deleted.py", "do_not_echo"] {
        assert!(!v.to_string().contains(secret));
    }
    assert!(!p.join(".weave").exists());
}
