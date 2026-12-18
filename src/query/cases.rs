//! Small adversarial examples. Nothing in a fixture is read from the test process.
use super::*;
use crate::snapshot::fixture;

fn ask(files: &[(&str, &str)], q: &str) -> Vec<Finding> {
    let s = fixture(files);
    discover(&s, &Task::new(q, None), 2, &mut s.coverage.clone())
}

#[test]
fn explicit_rust_module_qualifier_supports_a_shared_target() {
    let hits = ask(
        &[
            ("src/clock.rs", "pub fn offset(zone: &str, utc: bool) {}"),
            (
                "src/main.rs",
                "mod clock;\nfn display(zone: &str) { clock::offset(zone, true); }\nfn archive(zone: &str) { clock::offset(zone, false); }",
            ),
        ],
        "Improve display",
    );
    assert_eq!(hits[0].kind, "reuse");
    assert!(hits[0].objection.contains("false"));
}

#[test]
fn private_fixture_helpers_do_not_become_production_alternatives() {
    let hits = ask(
        &[
            (
                "lib.rs",
                "pub fn transform() {}\npub fn upload() { transform(); }",
            ),
            ("tests/retry.rs", "fn prepare_fixture() { transform(); }"),
        ],
        "Improve upload",
    );
    assert_eq!(hits[0].kind, "lookup");
    assert!(hits[0].evidence.iter().all(|e| e.path == "lib.rs"));
}

#[test]
fn conditional_compilation_keeps_rust_test_helpers_out_of_alternatives() {
    let hits = ask(
        &[(
            "src/data.rs",
            "pub fn align() {}\npub fn on_load() { align(); }\n#[cfg(test)]\nfn fixture() { align(); }",
        )],
        "improve on_load",
    );
    assert!(!hits.iter().any(|f| f.kind == "reuse"));
}

#[test]
fn rust_module_declaration_marks_the_whole_fixture_file() {
    let hits = ask(
        &[
            (
                "src/cart.rs",
                "#[cfg(test)]\nmod examples;\npub fn charge() {}\npub fn checkout() { charge(); }",
            ),
            ("src/cart/examples.rs", "fn make_fixture() { charge(); }"),
            (
                "src/other/examples.rs",
                "fn compare() { something_else(); }",
            ),
        ],
        "improve checkout",
    );
    assert_eq!(hits[0].kind, "lookup");
    assert!(hits[0].evidence.iter().all(|e| e.path == "src/cart.rs"));
}

#[test]
fn opposing_branches_are_a_contrast_not_repeated_work_in_each_language() {
    for (path, source) in [
        (
            "catalog.py",
            "def scan_tree(folder): return list(folder)\ndef open_catalog(root, other):\n    if root:\n        return scan_tree(root)\n    else:\n        return scan_tree(root)\n",
        ),
        (
            "catalog.rs",
            "fn scan_tree(root:i32)->i32{root}\nfn open_catalog(root:i32)->i32 {\n if root>0 {\n scan_tree(root)\n } else {\n scan_tree(root)\n }\n}",
        ),
        (
            "catalog.js",
            "function scan_tree(root){return root}\nfunction open_catalog(root){\n if(root){\n return scan_tree(root);\n }else{\n return scan_tree(root);\n }\n}",
        ),
        (
            "catalog.ts",
            "function scan_tree(x:number){return x}\nfunction open_catalog(root:number){\n return root ?\n scan_tree(root) :\n scan_tree(root);\n}",
        ),
    ] {
        let hits = ask(&[(path, source)], "Optimize open_catalog");
        assert_eq!(hits[0].kind, "contrast", "{path} {hits:?}");
        assert!(hits[0].evidence.iter().any(|e| e.role == "condition"));
        assert_eq!(
            hits[0]
                .evidence
                .iter()
                .filter(|e| e.role == "alternative_call")
                .count(),
            2
        );
        assert!(hits[0].check.contains("scan_tree"));
    }
}

#[test]
fn calls_in_the_same_arm_can_repeat_but_split_match_arms_do_not_prove_repetition() {
    let same = "def normalize(x): return x\ndef persist(x):\n    if x:\n        first=normalize(x)\n        return normalize(x)\n";
    assert_eq!(ask(&[("a.py", same)], "fix persist")[0].kind, "repeat");
    let mat = "fn render(x:i32)->i32{x}\nfn route(x:i32)->i32 {\n match x {\n 0=>render(x),\n _=>render(x)\n }\n}";
    assert!(
        ask(&[("a.rs", mat)], "optimize route")
            .iter()
            .all(|hit| hit.kind != "repeat")
    );
    let closure = "function render(x){return x}\nfunction route(x){\n const f = () => render(x);\n return render(x);\n}";
    assert!(
        ask(&[("a.js", closure)], "optimize route")
            .iter()
            .all(|hit| hit.kind != "repeat")
    );
}

#[test]
fn missing_identifiers_never_decompose_into_loose_neighbors() {
    let files = [
        (
            "src/records/storage.py",
            "def storage_record(path): return helper(path)\ndef read(path): return helper(path)\ndef compare(path): return helper(path)\ndef helper(path): return path",
        ),
        ("tests/work.py", "def test_entry(): pass"),
    ];
    for task in [
        "Speed up record_storage_missing",
        "Optimize MissingStorageRoute",
        "where is missing_route?",
    ] {
        assert!(ask(&files, task).is_empty(), "{task}");
    }
}

#[test]
fn a_real_target_outweighs_a_readme_mention_or_benchmark() {
    let files = [
        ("README.md", "The package offers build_index."),
        (
            "src/engine.py",
            "def fetch(scope): return list(scope)\ndef build_index(keys): return fetch(keys)",
        ),
        (
            "benches/work.py",
            "def fetch(scope): return 0\ndef build_index(scope): return fetch(scope)",
        ),
    ];
    let results = ask(&files, "Speed up build_index");
    assert_eq!(results[0].kind, "probe");
    assert!(
        results
            .iter()
            .flat_map(|r| &r.evidence)
            .all(|e| e.path == "src/engine.py")
    );
}

#[test]
fn navigation_prefers_the_public_entry_but_keeps_the_ambiguous_definition() {
    let files = [
        ("src/impl/other.rs", "pub fn persist(source:&str) {}"),
        ("src/mod.rs", "pub fn persist(source:&str) {}"),
    ];
    let lead = &ask(&files, "where is persist?")[0];
    assert_eq!(lead.evidence[0].path, "src/mod.rs");
    assert_eq!(lead.evidence[1].path, "src/impl/other.rs");
    assert_eq!(lead.evidence[1].role, "ambiguous_definition");
}

#[test]
fn distinct_calls_in_inline_control_paths_do_not_get_counted_as_repetition() {
    let files = [(
        "lib.rs",
        "fn helper(x:u8)->u8{x}\nfn choose(x:u8)->u8{if x>0 {helper(x)} else {helper(x)}}",
    )];
    assert_eq!(ask(&files, "Optimize choose")[0].kind, "contrast");
}

#[test]
fn repeated_spelling_after_an_assignment_does_not_support_skipping_work() {
    for (path, source) in [
        (
            "a.py",
            "def scan(x): return list(x)\ndef render(x,other):\n    old=scan(x)\n    x=other\n    return scan(x)\n",
        ),
        (
            "a.js",
            "function scan(x){return x}\nfunction render(x){\n scan(x);\n x++;\n return scan(x);\n}",
        ),
        (
            "a.ts",
            "function scan(x:number){return x}\nfunction render(x:number){\n scan(x);\n x += 4;\n return scan(x);\n}",
        ),
        (
            "a.rs",
            "fn scan(x:i32)->i32{x}\nfn render(x:i32){\n scan(x);\n let x=2;\n scan(x);\n}",
        ),
        (
            "b.py",
            "def scan(x): return list(x)\ndef next_stage(path):\n    path=external()\n    return scan(path)\ndef render(x):\n    scan(x)\n    return next_stage(x)",
        ),
    ] {
        let hits = ask(&[(path, source)], "Optimize render");
        assert!(!hits.iter().any(|f| f.kind == "repeat"), "{path} {hits:?}");
    }
}

#[test]
fn conflicting_explicit_imports_prevent_a_cross_module_reuse_claim() {
    for (a, b, d) in [
        (
            (
                "panel.py",
                "from pdf import prepare\ndef show_report(data): return prepare(data)",
            ),
            (
                "list.py",
                "from external import prepare\ndef show_list(data): return prepare(data)",
            ),
            ("pdf.py", "def prepare(data): return data"),
        ),
        (
            (
                "panel.ts",
                "import { prepare } from './pdf';\nfunction show_report(data:string){return prepare(data);}",
            ),
            (
                "list.ts",
                "import { prepare } from './external';\nfunction show_list(data:string){return prepare(data);}",
            ),
            (
                "pdf.ts",
                "export function prepare(data:string){return data;}",
            ),
        ),
        (
            (
                "panel.rs",
                "use crate::pdf::prepare;\nfn show_report(data:u8){prepare(data);}",
            ),
            (
                "list.rs",
                "use other::prepare;\nfn show_list(data:u8){prepare(data);}",
            ),
            ("pdf.rs", "pub fn prepare(data:u8){}"),
        ),
    ] {
        let hits = ask(&[a, b, d], "Simplify show_report");
        assert!(hits.iter().all(|f| f.kind != "reuse"), "{a:?} {hits:?}");
    }
}

#[test]
fn source_strings_and_trailing_comments_stay_out_of_compact_advice() {
    let hits = ask(
        &[(
            "lib.py",
            "def submit(record, scope): return record\ndef preview(record, tag):\n    if tag == 'CANARY_PRIVATE': # not advice\n        return submit(record, 'CANARY_ONLY')\ndef publish(record):\n    return submit(record, 'CANARY_HIDDEN')\n",
        )],
        "review preview",
    );
    assert_eq!(hits[0].kind, "reuse");
    assert!(!serde_json::to_string(&hits).unwrap().contains("CANARY"));
}

#[test]
fn explicit_span_locates_source_without_broadening_to_nearby_matches() {
    let s = fixture(&[
        ("src/engine.onyx", "first\nsecond\nthird\n"),
        ("src/other.py", "def unrelated(): pass"),
    ]);
    for at in ["src/engine.onyx:2-3", r".\src\engine.onyx:2-3"] {
        let mut coverage = s.coverage.clone();
        let hits = discover(&s, &Task::new("review", Some(at)), 2, &mut coverage);
        assert_eq!(hits.len(), 1);
        let e = &hits[0].evidence[0];
        assert_eq!((e.line, e.end_line), (2, Some(3)));
        assert_eq!(e.basis, "text");
        assert_eq!(e.path, "src/engine.onyx");
    }
    let mut coverage = s.coverage.clone();
    let hits = discover(
        &s,
        &Task::new("review", Some("src/engine.onyx:9")),
        2,
        &mut coverage,
    );
    assert!(hits.is_empty());
    assert!(coverage.reasons.iter().any(|r| r == "span outside source"));
}

#[test]
fn name_neighbors_lose_to_a_production_lookup_and_inflected_terms() {
    let hits = ask(
        &[
            ("src/task.rs", "pub fn publish() {}"),
            ("tests/mock.rs", "fn index() {}"),
        ],
        "Where is the project index published?",
    );
    assert_eq!(hits[0].evidence[0].symbol, "publish");
}

#[test]
fn two_declarations_for_the_same_bare_call_block_reuse() {
    let hits = ask(
        &[
            (
                "app.py",
                "def send_order():\n    dispatch()\ndef send_cart():\n    dispatch()",
            ),
            ("a.py", "def dispatch(): pass"),
            ("b.py", "def dispatch(): pass"),
        ],
        "refactor send_order",
    );
    assert!(hits.iter().all(|f| f.kind != "reuse"));
    let hits = ask(
        &[
            ("a.py", "def dispatch(): pass"),
            ("b.py", "def dispatch(): pass"),
        ],
        "where is dispatch?",
    );
    assert!(
        hits[0]
            .evidence
            .iter()
            .any(|e| e.role == "ambiguous_definition")
    );
}

#[test]
fn diagnostic_has_a_producer_and_discloses_a_second_emitter() {
    let hits = ask(
        &[(
            "io.py",
            "def allocate():\n    raise ValueError('invalid pool size')\ndef resize():\n    raise ValueError('invalid pool size')\ndef launch():\n    allocate()",
        )],
        "why do I see invalid pool size?",
    );
    let d = &hits[0];
    assert_eq!(d.kind, "diagnostic");
    assert!(
        d.evidence
            .iter()
            .any(|e| e.role == "other_literal" && e.line == 4)
    );
    assert!(
        d.evidence
            .iter()
            .any(|e| e.role == "possible_caller" && e.line == 6)
    );
    assert!(!d.evidence.iter().any(|e| e.role == "nearby_condition"));
}

#[test]
fn bare_method_receivers_cannot_prove_the_same_path() {
    let hits = ask(
        &[(
            "entry.py",
            "def fetch(): pass\ndef cold(store): store.fetch()\ndef warm(store): store.fetch()",
        )],
        "improve cold",
    );
    assert!(!hits.iter().any(|f| f.kind == "reuse"));
}

#[test]
fn no_simple_substring_path_match() {
    let hits = ask(&[("list.rs", "fn separator(){}")], "Review shortlist.rs");
    assert!(hits.is_empty());
}
