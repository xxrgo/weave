//! Exercise the executable with no language service, toolchain, or host on PATH.
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};
use tempfile::tempdir;

fn run(dir: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_weave"))
        .args(args)
        .arg("--json")
        .env("PATH", "")
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

fn scan(p: &Path, at: &str) -> Value {
    run(p, &["scan", "--stateless", "--anchor", at])
}

fn has(r: &Value, role: &str, path: &str) -> bool {
    r["findings"].as_array().unwrap().iter().any(|f| {
        f["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == role && e["path"] == path)
    })
}

fn follows(r: &Value, anchor: &str) -> bool {
    r["follow"]
        .as_array()
        .is_some_and(|a| a.iter().any(|f| f["anchor"] == anchor))
}

const ORDER: &str = "export function choose(xs) { return xs.sort()[0]; }\n";
const HEAD: &str = "export function choose(xs) { return xs[0]; }\n";

#[test]
fn a_default_import_can_be_renamed_but_does_not_export_the_local_spelling() {
    let d = tempdir().unwrap();
    let p = d.path();
    let main =
        "import render from './rank.mjs';\nexport function show(rows) {return render(rows);}\n";
    let facade = "import { choose as render } from './facade.mjs';\nexport function show(rows) {return render(rows);}\n";
    fs::write(
        p.join("facade.mjs"),
        "export { default as choose } from './rank.mjs';\n",
    )
    .unwrap();
    fs::write(p.join("decoy.mjs"), ORDER).unwrap();
    let at = "screen.mjs#show";
    for src in [
        "export default function choose(items) { return items.sort()[0]; }",
        "function choose(items) { return items.sort()[0]; }\nexport default choose;",
        "function choose(items) { return items.sort()[0]; }\nexport { choose as default };",
    ] {
        fs::write(p.join("rank.mjs"), src).unwrap();
        for caller in [main, facade] {
            fs::write(p.join("screen.mjs"), caller).unwrap();
            let r = scan(p, at);
            assert!(
                has(&r, "ordering", "rank.mjs") && follows(&r, "rank.mjs#choose"),
                "{src} {r}"
            );
            assert!(has(&r, "export", "rank.mjs"), "{r}");
        }
        fs::write(p.join("screen.mjs"), facade.replace("./facade", "./rank")).unwrap();
        let r = scan(p, at);
        assert!(
            !has(&r, "ordering", "rank.mjs") && !follows(&r, "rank.mjs#choose"),
            "{src} {r}"
        );
    }
    fs::write(p.join("screen.mjs"), main).unwrap();
    for bad in [
        ORDER,
        "export default function(items){ return items.sort()[0]; }",
        "function choose(xs) { return xs.sort()[0]; }\nexport default wrap(choose);",
    ] {
        fs::write(p.join("rank.mjs"), bad).unwrap();
        let r = scan(p, at);
        assert!(
            !has(&r, "ordering", "rank.mjs") && !follows(&r, "rank.mjs#choose"),
            "{r}"
        );
    }
}

#[test]
fn a_consumer_and_a_producer_can_be_separated_by_a_named_export() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("rank.ts"),
        "export function order(xs: number[]){return xs.sort();}\n",
    )
    .unwrap();
    fs::write(
        p.join("barrel.ts"),
        "export { order as choose } from './rank';\n",
    )
    .unwrap();
    fs::write(p.join("ui.tsx"),"import { choose } from './barrel';\nexport function show(rows: number[]){return choose(rows)[0];}\n").unwrap();
    let r = scan(p, "ui.tsx#show");
    for (role, file) in [
        ("producer", "rank.ts"),
        ("ordering", "rank.ts"),
        ("demand", "ui.tsx"),
        ("reexport", "barrel.ts"),
        ("import", "ui.tsx"),
    ] {
        assert!(has(&r, role, file), "{r}");
    }
    fs::write(
        p.join("barrel.ts"),
        "export { order as choose } from './missing';\n",
    )
    .unwrap();
    let missing = scan(p, "ui.tsx#show");
    assert!(!has(&missing, "ordering", "rank.ts"), "{missing}");
}

#[test]
fn a_pack_reports_what_it_can_resolve_without_initializing_a_project() {
    let d = tempdir().unwrap();
    let report = run(d.path(), &["languages"]);
    let packs = report["packs"].as_array().unwrap();
    for (ext, id) in [
        ("pyw", "python"),
        ("rs", "rust"),
        ("tsx", "javascript"),
        ("mjs", "javascript"),
        ("cppm", "cpp"),
        ("cs", "csharp"),
    ] {
        let found = packs
            .iter()
            .filter(|p| p["extensions"].as_array().unwrap().iter().any(|v| v == ext))
            .collect::<Vec<_>>();
        assert_eq!(found.len(), 1, "{ext}");
        assert_eq!(found[0]["id"], id);
        assert!(
            found[0]["capabilities"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v == "calls")
        );
        assert!(found[0]["limits"].is_string());
    }
    assert_eq!(fs::read_dir(d.path()).unwrap().count(), 0);
    let mut extensions = std::collections::BTreeSet::new();
    for pack in packs {
        for ext in pack["extensions"].as_array().unwrap() {
            let ext = ext.as_str().unwrap().to_uppercase();
            assert!(extensions.insert(ext.clone()), "{ext}");
            fs::write(
                d.path().join(format!("empty.{ext}")),
                "// extension probe\n",
            )
            .unwrap();
        }
    }
    fs::write(d.path().join("plain.unknown"), "package sample\n").unwrap();
    let r = run(d.path(), &["scan", "--stateless", "--path", "empty.CS"]);
    for pack in packs {
        let id = pack["id"].as_str().unwrap();
        assert_eq!(
            r["coverage"]["packs"][id],
            pack["extensions"].as_array().unwrap().len(),
            "{r}"
        );
    }
    assert_eq!(r["coverage"]["packs"]["text"], 1);
    assert_eq!(
        r["coverage"]["scope"]["packs"],
        serde_json::json!({"csharp":1})
    );
}

#[test]
fn direct_module_identity_is_independent_of_the_callers_extension() {
    for (caller, module) in [
        ("mjs", "js"),
        ("tsx", "ts"),
        ("jsx", "js"),
        ("mts", "ts"),
        ("ts", "js"),
        ("js", "mjs"),
    ] {
        let d = tempdir().unwrap();
        let p = d.path();
        let entry = format!("screen.{caller}");
        let target = format!("rank.{module}");
        let source = format!(
            "import {{ choose }} from './{target}';\nexport function render(xs) {{ return choose(xs); }}\n"
        );
        fs::write(p.join(&entry), &source).unwrap();
        fs::write(p.join(&target), ORDER).unwrap();
        fs::write(p.join(format!("rank.{caller}")), HEAD).unwrap();
        let at = format!("{entry}#render");
        let r = scan(p, &at);
        assert!(has(&r, "ordering", &target), "{r}");
        assert!(follows(&r, &format!("{target}#choose")), "{r}");
        assert!(!p.join(".weave").exists());
        run(p, &["setup"]);
        let warm = run(p, &["scan", "--anchor", &at]);
        assert_eq!(warm["findings"], r["findings"]);
        fs::write(
            p.join(&entry),
            source.replace("render(xs)", "render(xs, choose)"),
        )
        .unwrap();
        let shadowed = run(p, &["scan", "--anchor", &at]);
        assert!(!has(&shadowed, "ordering", &target), "{shadowed}");
        assert!(!follows(&shadowed, &format!("{target}#choose")));
    }
}

#[test]
fn require_does_not_borrow_its_callers_cjs_extension() {
    let d = tempdir().unwrap();
    let p = d.path();
    let entry = "const {choose} = require('./rank');\nfunction render(xs) { return choose(xs); }\n";
    fs::write(p.join("screen.cjs"), entry).unwrap();
    let module = |s: &str| {
        format!(
            "{}module.exports = {{choose}};\n",
            s.trim_start_matches("export ")
        )
    };
    fs::write(p.join("rank.cjs"), module(ORDER)).unwrap();
    fs::write(p.join("rank.js"), module(HEAD)).unwrap();
    let r = scan(p, "screen.cjs#render");
    assert!(!has(&r, "ordering", "rank.cjs"), "{r}");
    assert!(follows(&r, "rank.js#choose"), "{r}");
    fs::remove_file(p.join("rank.js")).unwrap();
    let missing = scan(p, "screen.cjs#render");
    assert!(!follows(&missing, "rank.cjs#choose"), "{missing}");
    fs::write(p.join("screen.cjs"), entry.replace("./rank", "./rank.cjs")).unwrap();
    assert!(has(&scan(p, "screen.cjs#render"), "ordering", "rank.cjs"));
}

#[test]
fn named_reexports_have_evidence_and_only_the_live_route_survives() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("screen.tsx"), "import { pick as select } from './index';\nexport function render(xs) { return select(xs); }\n").unwrap();
    fs::write(p.join("rank.ts"), ORDER).unwrap();
    fs::write(p.join("quick.ts"), HEAD).unwrap();
    let bridge = "export {choose as pick} from './rank';\n";
    fs::write(p.join("index.ts"), bridge).unwrap();
    let at = "screen.tsx#render";
    let r = scan(p, at);
    assert!(
        has(&r, "ordering", "rank.ts")
            && has(&r, "reexport", "index.ts")
            && has(&r, "import", "screen.tsx"),
        "{r}"
    );
    assert!(follows(&r, "rank.ts#choose"), "{r}");
    assert!(r["follow"].to_string().contains("index.ts"), "{r}");
    run(p, &["setup"]);
    let warm = || run(p, &["scan", "--anchor", at]);
    assert_eq!(warm()["findings"], r["findings"]);
    fs::write(p.join("index.ts"), bridge.replace("rank", "quick")).unwrap();
    let switched = warm();
    assert!(
        !has(&switched, "ordering", "rank.ts") && follows(&switched, "quick.ts#choose"),
        "{switched}"
    );
    for bad in [
        "export * from './rank';",
        "export type { choose as pick } from './rank';",
        "export { type choose as pick } from './rank';",
        "export { pick } from './index';",
        "export { choose as pick } from './rank';\nexport { choose as pick } from './quick';",
        "// export { choose as pick } from './rank';",
    ] {
        fs::write(p.join("index.ts"), bad).unwrap();
        let r = warm();
        assert!(
            !has(&r, "ordering", "rank.ts") && !follows(&r, "rank.ts#choose"),
            "{bad} {r}"
        );
    }
    fs::write(p.join("index.ts"), bridge).unwrap();
    fs::write(
        p.join("index.js"),
        "export {choose as pick} from './quick';\n",
    )
    .unwrap();
    let ambiguous = warm();
    assert!(
        !follows(&ambiguous, "rank.ts#choose") && !follows(&ambiguous, "quick.ts#choose"),
        "{ambiguous}"
    );
}

#[test]
fn exports_are_bindings_within_the_admitted_snapshot() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("show.mjs"),"import {\n pick as present\n} from './facade.js';\nexport function show(xs) { return present(xs); }\n").unwrap();
    fs::write(p.join("rank.mjs"), ORDER).unwrap();
    let at = "show.mjs#show";
    let bridge = "import {choose as internal} from './rank.mjs';\nexport { internal as pick };";
    fs::write(p.join("facade.js"), bridge).unwrap();
    let r = scan(p, at);
    assert!(
        has(&r, "reexport", "facade.js") && has(&r, "ordering", "rank.mjs"),
        "{r}"
    );
    fs::write(p.join("rank.mjs"), format!("{ORDER}\nchoose = other;\n")).unwrap();
    assert!(!follows(&scan(p, at), "rank.mjs#choose"));
    fs::write(p.join("rank.mjs"), ORDER).unwrap();
    fs::write(p.join(".weaveignore"), "rank.mjs\n").unwrap();
    let r = scan(p, at);
    assert!(!r.to_string().contains("rank.mjs"), "{r}");
    fs::write(p.join(".weaveignore"), "").unwrap();
    fs::write(
        p.join("facade.js"),
        "function choose(xs) { return xs.sort()[0]; }\nexport {choose as pick};\n",
    )
    .unwrap();
    let r = scan(p, at);
    assert!(
        has(&r, "ordering", "facade.js") && !has(&r, "ordering", "rank.mjs"),
        "{r}"
    );
}

#[test]
fn a_proposed_reexport_rebinds_the_path_without_changing_the_live_project() {
    let d = tempdir().unwrap();
    let p = d.path();
    let at = "screen.js#render";
    fs::write(
        p.join("screen.js"),
        "import { choose } from './api.js';\nexport function render(xs) { return choose(xs); }",
    )
    .unwrap();
    fs::write(p.join("api.js"), "export { choose } from './rank.js';").unwrap();
    fs::write(p.join("rank.js"), ORDER).unwrap();
    fs::write(p.join("quick.js"), HEAD).unwrap();
    let alternative = d.path().join("proposal.txt");
    fs::write(&alternative, "export { choose } from './quick.js';").unwrap();
    let compare = run(
        p,
        &[
            "what-if",
            "--scan",
            "--stateless",
            "--anchor",
            at,
            "--replace",
            "api.js",
            "--with",
            "proposal.txt",
        ],
    );
    assert!(has(&compare["before"], "ordering", "rank.js"), "{compare}");
    assert!(!has(&compare["after"], "ordering", "rank.js"), "{compare}");
    assert!(follows(&compare["after"], "quick.js#choose"), "{compare}");
    assert!(follows(&scan(p, at), "rank.js#choose"));
    assert!(!p.join(".weave").exists());
}

#[test]
fn declarations_and_type_only_imports_cannot_supply_an_executable_edge() {
    let d = tempdir().unwrap();
    let p = d.path();
    let at = "screen.ts#render";
    for (import, name) in [
        ("import type { choose }", "rank.ts"),
        ("import { type choose }", "rank.ts"),
        ("import { choose }", "rank.d.ts"),
        ("import { choose }", "rank.D.MTS"),
    ] {
        fs::write(
            p.join("screen.ts"),
            format!(
                "{import} from './{name}';\nexport function render(xs) {{ return choose(xs); }}\n"
            ),
        )
        .unwrap();
        fs::write(p.join(name), ORDER).unwrap();
        let r = scan(p, at);
        assert!(
            !has(&r, "ordering", name) && !follows(&r, &format!("{name}#choose")),
            "{r}"
        );
    }
}

#[test]
fn csharp_feeds_the_shared_investigation_and_keeps_competing_owners_separate() {
    let d = tempdir().unwrap();
    let p = d.path();
    let source = "namespace Shop;\npublic static class Price {\n public static int Quote(int[] xs) { return Lowest(xs); }\n private static int Lowest(int[] xs) {\n  System.Array.Sort(xs);\n  return xs[0];\n }\n}\n";
    fs::write(p.join("Price.cs"), source).unwrap();
    fs::write(
        p.join("Other.cs"),
        "namespace Shop;\nclass Other { static int Lowest(int[] xs) => xs[0]; }\n",
    )
    .unwrap();
    fs::write(
        p.join("decoy.ts"),
        "export function Lowest(xs) { return xs[0]; }\n",
    )
    .unwrap();
    let at = "Price.cs#Price::Quote";
    for entry in [at, "Price.cs:3"] {
        let r = scan(p, entry);
        assert!(
            has(&r, "ordering", "Price.cs") && has(&r, "via_call", "Price.cs"),
            "{r}"
        );
        assert!(follows(&r, "Price.cs#Shop::Price::Lowest"), "{r}");
    }
    run(p, &["setup"]);
    assert!(has(
        &run(p, &["scan", "--anchor", at]),
        "ordering",
        "Price.cs"
    ));
    fs::write(
        p.join("Price.cs"),
        source.replace("System.Array.Sort(xs);", ""),
    )
    .unwrap();
    let r = run(p, &["scan", "--anchor", at]);
    assert!(
        !has(&r, "ordering", "Price.cs") && follows(&r, "Price.cs#Shop::Price::Lowest"),
        "{r}"
    );
    fs::write(
        p.join("Price.cs"),
        source.replace(
            "Quote(int[] xs)",
            "Quote(int[] xs, System.Func<int[], int> Lowest)",
        ),
    )
    .unwrap();
    let masked = scan(p, at);
    assert!(
        !follows(&masked, "Price.cs#Shop::Price::Lowest") && !has(&masked, "ordering", "Price.cs"),
        "{masked}"
    );
}

#[test]
fn one_growth_investigation_works_across_all_packs() {
    let d = tempdir().unwrap();
    let p = d.path();
    let cases = [
        (
            "Merge.cs",
            "SetOps::Merge",
            "using System.Collections.Generic;\nclass SetOps {\n public static void Merge(List<int> target, int[] input) {\n  foreach (var item in input) {\n   if (!target.Contains(item)) target.Add(item);\n  }\n }\n}\n",
        ),
        (
            "merge.py",
            "merge",
            "def merge(target, input):\n    for item in input:\n        if item not in target: target.append(item)\n",
        ),
        (
            "merge.rs",
            "merge",
            "fn merge(target: &mut Vec<i32>, input: Vec<i32>) {\n for item in input { if !target.contains(&item) { target.push(item); } }\n}\n",
        ),
        (
            "merge.ts",
            "merge",
            "export function merge(target:number[], input:number[]) {\n for (const item of input) { if (!target.includes(item)) target.push(item); }\n}\n",
        ),
        (
            "merge.cpp",
            "merge",
            "void merge(std::vector<int>& target, const std::vector<int>& input){\n for (const auto& item : input){\n if(std::find(target.begin(), target.end(), item) == target.end()) target.push_back(item);\n }\n}\n",
        ),
    ];
    for (file, _, src) in cases {
        fs::write(p.join(file), src).unwrap();
    }
    for (file, name, _) in cases {
        let r = scan(p, &format!("{file}#{name}"));
        for role in ["outer_loop", "membership", "append"] {
            assert!(has(&r, role, file), "{file} {r}");
        }
        assert_eq!(r["findings"][0]["standing"], "question");
    }
    for changed in [
        cases[0].2.replace("!target", "target"),
        cases[0].2.replace("target.Add", "other.Add"),
        cases[0].2.replace("Add(item)", "Add(1)"),
    ] {
        fs::write(p.join("Merge.cs"), changed).unwrap();
        let r = scan(p, "Merge.cs#SetOps::Merge");
        assert!(!has(&r, "membership", "Merge.cs"), "{r}");
    }
}

#[test]
fn csharp_resolves_concrete_static_and_instance_calls_but_declines_overloads() {
    let d = tempdir().unwrap();
    let p = d.path();
    let source = "namespace Billing { public class Screen { public int Render(int[] xs) => this.Lookup(xs);\n private int Lookup(int[] xs) { return Price.Lowest(xs); } } }";
    let dest = "namespace Billing { public static class Price { public static int Lowest(int[] xs) { System.Array.Sort(xs); return xs[0]; } } }";
    fs::write(p.join("Screen.cs"), source).unwrap();
    fs::write(p.join("Price.cs"), dest).unwrap();
    fs::write(p.join("Other.cs"), dest.replace("Billing", "Other")).unwrap();
    let r = scan(p, "Screen.cs#Screen::Render");
    assert!(has(&r, "ordering", "Price.cs"), "{r}");
    assert!(follows(&r, "Screen.cs#Billing::Screen::Lookup"), "{r}");
    for invalid in [
        dest.replace("public static int", "private static int"),
        dest.replace(
            "public static int",
            "public static int Lowest(double[] xs) => 0; public static int",
        ),
        dest.replace("namespace Billing", "namespace Elsewhere"),
        dest.replace("public static class", "public static partial class"),
    ] {
        fs::write(p.join("Price.cs"), invalid).unwrap();
        let r = scan(p, "Screen.cs#Screen::Lookup");
        assert!(
            !has(&r, "ordering", "Price.cs") && !follows(&r, "Price.cs#Billing::Price::Lowest"),
            "{r}"
        );
    }
}

#[test]
fn csharp_declarations_tests_and_conditional_code_stay_distinct() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("Price.cs"),"namespace Store.Api;\npublic static class Price {\n public static int Pick(int[] xs) { System.Array.Sort(xs); return xs[0]; }\n}\n").unwrap();
    fs::write(p.join("Checks.cs"),"namespace Store.Api;\npublic class Checks {\n [Xunit.Fact]\n public void Sorted() { Assert.Equal(1, Price.Pick(new[] { 3, 1 })); }\n}\n").unwrap();
    let class = scan(p, "Price.cs#Store::Api::Price");
    assert!(has(&class, "declaration", "Price.cs"), "{class}");
    assert!(
        class["findings"][0]["summary"]
            .as_str()
            .unwrap()
            .contains("C# class")
    );
    let map = run(p, &["map", "--stateless"]);
    assert!(
        map["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|link| link["kind"] == "test" && link["to"] == "Price.cs#Store::Api::Price::Pick"),
        "{map}"
    );
    let survey = run(p, &["scan", "--stateless"]);
    assert!(has(&survey, "assertion", "Checks.cs"), "{survey}");
    let client = "namespace Store.Api;\nclass View { public int Render(int[] xs) { return Price.Pick(xs); } }\n";
    for src in [
        client.replace("Render(int[] xs)", "Render(int[] xs, Other Price)"),
        client.replace(
            "return Price.Pick(xs);",
            "var Price = GetOther(); return Price.Pick(xs);",
        ),
        client.replace("return Price.Pick(xs);", "return Price.Pick(values: xs);"),
        client.replace(
            "return Price.Pick(xs);",
            "System.Func<int> next = () => Price.Pick(xs); return 5;",
        ),
        client.replace(
            "return Price.Pick(xs);",
            "\n#if OLD\nreturn Price.Pick(xs);\n#else\nreturn 5;\n#endif\n",
        ),
        format!("using Price = Other.Tax;\n{client}"),
    ] {
        fs::write(p.join("View.cs"), &src).unwrap();
        let r = scan(p, "View.cs#View::Render");
        assert!(
            !has(&r, "ordering", "Price.cs") && !follows(&r, "Price.cs#Store::Api::Price::Pick"),
            "{src} {r}"
        );
    }
}

#[test]
fn callback_and_map_carry_forwarding_sites_and_stop_at_cycles() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("screen.tsx"),"import { view } from './ui';\nregister((xs) => { return view(xs); });\nexport function run(xs) { return view(xs); }\n").unwrap();
    fs::write(p.join("ui.ts"), "export {read as view} from './index';").unwrap();
    fs::write(p.join("index.ts"), "export {choose as read} from './rank';").unwrap();
    fs::write(p.join("rank.js"), ORDER).unwrap();
    let r = scan(p, "screen.tsx:2");
    assert!(
        has(&r, "callback_call", "screen.tsx") && has(&r, "ordering", "rank.js"),
        "{r}"
    );
    assert!(
        has(&r, "reexport", "ui.ts") && has(&r, "reexport", "index.ts"),
        "{r}"
    );
    let m = run(p, &["map"]);
    assert!(
        m["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["to"] == "rank.js#choose"
                && l["via"].as_array().is_some_and(|v| v.len() == 3)),
        "{m}"
    );
    let incoming = run(p, &["map", "--stateless", "--path", "rank.js"]);
    assert_eq!(incoming["links"], m["links"]);
    for file in ["ui.ts", "index.ts"] {
        let middle = run(p, &["map", "--stateless", "--path", file]);
        assert_eq!(middle["links"], m["links"], "{middle}");
    }
    let back = scan(p, "rank.js#choose");
    assert!(
        follows(&back, "screen.tsx#run") && back["follow"].to_string().contains("index.ts"),
        "{back}"
    );
    fs::write(p.join("index.ts"), "export {view as read} from './ui';").unwrap();
    let r = scan(p, "screen.tsx#run");
    assert!(
        !has(&r, "ordering", "rank.js") && !follows(&r, "rank.js#choose"),
        "{r}"
    );
}

#[test]
fn measured_call_must_follow_the_current_export_even_with_a_competing_target() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("screen.tsx"),
        "import { view as select } from './ui';\nexport function show(xs) { return select(xs); }\n",
    )
    .unwrap();
    fs::write(p.join("rank.js"), ORDER).unwrap();
    fs::write(p.join("quick.js"), HEAD).unwrap();
    let at = "screen.tsx#show";
    let observe = |snapshot: &Value, target: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(p)
            .env("PATH", "")
            .args(["scan", "--stateless", "--anchor", at, "--observe", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let sample =
            serde_json::json!({"snapshot":snapshot,"via":"screen.tsx:2","at":target,"calls":1});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(sample.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    fs::write(p.join("ui.ts"), "export {choose as view} from './rank';").unwrap();
    let before = scan(p, at);
    let result = observe(&before["snapshot"], "rank.js#choose");
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let r: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(
        r["investigation"]["evidence"]
            .to_string()
            .contains("reexport"),
        "{r}"
    );
    assert!(
        !observe(&before["snapshot"], "quick.js#choose")
            .status
            .success()
    );
    fs::write(p.join("ui.ts"), "export {choose as view} from './quick';").unwrap();
    let after = scan(p, at);
    assert!(
        !observe(&before["snapshot"], "rank.js#choose")
            .status
            .success()
    );
    assert!(
        !observe(&after["snapshot"], "rank.js#choose")
            .status
            .success()
    );
    assert!(
        observe(&after["snapshot"], "quick.js#choose")
            .status
            .success()
    );
    assert!(!follows(&scan(p, "rank.js#choose"), at));
    assert!(follows(&scan(p, "quick.js#choose"), at));
}
