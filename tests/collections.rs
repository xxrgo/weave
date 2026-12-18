//! Shared collection operations across explicit loops, callbacks and consumers.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn scan(p: &Path) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(["scan", "--stateless", "--metric", "time", "--json"])
        .current_dir(p)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice::<Value>(&output.stdout).unwrap()["findings"][0].clone()
}
fn check(file: &str, source: &str, role: &str, positive: bool) {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(p.join(file), source).unwrap();
    let h = scan(p);
    let found = h["evidence"].as_array().is_some_and(|es| {
        es.iter()
            .any(|e| e["role"] == role && e["basis"] == "syntax")
    });
    assert_eq!(found, positive, "{file} {source}\n{h}");
    if positive {
        assert_eq!(h["standing"], "question");
        assert!(h["objection"].as_str().unwrap().len() > 15);
    }
}
#[test]
fn front_consumption_requires_the_same_growing_or_draining_sequence() {
    for (f, s) in [
        (
            "queue.py",
            "def fold(xs):\n    queue = list(xs)\n    while queue:\n        use(queue.pop(0))\n",
        ),
        (
            "queue.js",
            "function fold(lines){while(lines.length){const row=lines.shift(); emit(row)}}",
        ),
        (
            "queue.ts",
            "function fold(lines:number[]){while(lines.length>0){const row=lines.shift()!;emit(row)}}",
        ),
        (
            "queue.rs",
            "fn fold(mut lines:Vec<Line>){while !lines.is_empty(){emit(lines.remove(0));}}",
        ),
        (
            "queue.cpp",
            "void fold(std::vector<int> work){while(!work.empty()){ emit(work.front()); work.erase(work.begin()); }}",
        ),
    ] {
        check(f, s, "front_removal", true)
    }
    for (f, s) in [
        (
            "queue.py",
            "def fold(q):\n    while q:\n        use(q.pop())\n",
        ),
        (
            "queue.py",
            "def fold(q):\n    while q:\n        use(other.pop(0))\n",
        ),
        (
            "queue.py",
            "def fold(q):\n    while q:\n        use(q.pop(0))\n        break\n",
        ),
        ("queue.ts", "function fold(q:number[]){return q.shift()}"),
        (
            "queue.cpp",
            "void fold(std::list<int> xs){while(!xs.empty()){xs.erase(xs.begin());}}",
        ),
        (
            "queue.cpp",
            "void fold(std::vector<int> xs){while(!xs.empty()){xs.erase(other.begin());}}",
        ),
        (
            "queue.rs",
            "fn fold(mut xs:Vec<u32>){while !xs.is_empty(){use_item(xs.swap_remove(0));}}",
        ),
    ] {
        check(f, s, "front_removal", false)
    }
}

#[test]
fn repeated_ordering_and_removal_must_refer_to_one_live_container() {
    let src = "def expand(nodes):\n    queue=list(nodes)\n    while queue:\n        queue.sort(key=rank)\n        best=queue.pop(0)\n        queue.extend(nearby(best))\n";
    check("walk.py", src, "repeated_order", true);
    check(
        "walk.py",
        &src.replace("queue.sort", "other.sort"),
        "repeated_order",
        false,
    );
    check(
        "walk.py",
        &src.replace("queue.sort(key=rank)", "print('queue.sort()')"),
        "repeated_order",
        false,
    );
}
#[test]
fn indexing_by_a_literal_field_and_attribute_access_have_the_same_geometry() {
    let src = "def lookup(inputs, sources):\n    for item in inputs:\n        for rec in sources:\n            if item['ref'] == rec['key']:\n                emit(rec)\n                break\n";
    check("lookup.py", src, "key_match", true);
    check(
        "lookup.py",
        &src.replace("rec['key']", "item['other']"),
        "key_match",
        false,
    );
    check(
        "lookup.py",
        &src.replace("rec['key']", "rec[item['ref']]"),
        "key_match",
        false,
    );
}
#[test]
fn an_iterator_callback_can_repeat_a_search_on_an_independent_input() {
    for (f, s) in [
        (
            "membership.js",
            "function allowed(rows,keys){return rows.filter(x=>keys.includes(x.id));}",
        ),
        (
            "membership.ts",
            "function allowed(rows: Row[],keys:number[]){return rows.map(x=>keys.indexOf(x.id));}",
        ),
        (
            "membership.rs",
            "pub fn allowed(rows:&[u32], keys:&[u32]){for r in rows { if keys.contains(r){emit(r)} }}",
        ),
        (
            "membership.py",
            "def allowed(rows,keys: list):\n    return [item for item in rows if item in keys]\n",
        ),
    ] {
        check(f, s, "search", true)
    }
    for (f, s) in [
        (
            "membership.js",
            "function allowed(rows,keys){return rows.filter(x=>x.keys.includes(x.id));}",
        ),
        (
            "membership.js",
            "function allowed(rows,keys){return rows.filter(x=>keys.includes(7));}",
        ),
        (
            "membership.js",
            "function allowed(rows,keys){return rows.filter(x=>keys.has(x.id));}",
        ),
        (
            "membership.rs",
            "fn allowed(rows:&[u32], keys:&HashSet<u32>){for r in rows {if keys.contains(r){emit(r)}}}",
        ),
        (
            "membership.py",
            "def allowed(rows,keys):\n    return [item for item in rows if item in keys]\n",
        ),
    ] {
        check(f, s, "search", false)
    }
}

#[test]
fn growing_windows_and_invariant_inputs_are_not_mixed_up() {
    let src = "def running(xs):\n    out=[]\n    for end in range(len(xs)):\n        out.append(sum(xs[:end+1]))\n    return out\n";
    check("totals.py", src, "overlap", true);
    for wrong in ["xs[:3]", "xs[end:end+1]", "xs", "ys[:end+1]"] {
        check(
            "totals.py",
            &src.replace("xs[:end+1]", wrong),
            "overlap",
            false,
        )
    }
    check(
        "all.rs",
        "fn emit_all(rows:&Vec<Row>){for x in rows.iter(){let all=rows.clone(); compare(x,all);}}",
        "construction",
        true,
    );
    check(
        "all.rs",
        "fn emit_all(rows:&Vec<Row>){for x in rows.iter(){let all=x.clone(); compare(x,all);}}",
        "construction",
        false,
    );
}

#[test]
fn testing_for_any_result_must_keep_effects_visible() {
    check(
        "matching.js",
        "function matches(rows){return rows.filter(row=>row.active).length > 0;}",
        "demand",
        true,
    );
    check(
        "matching.js",
        "function matches(rows){return rows.filter(row=>row.active).length > 3;}",
        "demand",
        false,
    );
    check(
        "matching.py",
        "def matches(rows): return len([r for r in rows if r.active]) != 0",
        "demand",
        true,
    );
}

#[test]
fn items_can_be_appended_after_a_front_removal_without_confusing_an_inner_drain() {
    let live = "function expand(pending: Item[]){while(pending.length>0){const x=pending.shift()!;for(const next of x.edges){pending.push(next);}}}";
    check("frontier.ts", live, "front_removal", true);
    let wrong = "function expand(pending: Item[]){while(pending.length>0){for(const batch of other){batch.shift();} pending.pop();}}";
    check("frontier.ts", wrong, "front_removal", false);
}
