//! Proposals and evidence are separate. The CLI never executes a check.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;

fn invoke(root: &Path, args: &[&str], body: &str) -> Output {
    execute(root, &[args, &["--json"]].concat(), body)
}
fn execute(root: &Path, args: &[&str], body: &str) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .env("PATH", "")
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(body.as_bytes())
        .unwrap();
    child.wait_with_output().unwrap()
}
fn run(root: &Path, args: &[&str], body: &str) -> Value {
    let out = invoke(root, args, body);
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn get(root: &Path, args: &[&str]) -> Value {
    run(root, args, "")
}
fn rejected(root: &Path, args: &[&str], body: &str) {
    let out = invoke(root, args, body);
    assert!(
        !out.status.success()
            && out.stdout.is_empty()
            && !String::from_utf8_lossy(&out.stderr).contains("SENSITIVE_VALUE"),
        "{args:?} {out:?}"
    );
}
const A: &str = "from order import arrange\nfrom outlet import record, verify\ndef dispatch(xs):\n    a = arrange(xs)\n    verify(a)\n    return record(a)\n";
const B: &str = "def arrange(xs):\n    return sorted(xs)\n";
const C: &str = "def record(a): return list(a)\ndef verify(a): return len(a)\n";
const D: &str = "from order import source\nfrom outlet import stage\ndef dispatch(xs):\n    return stage(source(xs))\n";
const E: &str = "def source(xs): return iter(xs)\n";
const F: &str = "def stage(a): return list(a)\n";

fn proposal() -> Value {
    json!({"focus":"stream","changes":[
        {"id":"stream","at":"entry.py#dispatch","needs":["sequence","publish"]},
        {"id":"sequence","at":"order.py#arrange","needs":[["borrow","cursor"]]},
        {"id":"borrow","fixed":true},
        {"id":"cursor","needs":["revision"]},
        {"id":"revision","at":"contract.txt:1","needs":["lease"]},
        {"id":"lease","needs":["revision"]},
        {"id":"publish","at":"outlet.py#record","test":"contract.txt:1","needs":["revision"]},
        {"id":"retry","at":"outlet.py#verify","needs":["revision","audit"]},
        {"id":"audit"},
        {"id":"history","needs":["revision"]},
        {"id":"stale","needs":["cursor"],"excludes":["publish"]}
    ]})
}

#[test]
fn a_changed_procedure_is_visible_ahead_of_repeated_history_and_sibling_checks() {
    let d = tempdir().unwrap();
    let p = d.path();
    tree(p, [A, B, C]);
    fs::write(
        p.join("checks.txt"),
        "one\ntwo\nthree\nfour\nfive\nreject duplicates\n",
    )
    .unwrap();
    get(p, &["setup"]);
    get(
        p,
        &[
            "remember",
            "keep order",
            "--at",
            "order.py#arrange",
            "--test",
            "checks.txt:1",
        ],
    );
    let mut changes = vec![json!({"id":"release","needs":["a","b","c","d","e","f"]})];
    for (n, id) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
        changes.push(json!({"id":id,"at":"order.py#arrange","test":format!("checks.txt:{}",n+1)}));
    }
    let draft = tempdir().unwrap();
    let file = draft.path().join("checks.txt");
    fs::write(&file, "one\ntwo\nthree\nfour\nfive\nallow duplicates\n").unwrap();
    let result = execute(
        p,
        &[
            "what-if",
            "--design",
            "-",
            "--replace",
            "checks.txt",
            "--with",
            file.to_str().unwrap(),
        ],
        &json!({"focus":"release","changes":changes}).to_string(),
    );
    let text = String::from_utf8(result.stdout).unwrap();
    assert!(
        text.contains("checks.txt:6")
            && text.contains("changed procedure")
            && text.contains("omitted"),
        "{text}"
    );
}

#[test]
fn a_test_redirect_is_distinct_from_an_unrelated_sibling_edit() {
    let d = tempdir().unwrap();
    let p = d.path();
    for file in ["live.py", "other.py"] {
        fs::write(p.join(file), "def cents(n): return 100*n\n").unwrap();
    }
    let code = "from live import cents\ndef test_row():\n    assert cents(3)==300\n";
    fs::write(p.join("test_cost.py"), code).unwrap();
    let draft = tempdir().unwrap();
    let file = draft.path().join("check.py");
    let plan = json!({"focus":"rate","changes":[{"id":"rate","at":"live.py#cents","test":"test_cost.py#test_row"}]});
    for (s, expected) in [
        (code.replace("from live", "from other"), "redirected"),
        (
            code.replace("from live", "from external"),
            "binding_unknown",
        ),
        (format!("{code}\ndef test_peer(): return 0\n"), "located"),
    ] {
        fs::write(&file, s).unwrap();
        let report = run(
            p,
            &[
                "what-if",
                "--design",
                "-",
                "--replace",
                "test_cost.py",
                "--with",
                file.to_str().unwrap(),
            ],
            &plan.to_string(),
        );
        let c = &report["design"]["changes"][0];
        assert_eq!(c["test_state"], expected);
        if expected == "redirected" {
            assert_eq!(c["test_binding"]["before"]["path"], "live.py");
            assert_eq!(c["test_binding"]["after"]["path"], "other.py");
        }
    }
}

#[test]
fn checks_and_reader_redirection_are_separate_from_a_supposed_design_gain() {
    let d = tempdir().unwrap();
    let p = d.path();
    tree(p, [A, B, C]);
    let edits = tempdir().unwrap();
    let code = edits.path().join("entry.py");
    let proof = edits.path().join("test.txt");
    fs::write(
        &code,
        A.replace("verify(a)", "verify(xs)")
            .replace("record(a)", "record(xs)"),
    )
    .unwrap();
    fs::write(&proof, "count only\n").unwrap();
    let q = run(
        p,
        &[
            "what-if",
            "--stateless",
            "--design",
            "-",
            "--replace",
            "entry.py",
            "--with",
            code.to_str().unwrap(),
            "--replace",
            "contract.txt",
            "--with",
            proof.to_str().unwrap(),
        ],
        &proposal().to_string(),
    );
    let task = q["design"]["changes"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == "publish")
        .unwrap();
    assert_eq!(task["state"], "located");
    assert_eq!(task["test_state"], "changed");
    assert_ne!(task["test"]["digest"], task["proposed_test"]["digest"]);
    assert_eq!(task["callers"][0]["line"], 6);
    assert_ne!(
        task["proposed_callers"][0]["digest"],
        task["callers"][0]["digest"]
    );
    assert_ne!(
        q["design"]["snapshots"]["main"],
        q["design"]["proposed_snapshots"]["main"]
    );
}

#[test]
fn nested_worktree_needs_its_own_root_and_even_a_dependency_only_edit_is_a_new_trial() {
    let d = tempdir().unwrap();
    let p = d.path();
    tree(p, [A, B, C]);
    let dep = p.join("packages/adapter");
    fs::create_dir_all(&dep).unwrap();
    fs::write(
        dep.join(".git"),
        "gitdir: ../../.git/modules/packages/adapter\n",
    )
    .unwrap();
    let file = dep.join("client.ts");
    let code = "export function accept(n:number){return n}\n";
    fs::write(&file, code).unwrap();
    let stopped = get(
        p,
        &[
            "scan",
            "--stateless",
            "--anchor",
            "packages/adapter/client.ts#accept",
        ],
    );
    assert_eq!(stopped["status"], "partial");
    assert!(
        stopped["coverage"]["reasons"]
            .to_string()
            .contains("separate root")
    );
    let output = tempdir().unwrap();
    let mut design = json!({"focus":"switch","changes":[{"id":"switch","at":"entry.py#dispatch","needs":["handler"]},
        {"id":"handler","at":"client.ts#accept","project":"lib"}]});
    let args = [
        "what-if",
        "--design",
        "-",
        "--stateless",
        "--also",
        "lib=packages/adapter",
    ];
    let original = run(p, &args, &design.to_string());
    design["expect"] = original["design"]["snapshots"].clone();
    let manifest = output.path().join("proposal.json");
    fs::write(&manifest, design.to_string()).unwrap();
    let edit = output.path().join("edited.ts");
    fs::write(&edit, code.replace("return n", "return n+2")).unwrap();
    let snap = get(p, &["scan", "--stateless"])["snapshot"].clone();
    let observed = json!({"snapshot":snap,"snapshots":original["design"]["snapshots"],"at":"order.py#arrange","calls":5,"via":"entry.py:4",
        "serial":{"total_us":85,"part_us":5}});
    let pair = run(
        p,
        &[
            "what-if",
            "--design",
            manifest.to_str().unwrap(),
            "--stateless",
            "--observe",
            "--also",
            "lib=packages/adapter",
            "--replace",
            "lib:client.ts",
            "--with",
            edit.to_str().unwrap(),
        ],
        &observed.to_string(),
    );
    assert_eq!(pair["before"]["reported"]["calls"], 5);
    assert_eq!(pair["before"]["snapshot"], pair["after"]["snapshot"]);
    assert!(
        pair["after"].get("reported").is_none() && !pair["after"].to_string().contains("floor_us")
    );
    assert_eq!(pair["design"]["changes"][0]["state"], "changed");
    assert_ne!(
        pair["design"]["snapshots"]["lib"],
        pair["design"]["proposed_snapshots"]["lib"]
    );
    assert_ne!(pair["design"]["trial"], original["design"]["trial"]);
    assert_eq!(pair["replay_experiment"]["reason"], "dependency_changed");
    assert_eq!(fs::read_to_string(&file).unwrap(), code);
    assert!(!dep.join(".weave").exists() && !p.join(".weave").exists());
    fs::write(&file, code.replace("return n", "return -n")).unwrap();
    let now = run(p, &args, &design.to_string());
    assert_eq!(now["design"]["changed_projects"], json!(["lib"]));
    fs::write(&file, code).unwrap();
    let restored = run(p, &args, &design.to_string());
    assert_eq!(restored["design"]["changed_projects"], json!([]));
    assert_eq!(restored["design"]["trial"], original["design"]["trial"]);
    fs::remove_file(&file).unwrap();
    let partial = run(p, &args, &design.to_string());
    assert_eq!(partial["design"]["unresolved"], json!(["handler"]));
    rejected(
        p,
        &[
            "what-if",
            "--design",
            manifest.to_str().unwrap(),
            "--also",
            "lib=packages/adapter",
            "--replace",
            "lib:../entry.py",
        ],
        "x",
    );
}

#[test]
fn a_measurement_of_a_combination_requires_the_snapshots_actually_measured() {
    let d = tempdir().unwrap();
    let p = d.path();
    tree(p, [A, B, C]);
    let remote = tempdir().unwrap();
    let schedule = remote.path().join("submit.py");
    fs::write(&schedule, "def send(rows): return list(rows)\n").unwrap();
    let other = format!("jobs={}", remote.path().display());
    let plan = json!({"focus":"app","changes":[{"id":"app","at":"entry.py#dispatch","needs":["sender"]},
        {"id":"sender","at":"submit.py#send","project":"jobs"}]});
    let cfg = tempdir().unwrap();
    let file = cfg.path().join("plan.json");
    fs::write(&file, plan.to_string()).unwrap();
    let args = [
        "what-if",
        "--stateless",
        "--design",
        file.to_str().unwrap(),
        "--also",
        &other,
    ];
    let observation = [&args[..], &["--observe"]].concat();
    let initial = get(p, &args)["design"]["snapshots"].clone();
    let mut input =
        json!({"snapshot":initial["main"],"via":"entry.py:4","at":"order.py#arrange","calls":3});
    rejected(p, &observation, &input.to_string());
    input["snapshots"] = initial.clone();
    assert_eq!(
        run(p, &observation, &input.to_string())["before"]["reported"]["calls"],
        3
    );
    fs::write(&schedule, "def send(rows): return [sum(rows)]\n").unwrap();
    let live = get(p, &args)["design"]["snapshots"].clone();
    assert_eq!(live["main"], initial["main"]);
    assert_ne!(live["jobs"], initial["jobs"]);
    rejected(p, &observation, &input.to_string());
    rejected(p, &["scan", "--stateless", "--observe"], &input.to_string());
    input["snapshots"] = live;
    input["calls"] = json!(1);
    assert_eq!(
        run(p, &observation, &input.to_string())["before"]["reported"]["calls"],
        1
    );
}

#[test]
fn many_small_projects_can_share_a_budget_and_one_measured_configuration() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let p = root.join("app");
    fs::create_dir(&p).unwrap();
    fs::write(
        p.join("client.py"),
        "def charge(n): return n * 100\ndef submit(n): return charge(n)\n",
    )
    .unwrap();
    let mut args = vec![
        "what-if".to_string(),
        "--design".into(),
        "../plan.json".into(),
        "--stateless".into(),
    ];
    let mut edits = Vec::<String>::new();
    let mut changes = vec![json!({"id":"post","at":"client.py#submit","needs":["s0"]})];
    for i in 0..64 {
        let name = format!("subsystem_{i:02}");
        let folder = root.join(&name);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("rate.py"), "def rate(n): return n\n").unwrap();
        fs::write(folder.join(".git"), "gitdir: NEVER_OPEN\n").unwrap();
        args.extend(["--also".into(), format!("{name}=../{name}")]);
        let needs = if i == 63 {
            vec![]
        } else {
            vec![format!("s{}", i + 1)]
        };
        changes
            .push(json!({"id":format!("s{i}"),"at":"rate.py#rate","project":name,"needs":needs}));
        edits.extend([
            "--replace".into(),
            format!("{name}:rate.py"),
            "--with".into(),
            "../draft.py".into(),
        ]);
    }
    fs::write(
        root.join("plan.json"),
        json!({"focus":"post","changes":changes}).to_string(),
    )
    .unwrap();
    fs::write(root.join("draft.py"), "def rate(n): return n+1\n").unwrap();
    let base = args.iter().map(String::as_str).collect::<Vec<_>>();
    let q = get(&p, &base);
    let snaps = &q["design"]["snapshots"];
    assert_eq!(snaps.as_object().unwrap().len(), 65);
    assert_eq!(
        q["design"]["routes"][0]["together"]
            .as_array()
            .unwrap()
            .len(),
        65
    );
    assert_eq!(q["design"]["unresolved"], json!([]));
    let limits = q["design"]["coverage"].as_object().unwrap();
    let allocated: u64 = limits
        .iter()
        .filter(|(n, _)| *n != "main")
        .map(|(_, v)| v["byte_limit"].as_u64().unwrap())
        .sum();
    assert!(allocated <= 256 * 1024 * 1024);
    let observed=json!({"snapshot":snaps["main"],"snapshots":snaps,"at":"client.py#charge","via":"client.py:2","calls":8}).to_string();
    assert!(observed.len() > 4096);
    let mut with = base.clone();
    with.push("--observe");
    let mut composed = with.clone();
    composed.extend(edits.iter().map(String::as_str));
    let result = run(&p, &composed, &observed);
    assert_eq!(result["before"]["reported"]["calls"], 8);
    assert!(result["after"].get("reported").is_none());
    for name in snaps.as_object().unwrap().keys().filter(|n| *n != "main") {
        assert_ne!(snaps[name], result["design"]["proposed_snapshots"][name]);
        assert!(!root.join(name).join(".weave").exists());
    }
    fs::write(
        root.join("subsystem_59/rate.py"),
        "def rate(n):return n-1\n",
    )
    .unwrap();
    rejected(&p, &with, &observed);
    fs::write(root.join("subsystem_59/rate.py"), "def rate(n): return n\n").unwrap();
    assert_eq!(get(&p, &base)["design"]["trial"], q["design"]["trial"]);
    let mut missing = base;
    missing.truncate(missing.len() - 2);
    rejected(&p, &missing, "");
    assert!(!p.join(".weave").exists());
}

#[test]
fn an_admitted_file_has_one_identity_and_broken_linked_code_keeps_coverage() {
    let outer = tempdir().unwrap();
    let p = outer.path();
    fs::create_dir(p.join("adapter")).unwrap();
    let separate = tempdir().unwrap();
    let draft = tempdir().unwrap();
    let code = "def amount(x): return x+1\n";
    let a = draft.path().join("one");
    let b = draft.path().join("two");
    fs::write(&a, code.replace("+1", "-1")).unwrap();
    fs::write(&b, code.replace("+1", "*2")).unwrap();
    fs::write(p.join("adapter/rule.py"), code).unwrap();
    fs::write(separate.path().join("rule.py"), code).unwrap();
    let plan=json!({"focus":"local","changes":[{"id":"local","at":"adapter/rule.py#amount","needs":["service"]},
        {"id":"service","project":"lib","at":"rule.py#amount"}]}).to_string();
    let mut args = [
        "what-if",
        "--design",
        "-",
        "--stateless",
        "--also",
        "lib=adapter",
        "--replace",
        "lib:rule.py",
        "--with",
        a.to_str().unwrap(),
        "--replace",
        "adapter/rule.py",
        "--with",
        b.to_str().unwrap(),
    ];
    rejected(p, &args, &plan);
    rejected(p, &args[..10], &plan);
    let named = format!("lib={}", separate.path().display());
    args[5] = &named;
    let ok = run(p, &args, &plan);
    assert_eq!(ok["design"]["unresolved"], json!([]));
    fs::write(&a, "def amount(x\n").unwrap();
    for input in [&plan, &plan.replace("\"rule.py#amount\"", "\"rule.py:1\"")] {
        let failed = run(p, &args, input);
        assert_eq!(failed["design"]["limited"], true);
        assert_eq!(failed["design"]["unresolved"], json!(["service"]));
        assert!(
            failed["design"]["coverage"]["lib"]["proposed"]["reasons"]
                .to_string()
                .contains("syntax incomplete")
        );
    }
    assert_eq!(fs::read_to_string(p.join("adapter/rule.py")).unwrap(), code);
}

#[test]
fn explicit_replacements_and_focus_precede_nearby_optional_files_in_each_project() {
    let dir = tempdir().unwrap();
    let p = dir.path().join("app");
    for name in ["app/ui", "app/lib", "sdk"] {
        fs::create_dir_all(dir.path().join(name)).unwrap();
    }
    for (name, text) in [
        ("app/ui/pay.ts", "export function pay(){return 0;}"),
        ("app/ui/other.txt", "unrelated"),
        ("app/lib/money.ts", "export function cents(){return 0;}"),
        ("sdk/label.py", "def label(): return 0\n"),
        ("sdk/price.py", "def price(): return 1\n"),
        ("new.ts", "export function cents(){return 1;}"),
        ("new.py", "def price(): return 2\n"),
    ] {
        fs::write(dir.path().join(name), text).unwrap();
    }
    let plan = json!({"focus":"pay","changes":[
        {"id":"pay","at":"ui/pay.ts#pay","needs":["round"]},
        {"id":"round","at":"lib/money.ts#cents"},
        {"id":"other","fixed":true,"at":"ui/other.txt:1"}
    ]});
    let args = [
        "what-if",
        "--max-files",
        "2",
        "--replace",
        "lib/money.ts",
        "--with",
        "../new.ts",
    ];
    let result = run(
        &p,
        &[&args[..], &["--design", "-"]].concat(),
        &plan.to_string(),
    );
    assert_eq!(result["before"]["coverage"]["files"], 2);
    let map = json!({"components":[],"contracts":[{"id":"pay","kind":"operation",
        "statement":"Pay","at":["ui/pay.ts#pay"],"tests":["ui/other.txt:1"]}]});
    run(
        &p,
        &[
            &args[..],
            &["--scan", "--anchor", "ui/pay.ts#pay", "--from", "-"],
        ]
        .concat(),
        &map.to_string(),
    );
    let linked = json!({"focus":"pay","changes":[
        {"id":"pay","at":"ui/pay.ts#pay","needs":["rate"]},
        {"id":"rate","project":"lib","at":"price.py#price"},
        {"id":"label","project":"lib","at":"label.py#label"}
    ]})
    .to_string();
    let one = [
        "what-if",
        "--max-files",
        "1",
        "--also",
        "lib=../sdk",
        "--design",
        "-",
    ];
    let focused = run(&p, &[&one[..], &["--focus", "rate"]].concat(), &linked);
    let changes = focused["design"]["changes"].as_array().unwrap();
    assert_eq!(
        changes.iter().find(|c| c["id"] == "rate").unwrap()["state"],
        "located"
    );
    run(
        &p,
        &[
            &one[..],
            &["--replace", "lib:price.py", "--with", "../new.py"],
        ]
        .concat(),
        &linked,
    );
}

#[test]
fn another_use_may_have_a_transitively_closed_branch_even_with_a_shared_prerequisite() {
    let d = tempdir().unwrap();
    let p = d.path();
    let mut q = json!({"focus":"move","changes":[
        {"id":"move","needs":["foundation"]},{"id":"foundation"},
        {"id":"retrofit","needs":["foundation","bridge"]},
        {"id":"bridge","needs":[["locked","incompatible"]]},
        {"id":"locked","fixed":true},{"id":"incompatible","excludes":["move"]},
        {"id":"other","needs":["foundation",["locked","possible"]]},
        {"id":"possible","needs":["other"]}
    ]});
    let inspect = |input: &Value| {
        run(
            p,
            &["what-if", "--design", "-", "--stateless"],
            &input.to_string(),
        )["design"]["routes"][0]
            .clone()
    };
    let route = inspect(&q);
    assert_eq!(route["also"].as_array().unwrap().len(), 1);
    assert_eq!(route["also"][0]["id"], "other");
    assert_eq!(route["also"][0]["needs"], json!([["possible"]]));
    assert_eq!(route["closed"][0]["id"], "retrofit");
    assert_eq!(route["closed"][0]["blocked_by"], json!(["bridge"]));
    q["changes"][4]["fixed"] = json!(false);
    let reopened = inspect(&q);
    assert_eq!(reopened["also"].as_array().unwrap().len(), 2);
    assert_eq!(reopened["closed"], json!([]));
}

#[test]
fn a_new_use_must_be_possible_with_the_whole_original_choice() {
    let dir = tempdir().unwrap();
    let mut input = json!({"focus":"build","changes":[
        {"id":"build","needs":["core"]},{"id":"core"},
        {"id":"offline","needs":["core","sync","inspect"]},
        {"id":"sync","needs":[["publish","mirror"]]},
        {"id":"inspect","needs":["lease"]},{"id":"lease","excludes":["publish","mirror"]},
        {"id":"publish"},{"id":"mirror"},
        {"id":"reports","needs":["core","inspect"]},
        {"id":"on_demand","needs":["offline"]}
    ]});
    let inspect = |data: &Value| {
        run(
            dir.path(),
            &["what-if", "--design", "-", "--stateless"],
            &data.to_string(),
        )["design"]
            .clone()
    };
    let before = inspect(&input);
    let first = &before["routes"][0];
    let extras = first["also"].as_array().unwrap();
    assert_eq!(extras.len(), 1, "{first}");
    assert_eq!(extras[0]["id"], "reports");
    assert_eq!(extras[0]["add"], json!(["inspect", "lease", "reports"]));
    assert_eq!(first["closed"][0]["id"], "offline");
    assert_eq!(first["closed"][0]["reason"], "incompatible_requirements");
    assert!(
        first["closed"][0]["blocked_by"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s == "lease")
    );
    // Free one provider. Follow it to a use that is a second hop away.
    input["changes"][5]["excludes"] = json!(["publish"]);
    let reopened = inspect(&input);
    let also = &reopened["routes"][0]["also"][0];
    assert_eq!(also["id"], "offline");
    assert_eq!(
        also["add"],
        json!(["inspect", "lease", "mirror", "offline", "sync"])
    );
    let mut carry = first["together"].as_array().unwrap().clone();
    carry.extend(also["add"].as_array().unwrap().iter().cloned());
    input["include"] = json!(carry);
    let extended = inspect(&input);
    let next = extended["routes"][0]["also"]
        .as_array()
        .unwrap()
        .iter()
        .find(|q| q["id"] == "on_demand")
        .unwrap();
    assert_eq!(next["add"], json!(["on_demand"]));
}

#[test]
fn a_losing_step_can_have_several_enablers_and_other_uses() {
    let d = tempdir().unwrap();
    let p = d.path();
    tree(p, [A, B, C]);
    let original = proposal().to_string();
    let read = |data: &str| run(p, &["what-if", "--design", "-", "--stateless"], data);
    let first = read(&original);
    assert!(first.get("after").is_none());
    let q = &first["design"];
    assert_eq!(q["origin"], "proposed");
    assert_eq!(q["selected"], json!(["stream"]));
    let routes = q["routes"].as_array().unwrap();
    assert_eq!(routes.len(), 1);
    let r = &routes[0];
    assert_eq!(
        r["together"],
        json!([
            "cursor", "lease", "publish", "revision", "sequence", "stream"
        ])
    );
    assert_eq!(r["cycles"], json!([["lease", "revision"]]));
    assert_eq!(r["also"][0]["id"], "history");
    assert_eq!(r["also"][1]["id"], "retry");
    assert_eq!(r["also"][1]["needs"], json!([["audit"]]));
    assert!(q["blocked"].to_string().contains("borrow"));
    assert!(q["blocked"].to_string().contains("stale"));
    let item = |id: &str| {
        q["changes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()
    };
    assert_eq!(item("revision")["at"]["path"], "contract.txt");
    assert_eq!(item("sequence")["callers"][0]["path"], "entry.py");
    assert_eq!(item("cursor")["state"], "idea");
    assert_eq!(item("publish")["test"]["path"], "contract.txt");
    assert_eq!(q["limited"], false);
    assert!(!p.join(".weave").exists());
    let mut alternate = proposal();
    alternate["changes"][2]["fixed"] = json!(false);
    let variants = read(&alternate.to_string());
    assert_eq!(variants["design"]["routes"].as_array().unwrap().len(), 2);
    let branch = run(
        p,
        &["what-if", "--design", "-", "--focus", "retry"],
        &original,
    );
    assert_eq!(branch["design"]["focus"], "retry");
    assert_eq!(
        branch["design"]["routes"][0]["together"],
        json!(["audit", "lease", "retry", "revision"])
    );
    run(p, &["setup"], "");
    let prepared = run(p, &["what-if", "--design", "-"], &original);
    assert_eq!(prepared["design"], *q);
    fs::write(p.join("order.py"), "def another(x): return x\n").unwrap();
    let changed = read(&original);
    assert_eq!(changed["design"]["unresolved"], json!(["sequence"]));
    assert_ne!(changed["design"]["trial"], q["trial"]);
}

#[test]
fn proposals_cannot_grant_themselves_new_roots_or_reuse_another_projects_history() {
    let d = tempdir().unwrap();
    let p = d.path();
    tree(p, [A, B, C]);
    let other = tempdir().unwrap();
    let q = other.path();
    fs::write(q.join("view.rs"), "pub fn refresh(n:u32)->u32 { n + 1 }\n").unwrap();
    get(q, &["setup"]);
    get(
        q,
        &[
            "remember",
            "do not export this note",
            "--at",
            "view.rs#refresh",
        ],
    );
    let graph = fs::read(q.join(".weave/graph.v1")).unwrap();
    let project = format!("desktop={}", q.display());
    let plan =
        json!({"focus":"move","changes":[{"id":"move","at":"entry.py#dispatch","needs":["ui"]},
        {"id":"ui","project":"desktop","at":"view.rs#refresh"}]})
        .to_string();
    let ask = || {
        run(
            p,
            &[
                "what-if",
                "--design",
                "-",
                "--also",
                &project,
                "--stateless",
            ],
            &plan,
        )
    };
    let v = ask();
    assert!(
        !v.to_string().contains("do not export this note") && !v.to_string().contains("AppData")
    );
    assert_eq!(v["design"]["changes"][1]["at"]["symbol"], "refresh");
    assert_eq!(v["design"]["changes"][1]["project"], "desktop");
    let trial = &v["design"]["trial"];
    fs::write(q.join("view.rs"), "pub fn refresh(n:u32)->u32 { n - 1 }\n").unwrap();
    assert_ne!(ask()["design"]["trial"], *trial);
    assert_eq!(graph, fs::read(q.join(".weave/graph.v1")).unwrap());
    let args = ["what-if", "--design", "-", "--stateless"];
    rejected(p, &args, &plan);
    rejected(p, &args, &plan.replace("desktop", "../SENSITIVE_VALUE"));
    rejected(
        p,
        &args,
        &plan.replace("entry.py#dispatch", "../SENSITIVE_VALUE.txt"),
    );
    rejected(p, &args, &plan.replace("project", "root"));
    assert!(!p.join(".weave").exists());
}
fn tree(p: &Path, input: [&str; 3]) {
    for (name, code) in ["entry.py", "order.py", "outlet.py"].into_iter().zip(input) {
        fs::write(p.join(name), code).unwrap();
    }
    fs::write(
        p.join("contract.txt"),
        "replay rejects without publishing\n",
    )
    .unwrap();
}
#[test]
fn a_combined_replacement_is_one_snapshot_with_no_inherited_measurement() {
    let live = tempdir().unwrap();
    let p = live.path();
    let variant = tempdir().unwrap();
    let v = variant.path();
    tree(p, [A, B, C]);
    tree(v, [D, E, F]);
    let anchor = "entry.py#dispatch";
    let clean = get(v, &["scan", "--stateless", "--anchor", anchor]);
    let snap = get(p, &["setup"])["snapshot"].clone();
    let graph = fs::read(p.join(".weave/graph.v1")).unwrap();
    let paths = ["entry.py", "order.py", "outlet.py"];
    let replacements = paths.map(|s| v.join(s).to_str().unwrap().to_string());
    let sample = json!({"snapshot":snap,"calls":3,"at":"order.py#arrange","via":"entry.py:4",
   "serial":{"total_us":500,"part_us":23}})
    .to_string();
    let preview = |order: &[usize], observe: bool| {
        let mut args = vec!["what-if", "--scan", "--anchor", anchor];
        if observe {
            args.push("--observe");
        }
        for &i in order {
            args.extend(["--replace", paths[i], "--with", &replacements[i]]);
        }
        run(p, &args, if observe { &sample } else { "" })
    };
    let pair = preview(&[0, 1, 2], true);
    assert_eq!(pair["before"]["snapshot"], snap);
    assert_eq!(pair["before"]["reported"]["calls"], 3);
    assert_eq!(pair["paths"], json!(paths));
    assert!(pair["after"].get("reported").is_none());
    assert!(!pair["after"].to_string().contains("floor_us"));
    assert_eq!(pair["after"]["snapshot"], clean["snapshot"]);
    let all = preview(&[2, 0, 1], false);
    for field in [
        "status",
        "coverage",
        "findings",
        "investigation",
        "follow",
        "context",
    ] {
        assert_eq!(all["after"][field], clean[field], "{field}");
    }
    for order in [&[0][..], &[1], &[2], &[1, 2], &[0, 1], &[0, 2]] {
        assert_ne!(
            preview(order, false)["after"]["snapshot"],
            clean["snapshot"]
        );
    }
    assert_eq!(get(p, &["scan", "--stateless"])["snapshot"], snap);
    assert_eq!(graph, fs::read(p.join(".weave/graph.v1")).unwrap());
    for path in ["entry.py", "absent.rs", "../file", ".weave/project"] {
        rejected(
            p,
            &[
                "what-if",
                "--scan",
                "--replace",
                "entry.py",
                "--with",
                &replacements[0],
                "--replace",
                path,
                "--with",
                &replacements[1],
            ],
            "",
        );
    }
    fs::write(v.join(paths[2]), "password=SENSITIVE_VALUE\n").unwrap();
    rejected(
        p,
        &[
            "what-if",
            "--scan",
            "--replace",
            paths[0],
            "--with",
            &replacements[0],
            "--replace",
            paths[2],
            "--with",
            &replacements[2],
        ],
        "",
    );
    rejected(
        p,
        &[
            "what-if",
            "--scan",
            "--replace",
            paths[0],
            "--replace",
            paths[1],
            "--with",
            &replacements[0],
        ],
        "",
    );
    assert_eq!(fs::read_to_string(p.join(paths[1])).unwrap(), B);
    assert_eq!(graph, fs::read(p.join(".weave/graph.v1")).unwrap());
}
