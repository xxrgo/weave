//! A caller can preserve request order without imposing it on a forward reader.
//! A nested adapter and its independent callers still have different obligations.
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};
use std::{fs, path::Path};

fn invoke(project: &Path, args: &[&str], input: &str) -> Result<Value, String> {
    let mut process = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(project)
        .args(args)
        .arg("--json")
        .env("PATH", "")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let result = process.wait_with_output().unwrap();
    if !result.status.success() {
        return Err(String::from_utf8(result.stderr).unwrap());
    }
    Ok(serde_json::from_slice(&result.stdout).unwrap())
}

fn scan(d: &Path, anchor: &str) -> Value {
    invoke(d, &["scan", "--stateless", "--anchor", anchor], "").unwrap()
}

fn observe(d: &Path, sample: &Value) -> Result<Value, String> {
    invoke(
        d,
        &["scan", "--stateless", "--observe"],
        &sample.to_string(),
    )
}

fn has(report: &Value, role: &str) -> bool {
    report["investigation"]["evidence"]
        .as_array()
        .is_some_and(|e| e.iter().any(|c| c["role"] == role))
}

fn experiment(report: &Value, role: &str) -> Value {
    let q = &report["investigation"];
    assert!(has(report, role), "{q}");
    assert!(q["check"].as_str().unwrap().contains('?'));
    assert!(q["evidence"].as_array().unwrap().len() <= 8);
    q.clone()
}

#[test]
fn using_the_keys_again_is_evidence_only_with_matching_bindings() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::write(d.join("s.py"), HISTORY).unwrap();
    let q = experiment(&scan(d, "s.py:22"), "keyed_write");
    let link = q["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["role"] == "keyed_write")
        .unwrap();
    assert_eq!(link["line"], 21);
    assert_eq!(link["end_line"], 22);
    assert!(q["check"].as_str().unwrap().contains("by key"));
    for body in [
        HISTORY.replace("slots, chunk", "slots, old_chunk"),
        HISTORY.replace("out[slot] = item", "out[slot] = other"),
        HISTORY.replace("out[slot]", "out[elsewhere]"),
        HISTORY.replace("zip(slots, chunk)", "zip(slots, chunk[::-1])"),
        HISTORY.replace(
            "        for slot, item",
            "        chunk = []\n        for slot, item",
        ),
        format!("from other import zip\n{HISTORY}"),
    ] {
        fs::write(d.join("s.py"), body).unwrap();
        let q = scan(d, "s.py#report");
        assert!(has(&q, "ordered_input"));
        assert!(!has(&q, "keyed_write"));
    }
}

#[test]
fn range_bindings_depend_only_on_the_builtins_the_call_uses() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    let body = HISTORY.replace("range(n)", "range(len(source))");
    let sample = |source: &str| {
        fs::write(p.join("s.py"), source).unwrap();
        let report = scan(p, "s.py#report");
        let line = source
            .lines()
            .position(|l| l.contains("return convert"))
            .unwrap()
            + 1;
        observe(p, &json!({"at":"s.py#convert","via":format!("s.py:{line}"),"snapshot":report["snapshot"],"calls":2})).is_ok()
    };
    assert!(sample(&format!("from other import len\n{HISTORY}")));
    assert!(sample(&format!("from other import len as length\n{body}")));
    for hidden in [
        "from other import helper as range",
        "from other import helper as len",
        "def range(n): return [0]",
        "def len(xs): return 0",
        "from other import *",
    ] {
        assert!(!sample(&format!("{hidden}\n{body}")), "{hidden}");
    }
}

#[test]
fn a_range_built_from_length_is_unambiguous_only_with_the_two_builtin_calls() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let body = HISTORY.replace("range(n)", "range(len(source))");
    fs::write(d.join("s.py"), &body).unwrap();
    let r = scan(d, "s.py#report");
    experiment(&r, "ordered_input");
    let mut sample = json!({"at":"s.py#convert","via":"s.py:11","calls":2,"snapshot":r["snapshot"],"alternative":"s.py#blocks"});
    let measured = observe(d, &sample).unwrap();
    experiment(&measured, "ordered_input");
    assert!(has(&measured, "suggested_alternative"));
    for case in [
        format!("from other import len\n{body}"),
        body.replace("source, n):", "source, len):"),
        body.replace("len(source)", "len(get())"),
        body.replace("range(len(source))", "range(len(source), step())"),
        body.replace("range(len(source))", "range(len(source)), range(n)"),
    ] {
        fs::write(d.join("s.py"), &case).unwrap();
        sample["snapshot"] = scan(d, "s.py#report")["snapshot"].clone();
        sample["via"] = json!(if case.starts_with("from") {
            "s.py:12"
        } else {
            "s.py:11"
        });
        assert!(observe(d, &sample).is_err(), "{case}");
    }
}

#[test]
fn an_observed_call_disambiguates_independent_generated_inputs() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let more=HISTORY.replace("    return convert(source, range(n))", "    if n < 10:\n        return convert(source, range(3))\n    return convert(source, range(n))");
    fs::write(d.join("s.py"), more).unwrap();
    for i in [12, 13] {
        let snap = scan(d, "s.py#report")["snapshot"].clone();
        let sample =
            json!({"at":"s.py#convert","via":format!("s.py:{i}"),"calls":3,"snapshot":snap});
        let observation = observe(d, &sample).unwrap();
        let q = experiment(&observation, "ordered_input");
        let anchored = invoke(
            d,
            &[
                "scan",
                "--stateless",
                "--observe",
                "--anchor",
                "s.py#report",
            ],
            &sample.to_string(),
        )
        .unwrap();
        assert_eq!(anchored["investigation"], q);
        assert!(
            q["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["role"] == "reported_call" && e["line"] == i)
        );
    }
}

#[test]
fn an_explicit_pair_and_work_sample_keep_the_same_obligation() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::write(d.join("s.py"), STOCK).unwrap();
    let focus = scan(d, "s.py#bill");
    let mut sample = json!({"snapshot":focus["snapshot"],"at":"s.py#lookup","calls":12,"alternative":"s.py#bill","work":{"made":390,"used":25}});
    let measured = observe(d, &sample).unwrap();
    assert!(has(&measured, "suggested_alternative"));
    assert!(has(&measured, "composed_call"));
    assert_eq!(measured["reported"]["work"], sample["work"]);
    sample["alternative"] = json!("s.py#separately");
    assert!(!has(&observe(d, &sample).unwrap(), "composed_call"));
}

#[test]
fn ordering_does_not_follow_mutation_or_a_callback_that_is_not_a_key() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let js = r#"function walk(state, ids) {
    const rows=[];
    for (const k of ids) rows.push(state[k]);
    return rows;
}
function full(a,n) {
    return walk(a,Array.from({length:n}, (x,i)=>i));
}
function chosen(a,k) {
    k.sort((u,v)=>u-v);
    return walk(a,k);
}
"#;
    fs::write(d.join("m.js"), js).unwrap();
    experiment(&scan(d, "m.js#walk"), "ordered_input");
    for body in [
        js.replace("full(a,n)", "full(a,n,Array)"),
        js.replace("(x,i)=>i", "(x,i)=>x"),
        js.replace("(x,i)=>i", "async (x,i)=>i"),
        js.replace("k.sort", "a.sort"),
        js.replace("u-v", "v-u"),
        js.replace("u-v", "0"),
        js.replace("walk(a,k)", "walk(reverse(k),k)"),
        js.replace("return walk(a,k)", "k = change(); return walk(a,k)"),
    ] {
        fs::write(d.join("m.js"), &body).unwrap();
        assert!(!has(&scan(d, "m.js#walk"), "ordered_input"), "{body}");
    }
}

#[test]
fn an_unrelated_import_cannot_gain_a_call_through_a_local_spelling() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::write(d.join("data.py"), HISTORY).unwrap();
    for body in [
        "from data import report as build\ndef entry(data,build):\n    return build(data,len(data))\n",
        "from data import report as build\nbuild = unrelated\ndef entry(data):\n    return build(data,len(data))\n",
        "from data import report as build\ndef entry(data):\n    return build(data)\n",
        "from data import report as build\nfrom alt import make as build\ndef entry(data):\n    return build(data,len(data))\n",
        "from data import report as build\ndef entry(data):\n    return nested(build(data,len(data)))\n",
    ] {
        fs::write(d.join("r.py"), body).unwrap();
        assert!(!has(&scan(d, "r.py#entry"), "ordered_input"), "{body}");
    }
}

const HISTORY: &str = r#"def convert(source, keys):
    out = []
    cursor = 0
    for k in keys:
        while cursor + 1 < len(source) and source[cursor + 1][0] <= k:
            cursor += 1
        out.append(source[cursor][1])
    return out

def report(source, n):
    return convert(source, range(n))

def blocks(bins, source):
    out = {}
    for slots in bins:
        slots.sort()
        if source is not None:
            chunk = convert(source, slots)
        else:
            chunk = []
        for slot, item in zip(slots, chunk):
            out[slot] = item
    return out

def decoy(data):
    return data
"#;

#[test]
fn a_shared_input_can_cross_an_ordering_boundary() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::write(d.join("s.py"), HISTORY).unwrap();
    let role = "ordered_input";
    let r = scan(d, "s.py#report");
    let q = experiment(&r, role);
    let mut lines: Vec<_> = q["evidence"]
        .as_array()
        .unwrap()
        .iter()
        .map(|e| e["line"].as_u64().unwrap())
        .collect();
    lines.sort_unstable();
    for loc in [4, 11, 16, 18] {
        assert!(lines.contains(&loc), "{lines:?}");
    }
    assert!(q["check"].as_str().unwrap().contains("convert"));
    let next = q["follow_up"].as_str().unwrap();
    assert!(
        next.contains("order") && next.contains("duplicate"),
        "{next}"
    );
    for s in [
        "s.py",
        "s.py#convert",
        "s.py#blocks",
        "s.py:1",
        "s.py:4",
        "s.py:11",
        "s.py:16-18",
        "s.py:18",
    ] {
        let other = scan(d, s);
        assert_eq!(experiment(&other, role)["check"], q["check"], "{s}");
    }
    for opts in [
        &["scan", "--stateless", "--path", "s.py"][..],
        &["scan", "--stateless"][..],
    ] {
        experiment(&invoke(d, opts, "").unwrap(), role);
    }
    for s in ["s.py:3", "s.py#decoy", "s.py#Nonesuch::report"] {
        assert!(!has(&scan(d, s), role), "{s}");
    }
    assert!(!d.join(".weave").exists());
    invoke(d, &["setup"], "").unwrap();
    let warm = invoke(d, &["scan", "--anchor", "s.py#report"], "").unwrap();
    assert_eq!(warm["investigation"], q);
    assert_eq!(warm["snapshot"], r["snapshot"]);
}

#[test]
fn nested_range_has_one_outer_measurement_and_still_checks_the_selected_slot() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::write(d.join("s.py"), HISTORY).unwrap();
    let snap = scan(d, "s.py#report")["snapshot"].clone();
    let mut sample = json!({"snapshot":snap,"at":"s.py#convert","via":"s.py:11","calls":1,"work":{"made":40,"used":3}});
    let result = observe(d, &sample).unwrap();
    let q = experiment(&result, "ordered_input");
    assert!(has(&result, "reported_target") && has(&result, "reported_call"));
    assert!(q["check"].as_str().unwrap().contains("3 of 40"));
    assert_eq!(result["reported"]["work"], sample["work"]);
    sample["alternative"] = json!("s.py#decoy");
    let other = observe(d, &sample).unwrap();
    assert!(!has(&other, "ordered_input"));
    sample.as_object_mut().unwrap().remove("alternative");
    sample.as_object_mut().unwrap().remove("via");
    experiment(&observe(d, &sample).unwrap(), "ordered_input");
    sample["work"] = json!({"made":0,"used":0});
    sample["calls"] = json!(0);
    assert!(!has(&observe(d, &sample).unwrap(), "ordered_input"));
    for line in [
        "return convert(source, range(n)), convert(source, range(n))",
        "return convert(source, range(run(n)))",
        "return convert(source, ticks(n))",
        "return run(convert(source, range(n)))",
    ] {
        fs::write(
            d.join("s.py"),
            HISTORY.replace("return convert(source, range(n))", line),
        )
        .unwrap();
        let snap = scan(d, "s.py#report")["snapshot"].clone();
        let ambiguous = json!({"snapshot":snap,"at":"s.py#convert","via":"s.py:11","calls":1});
        assert!(observe(d, &ambiguous).is_err(), "{line}");
    }
    assert!(!d.join(".weave").exists());
}

#[test]
fn unrelated_edits_and_moved_checks_are_distinct() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::write(d.join("s.py"), HISTORY).unwrap();
    let cmp = |body: &str| {
        invoke(
            d,
            &[
                "what-if",
                "--stateless",
                "--scan",
                "--anchor",
                "s.py#convert",
                "--replace",
                "s.py",
            ],
            body,
        )
        .unwrap()
    };
    let moved = cmp(&format!("\n{HISTORY}\ndef extra(x): return x\n"));
    assert!(moved.get("replay_experiment").is_none());
    let change = cmp(&HISTORY.replace(
        "out.append(source",
        "if k == 9:\n            raise ValueError()\n        out.append(source",
    ));
    assert_eq!(change["replay_experiment"]["reason"], "shared_path_changed");
    let misleading = cmp(&HISTORY.replace("slots.sort()", "other.sort()"));
    assert!(has(&misleading["before"], "ordered_input"));
    assert!(!has(&misleading["after"], "ordered_input"));
    assert!(misleading.get("replay_experiment").is_some());
    let sample = json!({"snapshot":misleading["before"]["snapshot"],"at":"s.py#convert","calls":1});
    fs::write(
        d.join("s.py"),
        HISTORY.replace("slots.sort()", "other.sort()"),
    )
    .unwrap();
    assert!(
        observe(d, &sample)
            .unwrap_err()
            .contains("snapshot changed")
    );
    fs::write(d.join("s.py"), HISTORY).unwrap();
    experiment(&observe(d, &sample).unwrap(), "ordered_input");
}

#[test]
fn reordered_inputs_need_an_actual_call_and_an_actual_traversal() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    for body in [
        HISTORY.replace("slots.sort()", "slots.sort(reverse=True)"),
        HISTORY.replace("slots.sort()", "if not slots: slots.sort()"),
        HISTORY.replace("slots.sort()", "slots.sort()\n        slots = fresh()"),
        HISTORY.replace("slots.sort()", "slots.sort()\n        slots.append(1)"),
        HISTORY.replace("slots.sort()", "other.sort()"),
        HISTORY.replace("slots.sort()", "# slots.sort()"),
        HISTORY.replace("source is not None", "mutate(slots)"),
        HISTORY.replace("convert(source, slots)", "convert(slots, source)"),
        HISTORY.replace("convert(source, slots)", "obj.convert(source, slots)"),
        HISTORY.replace("in keys:", "in source:"),
        HISTORY.replace("def report(source, n)", "def report(source, n, range)"),
        HISTORY.replace(
            "def blocks(bins, source)",
            "def blocks(bins, source, convert)",
        ),
        format!("from custom import range\n{HISTORY}"),
        format!("{HISTORY}\nconvert = replacement\n"),
        format!("{HISTORY}\ndef convert(s,k): return []\n"),
    ] {
        fs::write(d.join("s.py"), &body).unwrap();
        assert!(!has(&scan(d, "s.py#report"), "ordered_input"), "{body}");
    }
}

const STOCK: &str = r#"def prepare(items):
    keys = sorted(set(items))
    position = {k: n for n,k in enumerate(keys)}
    return keys, [position[k] for k in items]

def lookup(source, requested):
    ids, order = prepare(requested)
    rows = [source[k] for k in ids]
    return [rows[i] for i in order]

def bill(source, entries):
    keys, back = prepare(entries)
    data = lookup(source, keys)
    return [data[j] for j in back]

def separately(source, requested):
    return lookup(source, requested)
"#;

#[test]
fn comparing_results_also_identifies_a_call_between_the_two_consumers() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::write(d.join("i.py"), STOCK).unwrap();
    fs::write(d.join("other.py"), STOCK.replace("prepare", "different")).unwrap();
    let primary = scan(d, "i.py#bill");
    let q = experiment(&primary, "composed_call");
    let proof = q["evidence"].as_array().unwrap();
    assert!(proof.iter().all(|e| e["path"] == "i.py"));
    for line in [7, 12, 13] {
        assert!(proof.iter().any(|e| e["line"] == line), "{proof:?}");
    }
    let follow = q["follow_up"].as_str().unwrap();
    assert!(
        follow.contains("alone") && follow.contains("both"),
        "{follow}"
    );
    for key in [
        "i.py#prepare",
        "i.py#lookup",
        "i.py:7",
        "i.py:11",
        "i.py:12-13",
        "i.py:13",
    ] {
        experiment(&scan(d, key), "composed_call");
    }
    assert!(!has(&scan(d, "i.py:14"), "composed_call"));
    let sample =
        json!({"snapshot":primary["snapshot"],"at":"i.py#lookup","via":"i.py:13","calls":3});
    let measured = observe(d, &sample).unwrap();
    // The measured call replaces the identical static citation.
    let observed = experiment(&measured, "first_unpack");
    assert!(has(&measured, "second_unpack"));
    assert!(
        observed["check"]
            .as_str()
            .unwrap()
            .ends_with(q["check"].as_str().unwrap())
    );
    assert!(has(&measured, "reported_call") && has(&measured, "reported_target"));
    let after = STOCK.replace("return [rows[i] for i in order]", "return rows");
    let replay = invoke(
        d,
        &[
            "what-if",
            "--scan",
            "--stateless",
            "--anchor",
            "i.py#bill",
            "--replace",
            "i.py",
        ],
        &after,
    )
    .unwrap();
    assert_eq!(replay["replay_experiment"]["reason"], "shared_path_changed");
}

#[test]
fn composed_calls_are_withheld_when_the_applicable_binding_changes() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    for body in [
        STOCK.replace("data = lookup(source, keys)", "data = helper(source, keys)"),
        STOCK.replace("data = lookup(source, keys)", "data = other.lookup(source, keys)"),
        STOCK.replace("data = lookup(source, keys)", "data = lookup(keys)"),
        STOCK.replace("data = lookup(source, keys)", "data = lambda: lookup(source, keys)"),
        STOCK.replace("keys, back = prepare(entries)","keys, back, marker = prepare(entries)"),
        STOCK.replace("keys, back = prepare(entries)","keys, back = second(entries)"),
        STOCK.replace("def bill(source, entries)", "def bill(source, entries, lookup)"),
        STOCK.replace("def bill(source, entries)", "def bill(source, entries, prepare)"),
        STOCK.replace("keys, back = prepare(entries)\n    data = lookup(source, keys)","if entries:\n        keys, back = prepare(entries)\n    else:\n        data = lookup(source, entries)"),
        format!("{STOCK}\nlookup = replacement\n"),
        format!("{STOCK}\ndef lookup(a,b): return []\n"),
    ] {
        fs::write(d.join("i.py"),&body).unwrap();
        assert!(!has(&scan(d,"i.py#bill"),"composed_call"),"{body}");
    }
}

#[test]
fn a_local_module_can_supply_the_generated_range_to_another_entry() {
    let t = tempfile::tempdir().unwrap();
    let p = t.path();
    fs::write(p.join("input.py"), HISTORY).unwrap();
    fs::write(
        p.join("reader.py"),
        "from input import report as show\n\ndef current(data):\n    return show(data, len(data))\n",
    )
    .unwrap();
    let r = scan(p, "reader.py#current");
    let q = experiment(&r, "ordered_input");
    for request in [vec!["--path", "reader.py"], vec!["--anchor", "reader.py"]] {
        for metric in ["time", "memory", "throughput"] {
            let mut args = vec!["scan", "--stateless", "--metric", metric];
            args.extend_from_slice(&request);
            let file = invoke(p, &args, "").unwrap();
            assert_eq!(experiment(&file, "ordered_input")["check"], q["check"]);
        }
    }
    for line in [1, 4] {
        assert!(
            q["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["path"] == "reader.py" && e["line"] == line),
            "{q}"
        );
    }
    fs::write(
        p.join("reader.py"),
        "from other import report as show\n\ndef current(data):\n    return show(data,len(data))\n",
    )
    .unwrap();
    assert!(!has(&scan(p, "reader.py"), "ordered_input"));
    assert!(!has(&scan(p, "reader.py#current"), "ordered_input"));
    assert!(!has(&scan(p, "reader.py#show"), "ordered_input"));
}

#[test]
fn a_prepared_copy_never_supplies_a_stale_producer_after_a_rebinding() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let body = STOCK;
    let p = d.join("q.py");
    fs::write(&p, body).unwrap();
    let sample = scan(d, "q.py#bill");
    invoke(d, &["setup"], "").unwrap();
    let live = || invoke(d, &["scan", "--anchor", "q.py#bill"], "").unwrap();
    assert_eq!(
        experiment(&live(), "composed_call"),
        sample["investigation"]
    );
    fs::write(
        &p,
        body.replace("data = lookup(source, keys)", "data = place(source, keys)"),
    )
    .unwrap();
    assert!(!has(&live(), "composed_call"));
    assert_ne!(live()["snapshot"], sample["snapshot"]);
    fs::write(&p, body).unwrap();
    assert_eq!(live()["snapshot"], sample["snapshot"]);
    assert_eq!(live()["investigation"], sample["investigation"]);
}

#[test]
fn a_pair_of_imported_calls_can_also_be_in_series() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let body = r#"import transform as tr
def layer(data, cells):
    keys, remap = tr.prepare(cells, restore=True)
    return data[keys][remap]
def view(data, ids):
    unique, order = tr.prepare(ids, restore=True)
    rows = layer(data, unique)
    return rows[order]
"#;
    fs::write(root.join("plot.py"), body).unwrap();
    let current = scan(root, "plot.py#view");
    let exp = experiment(&current, "composed_call");
    assert!(
        exp["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["line"] == 1)
    );
    for variant in [
        body.replace("ids, restore", "ids, ignore"),
        body.replace("view(data, ids)", "view(data, ids, tr)"),
        body.replace("tr.prepare(ids", "other.prepare(ids"),
        body.replace("tr.prepare(ids", "tr.summarize(ids"),
    ] {
        fs::write(root.join("plot.py"), &variant).unwrap();
        assert!(
            !has(&scan(root, "plot.py#view"), "composed_call"),
            "{variant}"
        );
    }
}

#[test]
fn order_and_composition_also_work_on_compiled_and_typed_clients() {
    let rust = r#"fn apply(data: &[usize], ids: impl IntoIterator<Item=usize>) -> Vec<usize> {
    let mut out = Vec::new();
    for k in ids {
        out.push(data[k]);
    }
    out
}

fn report(source: &[usize], size: usize) -> Vec<usize> {
    apply(source, 0..size)
}
fn ordered(source:&[usize], mut requested: Vec<usize>) -> Vec<usize> {
    requested.sort_unstable();
    apply(source, requested)
}
"#;
    let js = r#"function apply(data, ids) {
    const out=[];
    for (const k of ids) out.push(data[k]);
    return out;
}
function report(source, n) {
    return apply(source, Array.from({length:n}, (_,i)=>i));
}
function ordered(source, wanted) {
    wanted.sort((a,b) => a-b);
    return apply(source, wanted);
}
"#;
    let ts = js.replace("apply(data, ids)", "apply(data: number[], ids: number[])");
    let paired_rust = r#"fn transform(k: i32)->(i32,i32) { (k / 2, k % 2) }
fn read(x: i32)->i32 {
    let (key, column) = transform(x);
    key + column
}
fn first(x: i32)->i32 {
    let (key, column) = transform(x);
    let value = read(key);
    value + column
}
"#;
    let paired_js = r#"function transform(x) { return [x,x]; }
function read(x) {
    const [outer,inner] = transform(x);
    return outer + inner;
}
function first(x) {
    const [code,id] = transform(x);
    const v = read(code);
    return v + id;
}
"#;
    for (ext, ordered, pair) in [
        ("rs", rust, paired_rust),
        ("js", js, paired_js),
        ("ts", ts.as_str(), paired_js),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path();
        let filename = format!("source.{ext}");
        fs::write(folder.join(&filename), ordered).unwrap();
        experiment(&scan(folder, &format!("{filename}#apply")), "ordered_input");
        fs::write(folder.join(&filename), pair).unwrap();
        experiment(&scan(folder, &format!("{filename}#first")), "composed_call");
        fs::write(
            folder.join(&filename),
            pair.replace("read(code)", "other(code)")
                .replace("read(key)", "other(key)"),
        )
        .unwrap();
        assert!(!has(
            &scan(folder, &format!("{filename}#first")),
            "composed_call"
        ));
    }
}

#[test]
fn repeated_producers_respect_the_selected_site_and_a_direct_argument() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let body = "def parts(request):\n    return request, request\ndef other(request):\n    return request, request\ndef receive(codes):\n    m, n = other(codes)\n    a, b = parts(codes)\n    return a\ndef wrap(ids):\n    p, q = other(ids)\n    first, second = parts(ids)\n    value = receive(second)\n    return value\n";
    fs::write(p.join("unit.py"), body).unwrap();
    let q = experiment(&scan(p, "unit.py#wrap"), "composed_call");
    assert!(q["check"].as_str().unwrap().contains("parts"), "{q}");
    assert!(q["check"].as_str().unwrap().contains("result 2"), "{q}");
    let other = experiment(&scan(p, "unit.py:10"), "composed_call");
    assert!(
        other["check"].as_str().unwrap().contains("other"),
        "{other}"
    );
    assert!(
        !other["check"].as_str().unwrap().contains("result 2"),
        "{other}"
    );
    for replace in [
        "second = change()\n    value = receive(second)",
        "value = receive(change(second))",
        "temp = elsewhere(second); value = receive(ids)",
    ] {
        fs::write(
            p.join("unit.py"),
            body.replace("value = receive(second)", replace),
        )
        .unwrap();
        let r = scan(p, "unit.py#parts");
        assert!(
            !r["investigation"]["check"]
                .as_str()
                .unwrap_or("")
                .contains("result 2"),
            "{r}"
        );
    }
}

#[test]
fn incompatible_local_suppliers_and_competing_bindings_do_not_make_a_pair() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for body in [
        STOCK.replace("def prepare(items):", "def prepare(items, required):"),
        STOCK.replace("def prepare(items):", "def prepare():"),
        STOCK
            .replace("prepare(requested)", "prepare(*requested)")
            .replace("prepare(entries)", "prepare(*entries)"),
        STOCK.replace(
            "def lookup(source, requested):",
            "def lookup(source, requested, *more):",
        ),
        STOCK.replace("keys, back = ", "keys, *back = "),
    ] {
        fs::write(p.join("unit.py"), &body).unwrap();
        assert!(!has(&scan(p, "unit.py#bill"), "composed_call"), "{body}");
    }
}

#[test]
fn an_explicit_shared_keyword_is_a_better_witness_than_arity_alone() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let text = "import tools as t\ndef receive(e):\n    a, b = t.bounds(e)\n    c, d = t.identities(e, return_map=True)\n    return d\ndef feed(e):\n    h, k = t.bounds(e)\n    v, w = t.identities(e, return_map=True)\n    return receive(transform(v))\n";
    fs::write(p.join("custom.py"), text).unwrap();
    let q = experiment(&scan(p, "custom.py#feed"), "composed_call");
    assert!(q["check"].as_str().unwrap().contains("identities"), "{q}");
    let explicit = experiment(&scan(p, "custom.py:7"), "composed_call");
    assert!(
        explicit["check"].as_str().unwrap().contains("bounds"),
        "{explicit}"
    );
}
