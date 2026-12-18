//! An intermediate choice may give a read-only caller more information than
//! the public projection. Keep position, receiver and branch identity.
use serde_json::Value;
use std::{fs, path::Path, process::Command};

const JS: &str = r#"class Sheet {
  resolve(line) {
    if (line < 0) return null;
    return [line, line % 3];
  }
  lane(idx) {
    const hit = this.resolve(idx);
    if (hit === null) { return 0; }
    const [where, column] = hit;
    return column;
  }
  select(row) {
    const found = this.resolve(row);
    if (found !== null) {
      const [spot, slot] = found;
      this.cell = slot;
      this.page = spot;
    }
  }
}
"#;
const RS: &str = r#"struct Sheet { cell:u32, page:u32 }
impl Sheet {
    fn resolve(&self, row:u32) -> Option<(u32,u32)> {
        if row == 0 { return None; }
        Some((row,row%3))
    }
    fn lane(&self, idx:u32) -> u32 {
        let hit = self.resolve(idx);
        if let Some((_where, column)) = hit {
            return column;
        }
        0
    }
    fn select(&mut self, n:u32) {
        let found = self.resolve(n);
        if let Some((spot,slot)) = found {
            self.cell = slot;
            self.page = spot;
        }
    }
}
"#;

fn ask(p: &Path, file: &str, text: &str, anchor: &str) -> Value {
    fs::write(p.join(file), text).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env_clear()
        .env("PATH", "")
        .args([
            "scan",
            "--stateless",
            "--json",
            "--anchor",
            &format!("{file}#{anchor}"),
        ])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!p.join(".weave").exists());
    serde_json::from_slice::<Value>(&out.stdout).unwrap()["investigation"].clone()
}
fn check(q: &Value) -> bool {
    q["evidence"]
        .as_array()
        .is_some_and(|es| es.iter().any(|e| e["role"] == "shared_result"))
}
#[test]
fn independently_named_consumers_must_agree_on_the_result_position() {
    for (file, text) in [("edit.js", JS), ("edit.ts", JS), ("edit.rs", RS)] {
        let d = tempfile::tempdir().unwrap();
        for anchor in ["Sheet::lane", "Sheet::select", "Sheet::resolve"] {
            let q = ask(d.path(), file, text, anchor);
            assert!(check(&q), "{file} {anchor}: {q}");
            for (role, name) in [("matching_write", "cell"), ("other_write", "page")] {
                assert!(
                    q["evidence"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|e| e["role"] == role && e["symbol"] == name),
                    "{q}"
                );
            }
        }
    }
}
#[test]
fn list_holes_setters_and_changed_receivers_cannot_prove_alignment() {
    let d = tempfile::tempdir().unwrap();
    for bad in [
        JS.replace("[where, column]", "[, where, column]"),
        JS.replace("[spot, slot]", "[spot, , slot]"),
        JS.replace("[spot, slot]", "[...slot]"),
        JS.replace("this.resolve(row)", "source.resolve(row)"),
        JS.replace("this.cell = slot;", "this.cell += slot;"),
        JS.replace("this.cell = slot;", "this.page = slot;"),
        JS.replace("this.page = spot;", "this.page = slot;"),
        JS.replace("this.page = spot;", "self.page = spot;"),
        JS.replace("found !== null", "found === null"),
        JS.replace("hit === null", "idx === null"),
        JS.replace("return column;", "return where + column;"),
        JS.replace("resolve(line) {", "static resolve(line) {"),
        JS.replace("  select(row)", "  static select(row)"),
        JS.replace(
            "  lane(idx)",
            "  constructor() { this.resolve = other; }\n  lane(idx)",
        ),
        format!("{JS}\nSheet.prototype.resolve = other;\n"),
        JS.replace("return column;", "column = 7; return column;"),
        JS.replace("return [line, line % 3]", "return [line]"),
        JS.replace("return [line, line % 3]", "return [line, , line % 3]"),
        JS.replace(
            "  lane(idx)",
            "  constructor() { Object.assign(/* options */ this, other); }\n  lane(idx)",
        ),
        JS.replace(
            "  select(row)",
            "  ['resolve']() { return [7, 2]; }\n  select(row)",
        ),
        JS.replace(
            "  select(row)",
            "  'resolve'() { return [7, 2]; }\n  select(row)",
        ),
        JS.replace("  lane(idx)", "  resolve = other;\n  lane(idx)"),
        JS.replace(
            "  lane(idx)",
            "  constructor() { this[field] = other; }\n  lane(idx)",
        ),
        JS.replace(
            "  lane(idx)",
            "  constructor() { Object.assign(this, other); }\n  lane(idx)",
        ),
        JS.replace(
            "  lane(idx)",
            "  constructor() { Object.defineProperty(this, 'resolve', other); }\n  lane(idx)",
        ),
        JS.replace("  lane(idx)", "  async lane(idx)"),
        JS.replace(
            "  lane(idx)",
            "  constructor() { delete this.resolve; }\n  lane(idx)",
        ),
    ] {
        let q = ask(d.path(), "edit.ts", &bad, "Sheet::select");
        assert!(!check(&q), "{bad}\n{q}");
    }
}
#[test]
fn rust_unwraps_must_agree_on_the_same_variant_and_value() {
    let d = tempfile::tempdir().unwrap();
    for bad in [
        RS.replace("Some((spot,slot))", "Other((spot,slot))"),
        RS.replace("(_where, column)", "(_where, _, column)"),
        RS.replace("(_where, column)", "(_where, .., column)"),
        RS.replace("= found {", "= other {"),
        RS.replace("return column;", "return column+1;"),
        RS.replace("self.cell = slot;", "other.cell = slot;"),
        RS.replace("self.cell = slot;", "self.cell = spot;"),
        RS.replace("self.cell = slot;", "self.cell += slot;"),
        RS.replace("self.cell = slot;", "let slot = 3; self.cell = slot;"),
        RS.replace(
            "let found = self.resolve(n);",
            "let found = self.resolve(1);",
        ),
        RS.replace("fn select", "}\nimpl Other {\n    fn select"),
    ] {
        let q = ask(d.path(), "edit.rs", &bad, "Sheet::lane");
        assert!(!check(&q), "{bad}\n{q}");
    }
}
