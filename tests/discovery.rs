//! Ordinary tasks across the public CLI. These tests never invoke a model.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

const PROMPT: &str = "The gallery takes too long to open";
const SOURCE: &str = "def scan_tree(path): return list(path)\n\
def open_catalog(path, other):\n    first = scan_tree(path)\n    return first, scan_tree(path)\n";
const TEST: &str = "from catalog import open_catalog\n\
def test_gallery_opens():\n    assert open_catalog('red', 'blue')\n";
const DECOY: &str = "def read_blob(key): return key\n\
def open(key):\n    first = read_blob(key)\n    return first, read_blob(key)\n";
const DELEGATED: &str = "def read_headers(key): return list(key)\n\
def assemble_index(key):\n    values = read_headers(key)\n    return values, read_headers(key)\n\
def visit_folder(key):\n    return assemble_index(key)\n\
def show_library(key):\n    return visit_folder(key)\n";

fn invoke(root: &Path, args: &[&str], input: &[u8]) -> Vec<u8> {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .current_dir(root)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(
        out.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}

fn run(root: &Path, args: &[&str]) -> Value {
    let mut args = args.to_vec();
    args.push("--json");
    serde_json::from_slice(&invoke(root, &args, &[])).unwrap()
}

fn ask(root: &Path, task: &str) -> Value {
    run(root, &["ask", task, "--limit", "1"])
}

fn assert_role(hit: &Value, role: &str, path: &str, line: u32) {
    assert!(
        hit["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == role && e["path"] == path && e["line"] == line),
        "missing {role} at {path}:{line}: {hit}"
    );
}

#[test]
fn a_common_action_word_cannot_steer_an_unrelated_task() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(p.join("blobs.py"), DECOY).unwrap();
    fs::write(p.join("catalog.py"), SOURCE).unwrap();
    let miss = ask(p, PROMPT);
    assert_eq!(miss["status"], "no_match", "{miss}");
    for task in [
        "Optimize open",
        "Review open()",
        "Inspect \u{60}open\u{60} when the gallery is slow",
    ] {
        let report = ask(p, task);
        assert_eq!(report["findings"][0]["kind"], "repeat", "{task}: {report}");
        assert_role(&report["findings"][0], "first_call", "blobs.py", 3);
    }
    let scoped = run(p, &["ask", PROMPT, "--anchor", "open_catalog"]);
    assert_role(&scoped["findings"][0], "first_call", "catalog.py", 3);
    assert!(!p.join(".weave").exists());
}

#[test]
fn only_a_live_unambiguous_test_call_can_bridge_product_words_to_code() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(p.join("blobs.py"), DECOY).unwrap();
    fs::write(p.join("catalog.py"), SOURCE).unwrap();
    fs::write(p.join("test_gallery.py"), TEST).unwrap();
    let first = ask(p, PROMPT);
    let f = &first["findings"][0];
    assert_eq!(f["kind"], "repeat", "{first}");
    assert_eq!(f["standing"], "hypothesis");
    assert_role(f, "test_call", "test_gallery.py", 3);
    assert_role(f, "first_call", "catalog.py", 3);
    assert_role(f, "second_call", "catalog.py", 4);
    assert!(!f.to_string().contains("blobs.py"));
    assert!(!f.to_string().contains("'blue'"));
    assert!(!p.join(".weave").exists());
    run(p, &["setup"]);
    let warm = ask(p, PROMPT);
    assert_eq!(warm["findings"], first["findings"]);
    for query in ["Where is open_catalog?", "Where is the gallery opened?"] {
        let nav = ask(p, query);
        assert!(
            nav["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["kind"] == "lookup")
        );
    }
    for args in [
        vec!["ask", PROMPT, "--anchor", "missing_thing"],
        vec!["ask", "Optimize missing_thing while the gallery opens"],
    ] {
        assert!(run(p, &args)["findings"].as_array().unwrap().is_empty());
    }
    // Keep the words, same operation and a valid test shape. Remove the actual link.
    for stale in [
        TEST.replace("from catalog", "from third_party"),
        TEST.replace("from catalog", "from third_party.catalog"),
        TEST.replace("import open_catalog", "import other as open_catalog"),
        TEST.replace("from catalog", "def helper():\n    from catalog"),
        TEST.replace(
            "def test_gallery",
            "def open_catalog(*args): return True\ndef test_gallery",
        ),
        TEST.replace(
            "def test_gallery",
            "open_catalog = fixture\ndef test_gallery",
        ),
        TEST.replace("test_gallery_opens()", "test_gallery_opens(open_catalog)"),
        TEST.replace("assert open_catalog", "assert True; open_catalog"),
        TEST.replace("assert open_catalog", "assert True, open_catalog"),
        TEST.replace("assert open_catalog", "assert remote.open_catalog"),
        TEST.replace(
            "assert open_catalog('red', 'blue')",
            "assert True  # open_catalog('red', 'blue')",
        ),
        TEST.replace(
            "assert open_catalog('red', 'blue')",
            "open_catalog('red', 'blue')\n    assert True",
        ),
        TEST.replace("test_gallery_opens", "test_list_closed"),
    ] {
        fs::write(p.join("test_gallery.py"), &stale).unwrap();
        let result = ask(p, PROMPT);
        assert!(
            result["findings"].as_array().unwrap().is_empty(),
            "{stale} -> {result}"
        );
    }
    fs::write(p.join("test_gallery.py"), TEST).unwrap();
    fs::write(
        p.join("test_second.py"),
        "from catalog import read_cards\ndef test_gallery_opens():\n    assert read_cards(3)\n",
    )
    .unwrap();
    fs::write(
        p.join("catalog.py"),
        format!("{SOURCE}\ndef read_cards(x): return x\n"),
    )
    .unwrap();
    let disputed = ask(p, PROMPT);
    assert!(
        disputed["findings"].as_array().unwrap().is_empty(),
        "{disputed}"
    );
    fs::write(p.join(".weaveignore"), "test_second.py\n").unwrap();
    assert_role(
        &ask(p, PROMPT)["findings"][0],
        "test_call",
        "test_gallery.py",
        3,
    );
    fs::write(p.join(".weaveignore"), "test_*.py\n").unwrap();
    assert!(ask(p, PROMPT)["findings"].as_array().unwrap().is_empty());
}

#[test]
fn a_string_cannot_repair_an_unrelated_import_along_a_route() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("catalog.py"), SOURCE).unwrap();
    let source = "from other.catalog import open_catalog\nNOTE = \"\"\"\nfrom catalog import open_catalog\n\"\"\"\ndef launch_library(key): return open_catalog(key, key)\n";
    fs::write(root.join("app.py"), source).unwrap();
    let report = ask(root, "Review launch_library");
    assert!(!report.to_string().contains("via_call"), "{report}");
    fs::write(
        root.join("app.py"),
        source.replace("other.catalog", "catalog"),
    )
    .unwrap();
    let recovered = ask(root, "Review launch_library");
    assert_role(&recovered["findings"][0], "via_call", "app.py", 5);
}

#[test]
fn a_tool_supplied_source_wins_over_task_words_and_missing_names_never_widen() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::create_dir(p.join("src")).unwrap();
    fs::write(p.join("src/catalog.py"), format!("{DECOY}\n{SOURCE}")).unwrap();
    fs::write(p.join("test_gallery.py"), TEST).unwrap();
    let ask_at = |anchor: &str| {
        run(
            p,
            &["ask", "Optimize open()", "--anchor", anchor, "--limit", "1"],
        )
    };
    for reference in [
        "src/catalog.py#open_catalog",
        "src/catalog.py:open_catalog",
        r".\src\catalog.py#open_catalog",
        "src/catalog.py:8:12",
        "src/catalog.py:8-9",
        "src/catalog.py#L8-L9",
    ] {
        let answer = ask_at(reference);
        let f = &answer["findings"][0];
        assert_eq!(f["kind"], "repeat", "{reference} {answer}");
        assert_role(f, "first_call", "src/catalog.py", 8);
        assert_role(f, "second_call", "src/catalog.py", 9);
        assert!(!f.to_string().contains("read_blob"));
    }
    for missing in [
        "src/catalog.py#absent",
        "src/catalog.py:absent",
        "src/catalog.py#Open_Catalog",
        "src/catalog.py:8-2",
        "src/catalog.py:bogus:12",
        "src/catalog.py#",
        "src/missing.py#open_catalog",
    ] {
        let answer = ask_at(missing);
        assert!(
            answer["findings"].as_array().unwrap().is_empty(),
            "{missing} {answer}"
        );
    }
    let no_prompt = run(
        p,
        &[
            "ask",
            "--anchor",
            "src/catalog.py#open_catalog",
            "--stateless",
        ],
    );
    assert_role(&no_prompt["findings"][0], "first_call", "src/catalog.py", 8);
    assert!(!p.join(".weave").exists());
    let nav = run(
        p,
        &[
            "ask",
            "Where is open()?",
            "--anchor",
            "src/catalog.py#open_catalog",
        ],
    );
    assert_eq!(nav["findings"][0]["kind"], "lookup");
    assert_role(&nav["findings"][0], "definition", "src/catalog.py", 7);
    run(p, &["setup"]);
    run(
        p,
        &[
            "remember",
            "unrelated price",
            "--at",
            "src/catalog.py:open",
            "--check",
            "compare blobs",
        ],
    );
    let warm = ask_at("src/catalog.py#open_catalog");
    assert_role(&warm["findings"][0], "first_call", "src/catalog.py", 8);
    run(
        p,
        &[
            "remember",
            "active inventory",
            "--at",
            "src/catalog.py:open_catalog",
            "--check",
            "compare catalog",
        ],
    );
    assert_eq!(
        ask_at("src/catalog.py#open_catalog")["findings"][0]["kind"],
        "record"
    );
    assert!(
        ask_at("src/catalog.py:missing")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn source_anchors_keep_text_only_languages_in_the_selected_file() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(p.join("sink.cpp"), "// other\nvoid renderScene() {}\n").unwrap();
    fs::write(p.join("sibling.cpp"), "void renderScene() {}\n").unwrap();
    let out = run(p, &["ask", "--anchor", "sink.cpp#renderScene"]);
    assert_eq!(out["status"], "partial");
    let hit = &out["findings"][0];
    assert_eq!(hit["kind"], "text", "{out}");
    assert_role(hit, "occurrence", "sink.cpp", 2);
    assert_eq!(hit["evidence"][0]["basis"], "text");
    assert!(!hit.to_string().contains("sibling"));
    assert!(
        run(p, &["ask", "--anchor", "sink.cpp#renderSceneOld"])["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn identical_method_names_are_scoped_to_the_named_owner() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    for (file, source, lines) in [
        (
            "models.py",
            "class One:\n    def compare(self): return 1\nclass Two:\n    def compare(self): return 2\n",
            [2, 4],
        ),
        (
            "models.ts",
            "class One {\n compare(){return 1;}\n}\nclass Two {\n compare(){return 2;}\n}\n",
            [2, 5],
        ),
        (
            "models.rs",
            "struct One;struct Two;\nimpl One {fn compare(&self){}}\nimpl Two {fn compare(&self){}}\n",
            [2, 3],
        ),
    ] {
        fs::write(p.join(file), source).unwrap();
        for (index, owner) in ["One", "Two"].iter().enumerate() {
            let selector = format!("{file}#{owner}::compare");
            let report = run(p, &["ask", "--anchor", &selector]);
            assert_role(&report["findings"][0], "definition", file, lines[index]);
        }
        for key in ["compare", "Three::compare"] {
            let report = run(p, &["ask", "--anchor", &format!("{file}#{key}")]);
            assert!(
                report["findings"].as_array().unwrap().is_empty(),
                "{report}"
            );
        }
    }
}

#[test]
fn actual_assertion_inputs_survive_multiline_calls_and_old_cache_generations() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("catalog.py"), SOURCE).unwrap();
    fs::write(
        p.join("test_gallery.py"),
        TEST.replace(
            "assert open_catalog('red', 'blue')",
            "assert (\n        open_catalog('red', 'blue')\n    )",
        ),
    )
    .unwrap();
    run(p, &["setup"]);
    let graph = p.join(".weave/graph.v1");
    let mut cache = fs::read(&graph).unwrap();
    cache[..4].copy_from_slice(&5u32.to_le_bytes());
    fs::write(&graph, cache).unwrap();
    let answer = ask(p, PROMPT);
    assert_role(&answer["findings"][0], "test_call", "test_gallery.py", 4);
    assert_eq!(
        answer["findings"],
        run(p, &["ask", PROMPT, "--stateless"])["findings"]
    );
    let current = fs::read(graph).unwrap();
    assert!(u32::from_le_bytes(current[..4].try_into().unwrap()) > 5);
}

#[test]
fn a_typescript_expectation_can_ground_a_nonperformance_task() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let source = "function normalize(row:string) { return row; }\nexport function assembleReceipt(row:string) {\n  const value=normalize(row);\n  return [value,normalize(row)];\n}\n";
    let test = "import {assembleReceipt} from './payments';\ntest('invoice totals', () => {expect(assembleReceipt('A')).toEqual('ok');});\n";
    fs::write(p.join("payments.ts"), source).unwrap();
    fs::write(p.join("totals.test.ts"), test).unwrap();
    let report = ask(p, "Review the invoice totals");
    assert_eq!(report["findings"][0]["kind"], "repeat", "{report}");
    assert_role(&report["findings"][0], "test_call", "totals.test.ts", 2);
    for bad in [
        test.replace("./payments", "./unrelated/payments"),
        test.replace("{assembleReceipt}", "{remote as assembleReceipt}"),
        test.replace("() =>", "(assembleReceipt) =>"),
        test.replace(
            "expect(assembleReceipt('A')).toEqual('ok')",
            "expect(true).toEqual(true);assembleReceipt('A')",
        ),
    ] {
        fs::write(p.join("totals.test.ts"), &bad).unwrap();
        let answer = ask(p, "Review the invoice totals");
        assert!(
            answer["findings"].as_array().unwrap().is_empty(),
            "{bad} {answer}"
        );
    }
}

#[test]
fn a_failing_test_or_its_selected_assertion_can_identify_the_production_path() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(p.join("catalog.py"), SOURCE).unwrap();
    fs::write(p.join("test_gallery.py"), TEST).unwrap();
    for args in [
        vec!["ask", "Fix test_gallery_opens"],
        vec![
            "ask",
            "Investigate failing test",
            "--anchor",
            "test_gallery_opens",
        ],
        vec![
            "ask",
            "Investigate failing test",
            "--anchor",
            "test_gallery.py:3",
        ],
    ] {
        let report = run(p, &args);
        let hit = &report["findings"][0];
        assert_eq!(hit["kind"], "repeat", "{report}");
        assert_role(hit, "test_call", "test_gallery.py", 3);
        assert_role(hit, "first_call", "catalog.py", 3);
        assert!(!hit["check"].as_str().unwrap().is_empty());
    }
    let nav = ask(p, "Where is test_gallery_opens?");
    assert_eq!(nav["findings"][0]["kind"], "lookup", "{nav}");
    let wrong_line = run(
        p,
        &[
            "ask",
            "Investigate failing test",
            "--anchor",
            "test_gallery.py:2",
        ],
    );
    assert_eq!(wrong_line["findings"][0]["kind"], "file", "{wrong_line}");
}

#[test]
fn the_user_facing_path_and_operation_together_outweigh_a_bare_verb() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("storage.py"), DECOY).unwrap();
    let source = "def read_rows(path): return list(path)\ndef open_catalog(path):\n    return read_rows(path)\n";
    fs::write(root.join("gallery.py"), source).unwrap();
    let report = ask(root, PROMPT);
    let f = &report["findings"][0];
    assert_eq!(f["kind"], "probe", "{report}");
    assert_role(f, "materialization", "gallery.py", 1);
    assert_role(f, "target", "gallery.py", 2);
    fs::rename(root.join("gallery.py"), root.join("catalog.py")).unwrap();
    assert!(ask(root, PROMPT)["findings"].as_array().unwrap().is_empty());
}

#[test]
fn delegated_work_retains_the_entry_and_both_calls_across_a_proposal() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(p.join("shelf.py"), DELEGATED).unwrap();
    for task in [
        "Optimize show_library",
        "Optimize show_library. Find 5000x gains.",
        "Review show_library",
    ] {
        let report = ask(p, task);
        let lead = &report["findings"][0];
        assert_eq!(lead["kind"], "repeat", "{report}");
        assert_role(lead, "first_call", "shelf.py", 3);
        assert_role(lead, "second_call", "shelf.py", 4);
        assert_role(lead, "via_call", "shelf.py", 8);
        assert_role(lead, "via_call", "shelf.py", 6);
        assert!(lead["evidence"].as_array().unwrap().len() <= 8);
        assert!(lead["summary"].as_str().unwrap().contains("show_library"));
        assert!(!lead["objection"].as_str().unwrap().is_empty());
    }
    let lookup = ask(p, "Where is show_library?");
    assert_eq!(lookup["findings"][0]["kind"], "lookup");
    assert_eq!(
        lookup["findings"][0]["evidence"].as_array().unwrap().len(),
        1
    );
    run(p, &["setup"]);
    let change = DELEGATED.replace("return values, read_headers(key)", "return values, values");
    let args = [
        "what-if",
        "Optimize show_library",
        "--replace",
        "shelf.py",
        "--json",
    ];
    let preview: Value = serde_json::from_slice(&invoke(p, &args, change.as_bytes())).unwrap();
    assert_eq!(preview["before"]["findings"][0]["kind"], "repeat");
    assert!(
        preview["after"]["findings"]
            .as_array()
            .unwrap()
            .iter()
            .all(|f| f["kind"] != "repeat")
    );
    assert_eq!(fs::read_to_string(p.join("shelf.py")).unwrap(), DELEGATED);
    assert_eq!(
        ask(p, "Optimize show_library")["findings"][0],
        preview["before"]["findings"][0]
    );
}

#[test]
fn a_range_can_point_to_one_real_operation_without_borrowing_its_neighbor() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(
        p.join("catalog.py"),
        format!("{SOURCE}\ndef unrelated(path): return path\n"),
    )
    .unwrap();
    let scoped = run(
        p,
        &[
            "ask",
            "Investigate catalog latency",
            "--anchor",
            "catalog.py:3-4",
            "--limit",
            "1",
        ],
    );
    let hit = &scoped["findings"][0];
    assert_eq!(hit["kind"], "repeat", "{scoped}");
    assert_role(hit, "span", "catalog.py", 3);
    assert_role(hit, "second_call", "catalog.py", 4);
    for (query, anchor) in [
        ("where is this?", "catalog.py:3-4"),
        ("Investigate latency", "catalog.py:6"),
        ("Investigate latency", "catalog.py:4-6"),
    ] {
        let result = run(p, &["ask", query, "--anchor", anchor]);
        assert_eq!(result["findings"][0]["kind"], "file", "{result}");
    }
}
