//! A small return value can hide an observable change to an argument.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

fn run(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .env("PATH", "")
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn scan(p: &Path, anchor: &str) -> Value {
    run(p, &["scan", "--stateless", "--anchor", anchor])
}
fn read(r: &Value) -> Option<&Value> {
    r["findings"]
        .as_array()?
        .iter()
        .flat_map(|f| f["evidence"].as_array().unwrap())
        .find(|e| e["role"] == "argument_read")
}
const PY: &str = "def pick(xs):
    xs.sort()
    return xs[0]

def screen(data, other):
    xs = list(data)
    best = pick(xs)
    return best, xs[1]
";

#[test]
fn caller_and_producer_show_the_read_and_refresh_it() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(p.join("rank.py"), PY).unwrap();
    let fresh = scan(p, "rank.py#screen");
    assert_eq!(read(&fresh).expect("caller read")["line"], 8);
    run(p, &["setup"]);
    for at in [
        "rank.py#screen",
        "rank.py#pick",
        "rank.py:2-3",
        "rank.py:7",
        "rank.py:8",
    ] {
        let r = run(p, &["scan", "--no-refresh", "--anchor", at]);
        assert_eq!(read(&r).unwrap_or_else(|| panic!("{at}: {r}"))["line"], 8);
        let f = &r["findings"][0];
        assert_eq!(f["standing"], "question");
        assert!(f["alternative"].as_str().unwrap().contains("two ranks"));
        assert!(f["objection"].as_str().unwrap().contains("xs[1]"));
        assert!(f["check"].as_str().unwrap().contains("second"));
        assert_eq!(f, &scan(p, at)["findings"][0]);
    }
    for expr in ["other[1]", "xs[1]"] {
        fs::write(p.join("rank.py"), PY.replace("xs[1]", expr)).unwrap();
        let r = run(p, &["scan", "--anchor", "rank.py#pick"]);
        assert_eq!(read(&r).is_some(), expr == "xs[1]");
    }
}

#[test]
fn reject_unrelated_reads_rebindings_and_uncertain_paths() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for code in [
        PY.replace("xs[1]", "other[1]"),
        PY.replace("xs[1]", "'xs[1]'"),
        PY.replace(
            "pick(xs)
    return best",
            "pick(xs[:])
    return best",
        ),
        PY.replace("xs.sort()", "xs = sorted(xs)"),
        PY.replace(
            "xs.sort()",
            "xs = list(xs)
    xs.sort()",
        ),
        PY.replace(
            "return best",
            "xs = other
    return best",
        ),
        PY.replace(
            "return best",
            "xs.sort()
    return best",
        ),
        PY.replace(
            "best = pick(xs)",
            "best = other[1]
    xs = pick(xs)",
        ),
        PY.replace("best = pick(xs)", "best = pick(other)"),
        PY.replace("best = pick(xs)", "best = pick(xs) if other else 0"),
        PY.replace("return best, xs[1]", "return lambda xs: xs[1]"),
        PY.replace("return best, xs[1]", "return [xs[1] for xs in other]"),
        PY.replace("return best, xs[1]", "return best, xs[1] # harmless")
            .replace(
                "def screen",
                "def pick(xs):
    return 1

def screen",
            ),
    ] {
        fs::write(p.join("rank.py"), &code).unwrap();
        for at in ["rank.py#screen", "rank.py#pick"] {
            let r = scan(p, at);
            assert!(read(&r).is_none(), "{code} {r}");
        }
    }
}

#[test]
fn direct_calls_across_languages_and_argument_positions() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for (file, code) in [
        (
            "rank.py",
            "def pick(limit, xs):
    xs.sort()
    return xs[0]
def screen(xs):
    a = pick(3, xs)
    return a, xs[1]
",
        ),
        (
            "rank.js",
            "function pick(xs) { xs.sort(); return xs[0]; }
function screen(xs) { const a = pick(xs); return [a, xs[1]]; }",
        ),
        (
            "rank.ts",
            "function pick(xs: number[]) { xs.sort(); return xs[0]; }
function screen(xs: number[]) { const a = pick(xs); return [a, xs[1]]; }",
        ),
        (
            "rank.lua",
            "local function pick(xs) table.sort(xs); return xs[1] end
local function screen(xs) local a = pick(xs); return a, xs[2] end
return screen",
        ),
    ] {
        fs::write(p.join(file), code).unwrap();
        let r = scan(p, &format!("{file}#screen"));
        assert!(read(&r).is_some(), "{file}: {r}");
        assert!(
            r["findings"][0]["check"]
                .as_str()
                .unwrap()
                .contains("second")
        );
    }
}

#[test]
fn renamed_import_and_forwarded_parameter_preserve_the_path() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    fs::write(
        p.join("rank.py"),
        "def pick(xs):
    xs.sort()
    return xs[0]
",
    )
    .unwrap();
    fs::write(
        p.join("ui.py"),
        "from rank import pick as low
def proxy(items):
    return low(items)
def screen(xs):
    a = proxy(xs)
    return a, xs[1]
",
    )
    .unwrap();
    for at in ["rank.py#pick", "ui.py#screen"] {
        let r = scan(p, at);
        assert_eq!(
            read(&r).unwrap_or_else(|| panic!("{at}: {r}"))["path"],
            "ui.py"
        );
        let evidence = r["findings"][0]["evidence"].as_array().unwrap();
        for n in [1, 3, 5, 6] {
            assert!(
                evidence
                    .iter()
                    .any(|e| e["path"] == "ui.py" && e["line"] == n),
                "{r}"
            );
        }
    }
}

#[test]
fn whole_collection_and_discarded_result_are_observable() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for code in [
        PY.replace("xs[1]", "xs"),
        PY.replace("best = pick(xs)", "pick(xs)")
            .replace("best, xs[1]", "xs"),
    ] {
        fs::write(p.join("rank.py"), code).unwrap();
        let r = scan(p, "rank.py#pick");
        assert!(read(&r).is_some(), "{r}");
        assert!(
            r["findings"][0]["check"]
                .as_str()
                .unwrap()
                .contains("stay sorted")
        );
    }
    for method in ["sort", "toSorted"] {
        fs::write(p.join("rank.js"),format!("function low(a) {{ return a.{method}()[0]; }}\nfunction view(a) {{ const x = low(a); return [x,a[1]]; }}")).unwrap();
        let r = scan(p, "rank.js#low");
        assert_eq!(read(&r).is_some(), method == "sort", "{r}");
    }
}

#[test]
fn selected_caller_precedes_other_consumers_even_beyond_the_reverse_budget() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let mut code = PY.split("def screen").next().unwrap().to_owned();
    for n in 0..40 {
        code.push_str(&format!(
            "def sibling{n}(items):\n    best = pick(items)\n    return best, items[2]\n"
        ));
    }
    code.push_str("def chosen(data):\n    result = pick(data)\n    return result, data[1]\n");
    fs::write(p.join("rank.py"), code).unwrap();
    let r = scan(p, "rank.py#chosen");
    assert_eq!(read(&r).expect("selected caller")["symbol"], "chosen");
    assert_eq!(
        r["findings"][0]["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|e| e["role"] == "argument_read")
            .count(),
        1
    );
}

#[test]
fn more_demanding_reads_rule_out_the_two_item_shortcut() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    for (expr, required) in [
        ("xs[1], xs[3]", "xs[3]"),
        ("xs[3], xs[1]", "xs[3]"),
        ("xs[1], xs", "returns xs"),
    ] {
        fs::write(p.join("rank.py"), PY.replace("xs[1]", expr)).unwrap();
        let r = scan(p, "rank.py#screen");
        let f = &r["findings"][0];
        assert!(f["objection"].as_str().unwrap().contains(required), "{r}");
        assert!(!f["alternative"].as_str().unwrap().contains("two ranks"));
    }
}

#[test]
fn lua_forwarding_keeps_every_binding_or_withholds_the_extra_read() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    let rank = "local M = {}
local function first(xs)
 table.sort(xs)
 return xs[1]
end
function M.pick(xs)
 return first(xs)
end
return M
";
    let screen = "local ranking = require 'rank'
local function show(vals)
 local best = ranking.pick(vals)
 return best, vals[2]
end
return show
";
    fs::write(p.join("rank.lua"), rank).unwrap();
    fs::write(p.join("screen.lua"), screen).unwrap();
    run(p, &["setup"]);
    for at in ["screen.lua#show", "rank.lua#first"] {
        let r = scan(p, at);
        assert_eq!(read(&r).unwrap_or_else(|| panic!("{r}"))["line"], 4);
        let f = &r["findings"][0];
        let proof = f["evidence"].as_array().unwrap();
        assert_eq!(proof.len(), 8);
        for role in ["import", "export", "ordering", "argument_read"] {
            assert!(proof.iter().any(|e| e["role"] == role), "{r}");
        }
        assert_eq!(
            &run(p, &["scan", "--no-refresh", "--anchor", at])["findings"][0],
            f
        );
    }
    // The extra span requires a ninth site. Never silently drop a binding.
    let range = scan(p, "screen.lua:3");
    assert!(read(&range).is_none());
    assert!(!range.to_string().contains("two ranks"));
    fs::write(p.join("screen.lua"), screen.replace("vals[2]", "vals[0]")).unwrap();
    assert!(read(&scan(p, "rank.lua#first")).is_none());
    fs::write(p.join("screen.lua"), screen).unwrap();
    // Missing trailing values do not erase the explicit first slot. Nor
    // can a missing second slot borrow the supplied first argument.
    for (params, expected) in [("xs, mode", true), ("mode, xs", false)] {
        fs::write(
            p.join("rank.lua"),
            rank.replacen("first(xs)", &format!("first({params})"), 1),
        )
        .unwrap();
        let r = run(p, &["scan", "--anchor", "rank.lua#first"]);
        assert_eq!(read(&r).is_some(), expected, "{r}");
    }
    fs::write(p.join("rank.lua"), rank).unwrap();
    fs::create_dir(p.join("lua")).unwrap();
    fs::write(p.join("lua/rank.lua"), rank).unwrap();
    assert!(read(&run(p, &["scan", "--anchor", "rank.lua#first"])).is_none());
}
