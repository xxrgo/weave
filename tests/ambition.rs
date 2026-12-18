//! The agent can start broad, narrow with independently discovered areas,
//! and disprove a lead without retaining the prompt or altering the checkout.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(p: &Path, args: &[&str], body: &str) -> Value {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(args)
        .arg("--json")
        .env("PATH", "")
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
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn ask(p: &Path, prompt: &str, anchor: &str) -> Value {
    if anchor.is_empty() {
        return run(p, &["ask", prompt], "");
    }
    run(p, &["ask", prompt, "--anchor", anchor, "--limit", "1"], "")
}
fn first(r: &Value) -> &Value {
    &r["findings"][0]
}
fn has(f: &Value, role: &str) -> bool {
    f["evidence"].as_array().is_some_and(|a| {
        a.iter()
            .any(|e| e["role"] == role && e["basis"] == "syntax")
    })
}
fn expect(f: &Value, roles: &[&str]) {
    assert_eq!(f["standing"], "question", "{f}");
    for role in roles {
        assert!(has(f, role), "missing {role}: {f}")
    }
    assert!(f["evidence"].as_array().unwrap().len() <= 8);
    assert!(!f["objection"].as_str().unwrap().is_empty());
    assert!(!f["check"].as_str().unwrap().is_empty());
    assert!(!f.to_string().contains("5000"));
}
const JOIN: &str = "def accrue(invoices, charges):\n    for row in invoices:\n        for fee in charges:\n            if row.id == fee.owner:\n                apply(row,fee)\n";
const RANK: &str = "def winner(readings):\n    return sorted(readings, reverse=True)[0]\n";
const CPP: &str = "int reconcile(const std::vector<int>& samples,const std::vector<int>& keys){\n int n = 0;\n for(const auto sample : samples) {\n   if(std::find(keys.begin(), keys.end(), sample) != keys.end()) ++n;\n }\n return n;\n}\n";
#[test]
fn ordinary_project_request_explores_different_areas_without_a_symbol_or_a_toolchain() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for (path, src) in [
        ("ledger/calc.py", JOIN),
        ("signal/top.py", RANK),
        ("tests/tempting.py", JOIN),
        ("dummy/word.py", "def game(): pass\n"),
    ] {
        let file = p.join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, src).unwrap()
    }
    let first_pass = run(p, &["scan"], "");
    assert_eq!(
        first_pass["findings"].as_array().unwrap().len(),
        2,
        "{first_pass}"
    );
    expect(
        first(&first_pass),
        &["outer_loop", "inner_loop", "key_match"],
    );
    expect(&first_pass["findings"][1], &["ordering", "demand"]);
    assert!(
        first_pass["investigation"]["check"]
            .as_str()
            .unwrap()
            .contains("whole")
    );
    let repeated = run(
        p,
        &[
            "scan",
            "--path",
            "ledger",
            "--path",
            "signal",
            "--stateless",
        ],
        "",
    );
    assert_eq!(first_pass["findings"], repeated["findings"]);
    let direct = run(p, &["scan", "--anchor", "ledger/calc.py#accrue"], "");
    assert_eq!(first(&direct), first(&first_pass));
    assert!(!p.join(".weave").exists());
    assert!(
        ask(p, "Optimize the flight schedule", "")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        ask(p, "Optimize this", "missing.cpp#unknown")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    run(p, &["setup"], "");
    assert_eq!(run(p, &["scan"], "")["findings"], first_pass["findings"]);
    let scoped = run(p, &["scan", "--path", "signal"], "");
    assert_eq!(scoped["findings"].as_array().unwrap().len(), 1);
    assert_eq!(first(&scoped), &first_pass["findings"][1]);
    let missing = run(p, &["scan", "--path", "sign"], "");
    assert!(missing["findings"].as_array().unwrap().is_empty());
    assert!(!p.join(".ael").exists());
}
#[test]
fn inspect_both_sides_of_a_consumer_even_when_the_hot_helper_is_anchored() {
    let t = tempdir().unwrap();
    let p = t.path();
    let src = "def rank_rows(readings):\n    return sorted(readings)\ndef head(rows):\n    return rank_rows(rows)[:4]\ndef archive(rows):\n    return rank_rows(rows)\n";
    fs::write(p.join("signal.py"), src).unwrap();
    for anchor in [
        "signal.py#head",
        "signal.py#rank_rows",
        "signal.py:4",
        "signal.py:2",
    ] {
        let r = ask(p, "optimize this", anchor);
        let hit = first(&r);
        expect(
            hit,
            &["ordering", "demand", "producer_call", "other_consumer"],
        );
        assert!(hit["objection"].as_str().unwrap().contains("order"));
        assert_eq!(first(&ask(p, "5000x this", anchor)), hit);
    }
    let proposal = src.replace("rank_rows(rows)[:4]", "smallest(rows, 4)");
    let diff = run(
        p,
        &[
            "what-if",
            "--scan",
            "--path",
            "signal.py",
            "--replace",
            "signal.py",
        ],
        &proposal,
    );
    assert!(has(first(&diff["before"]), "demand"));
    assert!(!has(first(&diff["after"]), "demand"));
    assert_eq!(fs::read_to_string(p.join("signal.py")).unwrap(), src);
    for wrong in [
        src.replace("rank_rows(rows)[:4]", "foreign.rank_rows(rows)[:4]"),
        src.replace(
            "return rank_rows(rows)[:4]",
            "rank_rows = other\n    return rank_rows(rows)[:4]",
        ),
        src.replace("[:4]", "[:]"),
        format!("{src}def rank_rows(rows): return rows\n"),
    ] {
        fs::write(p.join("signal.py"), &wrong).unwrap();
        assert!(
            !has(first(&ask(p, "Optimize this", "signal.py#head")), "demand"),
            "{wrong}"
        );
    }
}
#[test]
fn eliminate_full_ordering_and_materialization_for_a_bounded_result() {
    let t = tempdir().unwrap();
    let p = t.path();
    for (file, src, role) in [
        ("winner.py", RANK, "ordering"),
        (
            "winner.ts",
            "function winner(nums:number[]){return nums.sort((a,b)=>b-a)[0];}",
            "ordering",
        ),
        (
            "winner.rs",
            "fn winner(mut xs:Vec<i32>)->i32{ xs.sort_unstable(); xs[0] }",
            "ordering",
        ),
        (
            "winner.cpp",
            "int winner(std::vector<int> xs) {std::sort(xs.begin(),xs.end());return xs.front();}",
            "ordering",
        ),
        (
            "early.py",
            "def winner(data):\n    rows = list(data)\n    return rows[:8]\n",
            "materialization",
        ),
        (
            "early.js",
            "function winner(items){return Array.from(items).slice(0, 3);}",
            "materialization",
        ),
    ] {
        fs::write(p.join(file), src).unwrap();
        let r = ask(p, "optimize this", &format!("{file}#winner"));
        expect(first(&r), &[role, "demand"]);
        assert_eq!(first(&r)["kind"], "demand");
    }
}
#[test]
fn whole_project_finds_cpp_search_and_scoped_queries_withdraw_on_an_index() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(p.join("engine.cpp"), CPP).unwrap();
    let wide = run(p, &["scan"], "");
    expect(first(&wide), &["outer_loop", "search"]);
    let r = ask(p, "optimize this", "engine.cpp:4");
    expect(first(&r), &["outer_loop", "search", "span"]);
    run(p, &["setup"], "");
    assert_eq!(wide["findings"], run(p, &["scan"], "")["findings"]);
    let after = CPP.replace(
        "std::find(keys.begin(), keys.end(), sample) != keys.end()",
        "index.contains(sample)",
    );
    fs::write(p.join("engine.cpp"), &after).unwrap();
    assert!(!has(first(&run(p, &["scan"], "")), "search"));
}
#[test]
fn compare_an_inner_search_to_a_small_nearby_repeat_and_reject_unrelated_inputs() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src = "function audit(x){return x;}\nfunction resolve(rows, catalog){\n audit(rows);audit(rows);\n for (const row of rows) {\n const item = catalog.find(c => c.code === row.id);\n emit(item);\n }\n}\n";
    fs::write(p.join("join.js"), src).unwrap();
    let r = ask(p, "optimize this", "join.js#resolve");
    expect(first(&r), &["outer_loop", "search", "key_match"]);
    for wrong in [
        src.replace("catalog.find", "row.catalog.find"),
        src.replace("row.id", "constant"),
        src.replace("c.code", "row.code"),
        src.replace(
            "catalog.find(c => c.code === row.id)",
            "catalog.get(row.id)",
        ),
        src.replace(
            "catalog.find(c => c.code === row.id)",
            "'catalog.find(c => c.code === row.id)'",
        ),
    ] {
        fs::write(p.join("join.js"), &wrong).unwrap();
        assert!(
            !has(first(&ask(p, "optimize this", "join.js#resolve")), "search"),
            "{wrong}"
        );
    }
}
#[test]
fn exploration_is_possible_even_when_no_algorithmic_fix_is_proven() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fs::write(
        p.join("flow.cpp"),
        "void deliver(const Batch &batch){\n for(auto &x:batch) {\n   dispatch(x);\n }\n}\n",
    )
    .unwrap();
    let r = run(p, &["scan"], "");
    expect(first(&r), &["outer_loop", "per_item"]);
    assert!(first(&r)["check"].as_str().unwrap().contains("count"));
    assert!(
        ask(p, "Where is deliver?", "flow.cpp#deliver")
            .get("investigation")
            .is_none()
    );
}

#[test]
fn a_batch_build_needs_an_independent_source_across_the_entire_loop() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for (thefile, src) in [
        (
            "rebuild.py",
            "def tally(rows, allowed):\n    for row in rows:\n        if row in set(allowed):\n            report(row)\n",
        ),
        (
            "rebuild.rs",
            "fn tally(rows:Vec<Row>, allowed:&[u32]){\n  for row in rows {\n    let buf=allowed.to_vec();\n    report(row,buf);\n  }\n}",
        ),
    ] {
        fs::write(p.join(thefile), src).unwrap();
        assert_eq!(
            first(&run(p, &["scan", "--path", thefile], ""))["kind"],
            "rebuild"
        );
        let derived = src
            .replace(
                "if row in set(allowed)",
                "allowed = row.rules\n        if row in set(allowed)",
            )
            .replace(
                "let buf=allowed",
                "let allowed=row.rules;\n    let buf=allowed",
            );
        fs::write(p.join(thefile), derived).unwrap();
        assert_ne!(
            first(&run(p, &["scan", "--path", thefile], ""))["kind"],
            "rebuild"
        );
    }
    for statement in [
        "allowed.clear()",
        "allowed.append(row)",
        "allowed = refresh(row)",
        "allowed += row",
    ] {
        fs::write(p.join("mut.py"),format!("def tally(rows,allowed):\n    for row in rows:\n        ok = row in set(allowed)\n        {statement}\n")).unwrap();
        assert_ne!(
            first(&run(p, &["scan", "--path", "mut.py"], ""))["kind"],
            "rebuild",
            "{statement}"
        );
    }
}

#[test]
fn a_call_per_item_can_multiply_a_separate_visit_in_another_module() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    let src = "from inventory import lookup_price\ndef receipt(products, offers):\n    total = 0\n    for item in products:\n        total += lookup_price(item,offers)\n    return total\n";
    let dep = "def lookup_price(product,prices):\n    best = 0\n    for amount in prices:\n        best = adjust(best,product,amount)\n    return best\n";
    fs::write(p.join("shop.py"), src).unwrap();
    fs::write(p.join("inventory.py"), dep).unwrap();
    let hit = run(p, &["scan", "--path", "shop.py", "--metric", "time"], "");
    let f = first(&hit);
    expect(
        f,
        &[
            "outer_loop",
            "per_item",
            "candidate_definition",
            "dependency_loop",
        ],
    );
    assert_eq!(f["kind"], "amplification");
    assert!(
        f["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["path"] == "inventory.py")
    );
    for wrong in [
        src.replace("from inventory", "from remote"),
        src.replace("lookup_price(item", "client.lookup_price(item"),
        src.replace("total = 0", "total = 0\n    lookup_price = other"),
    ] {
        fs::write(p.join("shop.py"), wrong).unwrap();
        assert_ne!(
            first(&run(p, &["scan", "--path", "shop.py"], ""))["kind"],
            "amplification"
        );
    }
}

#[test]
fn unsupported_or_misleading_cost_shapes_do_not_become_direct_savings() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    for (file, src) in [
        ("full.py", "def resolve(items): return sorted(items)[:]"),
        (
            "shadow.py",
            "def resolve(items, sorted): return sorted(items)[0]",
        ),
        (
            "alias.py",
            "from custom import sorted\ndef resolve(items): return sorted(items)[0]",
        ),
        (
            "effect.py",
            "def resolve(xs):\n    items = sorted(xs)\n    save(items)\n    return items[0]",
        ),
        (
            "pair.js",
            "function resolve(rows,catalog){for(const row of rows){const first=catalog.find(x=>x.id!==row.id)}}",
        ),
        (
            "wrong.cpp",
            "int resolve(std::vector<int> x, std::vector<int> y){ std::sort(x.begin(),y.end());return x.front();}",
        ),
        (
            "small.cpp",
            "int resolve(std::vector<int> x){ for(int i=0;i<4;++i) emit(x[i]);return 1;}",
        ),
        (
            "lambda.cpp",
            "void resolve(const Keys &xs){for (auto &x : xs){ later([&]{use(x);}); }}",
        ),
    ] {
        fs::write(p.join(file), src).unwrap();
        let r = run(p, &["scan", "--path", file], "");
        assert!(
            r["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["kind"] == "area"),
            "{file}: {r}"
        );
    }
}

#[test]
fn the_agent_can_locate_a_selection_boundary_without_guessing_the_domain() {
    let t = tempdir().unwrap();
    let p = t.path();
    for (file, body) in [
        (
            "view.cpp",
            "void paint(const Rows& rows){\n for(auto &r : rows){\n  if (!r.active) continue;\n  submit(r);\n }\n}",
        ),
        (
            "work.rs",
            "fn apply(jobs: Vec<Job>){\n for task in jobs {\n  if task.done {continue;}\n  process(task);\n }\n}",
        ),
        (
            "rules.py",
            "def collect(batch):\n    for record in batch:\n        if not record.included: continue\n        emit(record)\n",
        ),
    ] {
        fs::write(p.join(file), body).unwrap();
        let r = run(p, &["scan", "--path", file], "");
        let h = first(&r);
        expect(h, &["outer_loop", "skip", "per_item"]);
        assert!(h["check"].as_str().unwrap().contains("retained"));
        assert!(h["objection"].as_str().unwrap().contains("update"));
    }
    for guard in [
        "if not visible: continue",
        "if not row.visible: return",
        "if not row.visible: break",
    ] {
        fs::write(p.join("wrong.py"),format!("def draw(rows, visible):\n    for row in rows:\n        {guard}\n        emit(row)\n")).unwrap();
        assert!(!has(
            first(&run(p, &["scan", "--path", "wrong.py"], "")),
            "skip"
        ));
    }
}

#[test]
fn a_single_returned_result_can_be_smaller_than_the_full_materialization() {
    let t = tempdir().unwrap();
    let p = t.path();
    for (file, source) in [
        (
            "head.rs",
            "fn first(xs:&[i32])->i32{ let values = xs.iter().collect::<Vec<_>>(); values[0] }",
        ),
        (
            "head.py",
            "def first(xs):\n    data = [transform(x) for x in xs]\n    return len(data)\n",
        ),
        (
            "head.ts",
            "function first(xs: number[]) {const values = xs.map(double); return values[0];}",
        ),
    ] {
        fs::write(p.join(file), source).unwrap();
        expect(
            first(&run(p, &["scan", "--path", file], "")),
            &["materialization", "demand"],
        );
    }
}

#[test]
fn per_item_search_is_recoverable_without_app_names_or_language_prompts() {
    let t = tempdir().unwrap();
    let p = t.path();
    for (file, source) in [
        (
            "match.rs",
            "fn resolve(records:&[Row], ids:&[u32]) {for k in ids {let found=records.iter().find(|r|r.id==k);take(found);}}",
        ),
        (
            "match.cpp",
            "void resolve(const Rows &entries, const Keys &keys){for(const auto& k:keys){auto found=std::find_if(entries.begin(),entries.end(),[&](const Entry& e){return e.id==k;});emit(found);}}",
        ),
        (
            "match.py",
            "def resolve(rows, ids):\n    for number in ids:\n        found = next((r for r in rows if r.key == number), None)\n        take(found)\n",
        ),
    ] {
        fs::write(p.join(file), source).unwrap();
        let r = run(p, &["scan", "--path", file], "");
        expect(first(&r), &["search", "outer_loop", "key_match"]);
    }
}

#[test]
fn a_builtin_spelling_does_not_disable_unrelated_work_in_the_file() {
    let t = tempdir().unwrap();
    let p = t.path();
    for (file, text) in [
        (
            "sort.rs",
            "pub fn next(mut input: Vec<u32>) -> u32 {\n input.sort();\n input[0]\n}\n",
        ),
        (
            "pick.py",
            "def next(data): return data\n\ndef pick(values): return sorted(values)[0]\n",
        ),
        (
            "unrelated.py",
            "from custom import list\ndef pick(values): return sorted(values)[0]\n",
        ),
        ("literal.py", "def head(rows, next): return list(rows)[0]\n"),
        (
            "frontend.ts",
            "function head(data: Item[], list: string[]) { return data.sort(order)[0]; }",
        ),
    ] {
        fs::write(p.join(file), text).unwrap();
        let r = run(p, &["scan", "--path", file], "");
        assert_eq!(first(&r)["kind"], "demand", "{file} {r}");
    }
    for (file, text) in [
        (
            "assign.py",
            "def head(rows):\n    sorted = other\n    return sorted(rows)[0]\n",
        ),
        (
            "shadow.py",
            "def sorted(values): return values\n\ndef pick(values): return sorted(values)[0]\n",
        ),
        (
            "custom.rs",
            "fn head(values: Vec<i32>) -> i32 { sorted(values)[0] }",
        ),
        (
            "js.js",
            "function choose(Array,xs) {return Array.from(xs)[0];}",
        ),
    ] {
        fs::write(p.join(file), text).unwrap();
        let r = run(p, &["scan", "--path", file], "");
        assert_ne!(first(&r)["kind"], "demand", "{file} {r}");
    }
}
