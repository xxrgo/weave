use super::*;

fn func<'a>(s: &'a Syntax, name: &str) -> &'a Function {
    s.functions
        .iter()
        .find(|f| f.name == name)
        .unwrap_or_else(|| panic!("no function {name} in {:?}", s.functions))
}

fn calls<'a>(f: &'a Function, name: &str) -> Vec<&'a Call> {
    f.calls.iter().filter(|c| c.name == name).collect()
}

fn texts(s: &Syntax) -> Vec<&str> {
    s.literals.iter().map(|l| l.text.as_str()).collect()
}

#[test]
fn supports_by_extension() {
    for p in [
        "a.rs", "b/c.PY", "x.jsx", "x.mjs", "y.ts", "y.d.ts", "z.tsx", "w\\v.cjs",
    ] {
        assert!(supports(p), "{p}");
    }
    for p in ["a.go", "Makefile", "rs", "a.rs.bak", ""] {
        assert!(!supports(p), "{p}");
    }
    assert!(extract("a.go", "package a").incomplete);
}

const RUST: &str = r#"
use std::fs;

pub fn load(path: &str, strict: bool) -> Result<String> {
    // parse_config(path) in a comment is ignored
    let decoy = "parse_config(path)";
    if strict {
        validate(path, 3)?;
    }
    for item in list() {
        self.cache.insert(item);
    }
    let Some(x) = lookup(path) else {
        return Err(anyhow!("missing config {}", path));
    };
    let f = |v| { return v; };
    fs::read_to_string(path)
}

#[cfg(test)]
mod tests {
    #[test]
    fn loads_file() {
        assert_eq!(load("a", true).unwrap(), helper.trim());
        debug_assert!(ok);
    }

    fn helper_fn() {
        panic!("bad state");
    }
}
"#;

#[test]
fn rust_functions_calls_and_sites() {
    let s = extract("src/lib.rs", RUST);
    assert!(!s.incomplete);
    let load = func(&s, "load");
    assert_eq!((load.start, load.end), (4, 18));
    assert!(!load.is_test);

    let validate = calls(load, "validate");
    assert_eq!(validate.len(), 1);
    assert_eq!(validate[0].line, 8);
    assert_eq!(validate[0].guards, vec![7]);
    assert_eq!(validate[0].args, vec!["path", "3"]);
    assert_eq!(validate[0].receiver, None);

    // The loop header call runs once; the body call runs per iteration.
    assert_eq!(calls(load, "list")[0].loop_line, None);
    let insert = calls(load, "insert")[0];
    assert_eq!(insert.loop_line, Some(10));
    assert_eq!(insert.receiver.as_deref(), Some("self.cache"));

    let read = calls(load, "read_to_string")[0];
    assert_eq!(read.receiver.as_deref(), Some("fs"));
    assert!(read.guards.is_empty());

    // Comments and string contents never produce calls.
    assert!(calls(load, "parse_config").is_empty());

    // `?` (8), let-else return (14); closure return and tail expr are not exits.
    assert_eq!(load.exits, vec![8, 14]);
    // Conditions (7 if, 13 let-else) merged with exits.
    assert_eq!(load.guards, vec![7, 8, 13, 14]);
    let anyhow = calls(load, "anyhow!")[0];
    assert_eq!(anyhow.guards, vec![13]);
    assert_eq!(anyhow.args, vec!["\"missing config {}\"", "path"]);
}

#[test]
fn rust_tests_and_macro_internals() {
    let s = extract("src/lib.rs", RUST);
    let t = func(&s, "loads_file");
    assert!(t.is_test);
    assert_eq!(t.assertions, vec![24, 25]);
    // Calls inside assertion macro token trees.
    let inner = calls(t, "load")[0];
    assert_eq!((inner.line, inner.receiver.as_deref()), (24, None));
    assert_eq!(inner.args, vec!["\"a\"", "true"]);
    assert_eq!(calls(t, "trim")[0].receiver.as_deref(), Some("helper"));
    assert_eq!(calls(t, "assert_eq!").len(), 1);
    // Source order is preserved across macro-internal calls.
    let order: Vec<&str> = t.calls.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(
        order,
        vec!["assert_eq!", "load", "unwrap", "trim", "debug_assert!"]
    );

    let helper = func(&s, "helper_fn");
    assert!(!helper.is_test);
    assert_eq!(helper.exits, vec![29]);
    assert!(texts(&s).contains(&"bad state"));
    assert!(texts(&s).contains(&"missing config {}"));
    // String literals are recorded even when they look like calls.
    assert!(texts(&s).contains(&"parse_config(path)"));
}

#[test]
fn rust_test_attribute_variants() {
    let src = "#[tokio::test]\nasync fn a() {}\n#[rstest]\n// note\nfn b() {}\n#[cfg(test)]\nfn c() {}\n#[test_case(1)]\nfn d() {}";
    let s = extract("x.rs", src);
    let flags: Vec<(&str, bool)> = s
        .functions
        .iter()
        .map(|f| (f.name.as_str(), f.is_test))
        .collect();
    assert_eq!(
        flags,
        vec![("a", true), ("b", true), ("c", false), ("d", true)]
    );
}

const PY: &str = r#"
def check(user, items):
    """Docstring mentioning save(user) is ignored."""
    # save(user) in a comment
    if not user:
        raise ValueError("user required")
    elif user.banned:
        audit.log("banned", user=user)
    for i in items:
        save(i)
    return normalize(user)

class TestCheck:
    def test_rejects(self):
        self.assertEqual(check(None, []), 1)
        assert check("u", []) == "u"
        x = f"hello {name}"

def helper():
    return 1
"#;

#[test]
fn python_facts() {
    let s = extract("tests/test_check.py", PY);
    assert!(!s.incomplete);
    let check = func(&s, "check");
    assert_eq!((check.start, check.end), (2, 11));
    assert!(!check.is_test);
    assert_eq!(check.exits, vec![6]);
    let log = calls(check, "log")[0];
    assert_eq!(log.receiver.as_deref(), Some("audit"));
    assert_eq!(log.guards, vec![5, 7]);
    assert_eq!(log.args, vec!["\"banned\"", "user=user"]);
    assert_eq!(calls(check, "ValueError")[0].guards, vec![5]);
    let save = calls(check, "save");
    assert_eq!(save.len(), 1);
    assert_eq!(save[0].loop_line, Some(9));
    assert!(calls(check, "normalize")[0].guards.is_empty());

    let t = func(&s, "test_rejects");
    assert!(t.is_test);
    assert_eq!(t.assertions, vec![15, 16]);
    assert_eq!(calls(t, "check").len(), 2);
    assert_eq!(calls(t, "assertEqual")[0].receiver.as_deref(), Some("self"));
    assert!(!func(&s, "helper").is_test);
    assert!(func(&s, "helper").exits.is_empty());

    let lits = texts(&s);
    assert!(lits.contains(&"user required"));
    assert!(lits.contains(&"hello {name}"));
    assert!(!lits.iter().any(|l| l.contains("Docstring")));
}

#[test]
fn python_test_names_need_test_path() {
    let s = extract("src/app.py", "def test_x():\n    pass\n");
    assert!(!func(&s, "test_x").is_test);
}

const JS: &str = r#"
import { parse } from "./parse";
const load = async (cfg) => {
  // parse(cfg) comment decoy
  const msg = 'parse(cfg) string decoy';
  if (!cfg) throw new Error(`missing ${name}`);
  return cfg.ok ? parse(cfg) : client.fetch(cfg, { retry: 2 });
};
function run(xs) {
  xs.forEach((x) => { return parse(x); });
  while (more()) { step(); }
  return 1;
}
describe("load", () => {
  it("rejects empty", () => {
    expect(load(null)).toThrow("missing");
    assert.equal(run([]), 1);
  });
});
"#;

#[test]
fn javascript_facts() {
    let s = extract("src/load.test.js", JS);
    assert!(!s.incomplete);
    let load = func(&s, "load");
    assert_eq!((load.start, load.end), (3, 8));
    let parse = calls(load, "parse");
    assert_eq!(parse.len(), 1);
    assert_eq!(parse[0].guards, vec![7]);
    let fetch = calls(load, "fetch")[0];
    assert_eq!(fetch.receiver.as_deref(), Some("client"));
    assert_eq!(fetch.args, vec!["cfg", "{ retry: 2 }"]);
    assert_eq!(calls(load, "Error")[0].guards, vec![6]);
    assert_eq!(load.exits, vec![6]);

    let run = func(&s, "run");
    // Callback return is not an exit of `run`; final return is not early.
    assert!(run.exits.is_empty());
    assert_eq!(calls(run, "parse").len(), 1);
    assert_eq!(calls(run, "step")[0].loop_line, Some(11));
    assert_eq!(calls(run, "more")[0].loop_line, None);

    let t = func(&s, "rejects empty");
    assert!(t.is_test);
    assert_eq!(t.assertions, vec![16, 17]);
    assert_eq!(calls(t, "load")[0].args, vec!["null"]);
    assert!(!func(&s, "load").is_test);
    // `describe` callbacks are not tests themselves.
    assert!(s.functions.iter().all(|f| f.name != "load" || !f.is_test));

    let lits = texts(&s);
    assert!(lits.contains(&"parse(cfg) string decoy"));
    assert!(lits.contains(&"missing ${name}"));
    assert!(lits.contains(&"./parse"));
}

#[test]
fn typescript_and_tsx() {
    let ts = "export class Repo {\n  async get<T>(id: string): Promise<T> {\n    if (!id) { return fail<T>('no id'); }\n    return this.db.find(id) as T;\n  }\n}\nexport const h = (n: number): number => n;";
    let s = extract("repo.ts", ts);
    assert!(!s.incomplete);
    let get = func(&s, "get");
    assert_eq!(get.exits, vec![3]);
    assert_eq!(calls(get, "fail")[0].guards, vec![3]);
    assert_eq!(calls(get, "find")[0].receiver.as_deref(), Some("this.db"));
    assert_eq!(func(&s, "h").start, 7);

    let tsx = "export function View(p: Props) {\n  return <div title=\"x\">{render(p)}</div>;\n}";
    let s = extract("view.tsx", tsx);
    assert!(!s.incomplete);
    assert_eq!(calls(func(&s, "View"), "render")[0].line, 2);
    let jsx = "function V() { return <a>{go()}</a>; }";
    assert_eq!(calls(func(&extract("v.jsx", jsx), "V"), "go").len(), 1);
}

#[test]
fn malformed_input_is_incomplete_but_salvaged() {
    let s = extract("x.py", "def ok():\n    run()\n\ndef broken(:\n");
    assert!(s.incomplete);
    assert_eq!(calls(func(&s, "ok"), "run").len(), 1);
    assert!(!extract("x.rs", "fn a() {}").incomplete);
}

#[test]
fn deep_nesting_does_not_overflow() {
    let depth = 20_000;
    let src = format!("x = {}1{}\n", "(".repeat(depth), ")".repeat(depth));
    let s = extract("deep.py", &src);
    assert!(s.functions.is_empty());

    let ifs = 40;
    let mut src = String::from("def f():\n");
    for i in 0..ifs {
        src.push_str(&format!("{}if c{i}:\n", "    ".repeat(i + 1)));
    }
    src.push_str(&format!("{}go()\n", "    ".repeat(ifs + 1)));
    let s = extract("n.py", &src);
    let go = calls(func(&s, "f"), "go")[0];
    assert_eq!(go.guards.len(), MAX_CALL_GUARDS);
    assert_eq!(*go.guards.last().unwrap(), ifs as u32 + 1);
    assert!(s.incomplete);
}

#[test]
fn caps_disclose_incomplete() {
    let mut src = String::new();
    for i in 0..(MAX_LITERALS + 5) {
        src.push_str(&format!("x{i} = \"v{i}\"\n"));
    }
    let s = extract("many.py", &src);
    assert_eq!(s.literals.len(), MAX_LITERALS);
    assert!(s.incomplete);

    let long = "y".repeat(1_000);
    let s = extract("l.js", &format!("const a = \"{long}\";"));
    assert_eq!(s.literals[0].text.chars().count(), MAX_LITERAL_CHARS);
    assert!(!s.incomplete);

    let args = (0..20)
        .map(|i| format!("a{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    let s = extract("a.js", &format!("function f() {{ g({args}); }}"));
    assert_eq!(calls(func(&s, "f"), "g")[0].args.len(), MAX_ARGS);

    let big = "a".repeat(MAX_SOURCE_BYTES + 1);
    assert!(extract("big.rs", &big).incomplete);
}

#[test]
fn large_ordinary_file_parses_within_budget() {
    let mut src = String::new();
    for i in 0..4_000 {
        src.push_str(&format!(
            "fn f{i}(a: u32) -> u32 {{ if a > {i} {{ g(a, \"m{i}\") }} else {{ h(a) }} }}\n"
        ));
    }
    let s = extract("big.rs", &src);
    assert!(!s.incomplete);
    assert_eq!(s.functions.len(), 4_000);
}

#[test]
fn deterministic_output() {
    assert_eq!(extract("a.rs", RUST), extract("a.rs", RUST));
    assert_eq!(extract("a.js", JS), extract("a.js", JS));
}
