use std::{fs, process::Command};
use tempfile::tempdir;

const PIPE: &str = r#"
class Session:
    def run(self):
        self.header()
        self.blocks()

    def reserve(self, key):
        return self.store.allocate(key)

    def header(self):
        meta.open(self.reserve("summary"))
        meta.flush()

    def blocks(self):
        for part in self.parts:
            part.open(self.reserve(part.id))
            part.flush()
"#;

#[test]
fn compare_sibling_stages_only_with_shared_operations() {
    let dir = tempdir().unwrap();
    let scan = |source: &str, args: &[&str]| {
        fs::write(dir.path().join("unit.py"), source).unwrap();
        let out = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(dir.path())
            .args(["scan", "--stateless", "--json"])
            .args(args)
            .output()
            .unwrap();
        assert!(out.status.success());
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        v["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["kind"] == "stage_pair")
            .cloned()
    };
    for args in [
        &[][..],
        &["--anchor", "unit.py#Session::run"],
        &["--anchor", "unit.py:4-5"],
    ] {
        let hit = scan(PIPE, args).expect("stage comparison");
        assert_eq!(hit["standing"], "question");
        for name in ["header", "blocks", "reserve", "flush"] {
            assert!(hit["summary"].as_str().unwrap().contains(name));
        }
    }
    for other in [
        PIPE.replace("part.flush()", "part.cancel()"),
        PIPE.replace("self.reserve(part", "other.reserve(part"),
        PIPE.replace("self.blocks()", "self.header()"),
        PIPE.replace("for part in self.parts:", "if self.ready:"),
        PIPE.replace("part.flush()", "later(lambda: part.flush())"),
    ] {
        assert!(scan(&other, &[]).is_none());
    }
}

#[test]
fn conditional_loops_need_a_path_check_before_fusion() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("paths.py"), "def walk(xs, fixed):\n    if fixed:\n        for x in xs:\n            emit(x)\n    else:\n        for x in xs:\n            emit(convert(x))\n").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(dir.path())
        .args(["scan", "--stateless", "--anchor", "paths.py#walk"])
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(
        text.contains("condition at line 2") && !text.contains("combining passes"),
        "{text}"
    );
}
