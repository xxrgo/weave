//! A reference may point to a type, constant, alias or method in an inline module.
use serde_json::{Value, json};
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
        .env_clear()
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
fn get(p: &Path, args: &[&str]) -> Value {
    run(p, args, "")
}
const SOURCE: &str = r#"// struct Bogus {}
pub const LIMIT: usize = 60;
pub enum Plan { Basic, Pro }
pub static RATE: u32 = 0;
pub type Entry = u32;
struct Options;
impl crate::Options {
    fn compute(&self) -> u32 { 1 }
}
struct Ticket;
impl Ticket {
    fn read(&self) -> u32 { 0 }
}
mod second {
    pub struct Ticket;
    impl Ticket {
        pub fn read(&self) -> u32 { 1 }
        pub fn step(&self) -> u32 { self.read() }
    }
    pub const LIMIT: usize = 90;
}
trait Readable { fn read(&self) -> u32; }
const NAME: &str = "struct FalseType {}";
"#;
fn fixture(p: &Path) {
    fs::write(p.join("rules.rs"), SOURCE).unwrap();
    fs::write(
        p.join("other.rs"),
        "struct Plan;\nconst LIMIT: usize = 454;",
    )
    .unwrap();
}
#[test]
fn rust_items_are_cited_without_inventing_a_caller_or_a_runtime_value() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fixture(p);
    for (symbol, n) in [
        ("Plan", 3),
        ("RATE", 4),
        ("Entry", 5),
        ("Options", 6),
        ("second::Ticket", 15),
        ("second::LIMIT", 20),
        ("Readable", 22),
    ] {
        let command = ["scan", "--anchor", &format!("rules.rs#{symbol}")];
        let r = get(p, &command);
        assert_eq!(r["coverage"]["scope"]["entry"], "syntax", "{symbol} {r}");
        let hit = &r["findings"][0];
        assert_eq!(hit["kind"], "lookup", "{symbol} {r}");
        assert_eq!(hit["evidence"][0]["line"], n);
        assert!(r.get("follow").is_none(), "{r}");
        assert_eq!(hit["evidence"][0]["path"], "rules.rs");
    }
    for name in [
        "Bogus",
        "FalseType",
        "absent::Ticket",
        "Ticket",
        "LIMIT",
        "missing::Ticket::read",
    ] {
        let r = get(p, &["scan", "--anchor", &format!("rules.rs#{name}")]);
        assert!(r["findings"].as_array().unwrap().is_empty(), "{name} {r}");
        assert!(r.get("context").is_none());
    }
    assert!(!p.join(".weave").exists());
}
#[test]
fn implementation_paths_and_identical_owners_are_disambiguated_by_module() {
    let t = tempdir().unwrap();
    let p = t.path();
    fixture(p);
    for (key, n) in [("Options::compute", 8), ("second::Ticket::read", 17)] {
        let r = get(p, &["scan", "--anchor", &format!("rules.rs#{key}")]);
        assert_eq!(r["coverage"]["scope"]["entry"], "syntax", "{key} {r}");
        assert_eq!(r["findings"][0]["evidence"][0]["line"], n);
        if n == 17 {
            assert!(
                r["follow"].to_string().contains("second::Ticket::step"),
                "{r}"
            );
        }
    }
}
#[test]
fn a_type_binding_follows_the_exact_declaration_across_proposals_and_restarts() {
    let tmp = tempdir().unwrap();
    let p = tmp.path();
    fixture(p);
    let supplied = json!({"components":[{"id":"options","statement":"Provide choices","owns":["rules.rs"]}],
        "contracts":[{"kind":"config","id":"config.options::tier","at":["rules.rs#Plan"],"statement":"Select a tier","scope":["options"]},
        {"kind":"constraint","id":"constraint.limits","statement":"Honor a smaller limit",
        "scope":["options"],"when":[{"config":"config.options::tier","any_of":["Basic"]}]}]});
    let snapshot = get(p, &["setup"])["snapshot"].as_str().unwrap().to_owned();
    let m = run(
        p,
        &["map", "--from", "-", "--save", "--snapshot", &snapshot],
        &supplied.to_string(),
    );
    assert_eq!(m["summary"]["code_bindings"]["resolved"], 1);
    let base = get(p, &["scan", "--anchor", "rules.rs#Plan"]);
    assert_eq!(
        base["context"]["contracts"][0]["id"],
        "config.options::tier"
    );
    assert!(base.to_string().contains("Honor a smaller limit"), "{base}");
    let stored = fs::read(p.join(".weave/architecture.v1.json")).unwrap();
    for (old, new, expect) in [("= 60", "= 35", 0), ("Basic, Pro", "Basic, Plus", 1)] {
        let changed = run(
            p,
            &[
                "what-if",
                "--scan",
                "--anchor",
                "rules.rs#Plan",
                "--replace",
                "rules.rs",
            ],
            &SOURCE.replace(old, new),
        );
        assert_eq!(changed["before"]["context"]["contracts"][0]["changed"], 0);
        assert_eq!(
            changed["after"]["context"]["contracts"][0]["changed"],
            expect
        );
    }
    let missing = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            "rules.rs#Plan",
            "--replace",
            "rules.rs",
        ],
        &SOURCE.replace("enum Plan", "enum Unrelated"),
    );
    assert!(missing["after"].get("context").is_none());
    assert_eq!(
        fs::read(p.join(".weave/architecture.v1.json")).unwrap(),
        stored
    );
    assert_eq!(get(p, &["scan", "--anchor", "rules.rs#Plan"]), base);
}

#[test]
fn a_unique_short_owner_survives_module_qualification_and_ambiguity_withholds_it() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let source =
        "mod linux { pub struct Board;\n impl Board { pub fn place(&self) -> u8 { 1 } } }\n";
    fs::write(p.join("app.rs"), source).unwrap();
    let data = json!({"components":[{"id":"storage","statement":"Publish changes","owns":["app.rs"]}],
      "contracts":[{"id":"board.put","kind":"operation","statement":"Keep order","at":["app.rs#Board::place"]}]});
    let preview = run(p, &["map", "--from", "-", "--stateless"], &data.to_string());
    assert_eq!(preview["summary"]["code_bindings"]["resolved"], 1);
    for key in ["app.rs#Board::place", "app.rs#linux::Board::place"] {
        let r = run(
            p,
            &["scan", "--stateless", "--from", "-", "--anchor", key],
            &data.to_string(),
        );
        assert_eq!(r["context"]["contracts"][0]["id"], "board.put", "{r}");
    }
    fs::write(
        p.join("app.rs"),
        format!("{source}{}", source.replace("linux", "mac")),
    )
    .unwrap();
    let lost = run(p, &["map", "--from", "-", "--stateless"], &data.to_string());
    assert_eq!(lost["summary"]["code_bindings"]["missing"], 1);
    let r = run(
        p,
        &[
            "scan",
            "--stateless",
            "--from",
            "-",
            "--anchor",
            "app.rs#linux::Board::place",
        ],
        &data.to_string(),
    );
    assert!(!r.to_string().contains("board.put"));
    let ambiguous = get(p, &["scan", "--anchor", "app.rs#Board::place"]);
    assert_eq!(ambiguous["coverage"]["scope"]["entry"], "ambiguous");
    assert!(ambiguous["findings"].as_array().unwrap().is_empty());
}

#[test]
fn a_bare_rust_reference_needs_one_unique_item_and_uses_the_same_context() {
    let d = tempdir().unwrap();
    let p = d.path();
    fixture(p);
    let input = json!({"components":[{"id":"policy","statement":"Keep priority","owns":["rules.rs"]}],
        "contracts":[{"kind":"config","id":"config.policy::rate","at":["rules.rs#RATE"],"statement":"Choose a rate"}]});
    for key in ["RATE", "second::Ticket::step", "second::LIMIT"] {
        let by_name = run(
            p,
            &["scan", "--stateless", "--from", "-", "--anchor", key],
            &input.to_string(),
        );
        let by_path = run(
            p,
            &[
                "scan",
                "--stateless",
                "--from",
                "-",
                "--anchor",
                &format!("rules.rs#{key}"),
            ],
            &input.to_string(),
        );
        assert_eq!(by_name["coverage"]["scope"]["entry"], "syntax", "{by_name}");
        assert_eq!(by_name["findings"], by_path["findings"]);
        assert_eq!(by_name["context"], by_path["context"]);
        assert_eq!(by_name["follow"], by_path["follow"]);
    }
    for key in ["Plan", "LIMIT", "Ticket::read", "Missing::Ticket::step"] {
        let ambiguous = run(
            p,
            &["scan", "--anchor", key, "--stateless", "--from", "-"],
            &input.to_string(),
        );
        assert!(
            ambiguous["findings"].as_array().unwrap().is_empty(),
            "{key}: {ambiguous}"
        );
        assert!(ambiguous.get("context").is_none() && ambiguous.get("follow").is_none());
    }
}
