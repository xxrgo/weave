use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn call(root: &Path, args: &[&str]) -> Value {
    let output = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).unwrap()
}
fn scan(p: &Path, at: &str) -> Value {
    call(p, &["scan", "--stateless", "--anchor", at])
}

#[test]
fn valid_defaults_and_native_conventions_keep_intact_cpp_methods() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("rail.hpp"),"struct Rail {\n  void offer(Options opts = {});\n  enum : std::uint8_t { East = 1, West = 2 };\n  void send(Options opts = {}) { publish(opts); }\n  int get() { return 9; }\n};\nlong CALLBACK notify(int a) { return 0; }\n").unwrap();
    for at in [
        "rail.hpp#Rail::get",
        "rail.hpp#Rail::send",
        "rail.hpp#notify",
    ] {
        let r = scan(p, at);
        assert_eq!(r["coverage"]["scope"]["entry"], "local_cpp", "{r}");
        assert_eq!(r["findings"][0]["evidence"][0]["path"], "rail.hpp");
    }
    fs::write(
        p.join("rail.hpp"),
        "void wrong() { send( ; }\nint fine(){ return 0; }",
    )
    .unwrap();
    let r = scan(p, "rail.hpp#wrong");
    assert_ne!(r["coverage"]["scope"]["entry"], "local_cpp");
    assert_eq!(
        scan(p, "rail.hpp#fine")["coverage"]["scope"]["entry"],
        "local_cpp"
    );
}

#[test]
fn both_preprocessor_outcomes_need_syntax_and_keep_independent_coordinates() {
    let d = tempdir().unwrap();
    let p = d.path();
    let src = "void Ship::load() {\n#if defined(FAST)\n  if (ok) { direct(); } else\n#endif\n  fallback();\n}\n";
    fs::write(p.join("ship.cpp"), src).unwrap();
    let first = scan(p, "ship.cpp#Ship::load");
    assert_eq!(
        first["coverage"]["scope"]["entry"], "conditional_cpp",
        "{first}"
    );
    let hit = &first["findings"][0];
    assert_eq!(hit["standing"], "question");
    assert_eq!(hit["kind"], "cpp_variants");
    assert!(hit["summary"].as_str().unwrap().contains("FAST"));
    assert!(
        hit["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["line"] == 3)
    );
    assert!(
        hit["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["line"] == 5)
    );
    assert_eq!(scan(p, "ship.cpp:3")["findings"][0]["kind"], "cpp_variants");
    assert!(!p.join(".weave").exists());
    call(p, &["setup"]);
    let prepared = call(p, &["scan", "--anchor", "ship.cpp#Ship::load"]);
    assert_eq!(first["findings"], prepared["findings"]);
    for invalid in [
        src.replace("direct();", "direct(;"),
        src.replace("fallback();", "fallback(;"),
        src.replace("FAST)", "FAST) && MORE"),
        src.replace("#endif", ""),
        format!("{src}\n{src}"),
    ] {
        fs::write(p.join("ship.cpp"), &invalid).unwrap();
        let next = call(p, &["scan", "--anchor", "ship.cpp#Ship::load"]);
        assert_ne!(
            next["findings"][0]["kind"], "cpp_variants",
            "{invalid} {next}"
        );
    }
    fs::write(p.join("ship.cpp"), src.replace("FAST", "PORTABLE")).unwrap();
    let after = call(p, &["scan", "--anchor", "ship.cpp#Ship::load"]);
    assert!(
        after["findings"][0]["summary"]
            .as_str()
            .unwrap()
            .contains("PORTABLE")
    );
    assert_ne!(after["snapshot"], first["snapshot"]);
}

#[test]
fn expanded_default_scope_keeps_the_privacy_filter_and_read_only_index() {
    let d = tempdir().unwrap();
    let p = d.path();
    for i in 0..3010 {
        fs::write(p.join(format!("n{i}.md")), "One line.\n").unwrap();
    }
    fs::write(
        p.join("wide.cpp"),
        format!("//{}\nint delta(){{return 1;}}\n", "x".repeat(1_050_000)),
    )
    .unwrap();
    fs::write(p.join("zz.py"), "def last(): return 7\n").unwrap();
    fs::write(
        p.join("local_fixture.py"),
        "api_key = 'example-long-private-test-key-abcde'\n",
    )
    .unwrap();
    let report = call(p, &["scan", "--stateless"]);
    assert_eq!(report["coverage"]["files"], 3012);
    assert_eq!(
        report["coverage"]["excluded"]["sensitive input excluded"],
        1
    );
    assert_eq!(
        scan(p, "wide.cpp#delta")["coverage"]["scope"]["entry"],
        "local_cpp"
    );
    call(p, &["setup", "--instructions"]);
    let path = p.join(".weave/graph.v1");
    let before = fs::read(&path).unwrap();
    fs::write(p.join("zz.py"), "def last(): return 14\n").unwrap();
    let r = call(p, &["scan", "--no-refresh", "--anchor", "zz.py#last"]);
    assert_eq!(r["mode"], "project");
    assert_eq!(r["snapshot"], scan(p, "zz.py#last")["snapshot"]);
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn native_test_bodies_are_distinct_from_declarations_and_production() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::create_dir(p.join("tests")).unwrap();
    fs::write(
        p.join("tests/track.cpp"),
        "// void lost() {}\nnamespace rail {\nvoid known(){ reload(); }\n}\n",
    )
    .unwrap();
    fs::write(
        p.join("bridge.hpp"),
        "namespace rail {\nstruct Box { int speed; };\nvoid fire(Box);\n}\n",
    )
    .unwrap();
    let original = scan(p, "tests/track.cpp#rail::known");
    assert_eq!(
        original["coverage"]["scope"]["entry"], "cpp_test",
        "{original}"
    );
    assert_eq!(original["findings"][0]["evidence"][0]["line"], 3);
    assert_eq!(
        original["findings"][0]["evidence"][0]["role"],
        "test_definition"
    );
    let typed = scan(p, "bridge.hpp#rail::Box");
    assert_eq!(typed["findings"][0]["evidence"][0]["line"], 2);
    assert_eq!(
        scan(p, "bridge.hpp#rail::fire")["findings"][0]["evidence"][0]["line"],
        3
    );
    let wide = call(p, &["scan", "--stateless"]);
    assert_eq!(wide["coverage"]["scope"]["declaration_files"], 1);
    assert_eq!(wide["coverage"]["scope"]["test_source_files"], 1);
    assert_eq!(wide["coverage"]["cpp"]["test_call_sites"], 1);
    assert_eq!(wide["coverage"]["cpp"]["test_definitions"], 1);
    fs::write(
        p.join("tests/track.cpp"),
        "void known(int a){}\nvoid known(float b){}\n",
    )
    .unwrap();
    assert_eq!(
        scan(p, "tests/track.cpp#known")["coverage"]["scope"]["entry"],
        "ambiguous"
    );
    assert!(
        scan(p, "tests/track.cpp#known")["findings"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        scan(p, "tests/track.cpp:2")["findings"][0]["evidence"][0]["line"],
        2
    );
}

#[test]
fn source_guard_evidence_keeps_line_numbers_and_avoids_overstating_bindings() {
    let d = tempdir().unwrap();
    let p = d.path();
    let code = "void Sender::submit() {\r\n  route(\r\n#if !defined(RADIO) // desktop only\r\n    1,\r\n#else\r\n    2,\r\n#endif\r\n    last);\r\n}\r\n";
    fs::write(p.join("sender.cpp"), code).unwrap();
    let r = scan(p, "sender.cpp#Sender::submit");
    let hit = &r["findings"][0];
    assert_eq!(hit["kind"], "cpp_variants", "{r}");
    let es = hit["evidence"].as_array().unwrap();
    assert!(
        es.iter()
            .any(|e| e["role"] == "when_absent" && e["line"] == 4)
    );
    assert!(
        es.iter()
            .any(|e| e["role"] == "when_defined" && e["line"] == 6)
    );
    for unsupported in [
        code.replace("1,", "broken(,"),
        code.replace("#else", "#elif X"),
        code.replace("!defined(RADIO)", "defined(A) || defined(B)"),
    ] {
        fs::write(p.join("sender.cpp"), unsupported).unwrap();
        assert_ne!(
            scan(p, "sender.cpp#Sender::submit")["findings"][0]["kind"],
            "cpp_variants"
        );
    }
}

#[test]
fn valid_native_shapes_never_mask_an_unrelated_parse_failure() {
    let d = tempdir().unwrap();
    let p = d.path();
    let code = "struct View { bool Model::*flag; };\nint read() { return 12; }\nbool keep(Row &r,int id){ return (r.id = id, true); }\n";
    fs::write(p.join("grid.cpp"), code).unwrap();
    assert_eq!(
        scan(p, "grid.cpp#read")["coverage"]["scope"]["entry"],
        "local_cpp"
    );
    assert_eq!(
        scan(p, "grid.cpp#keep")["coverage"]["scope"]["entry"],
        "local_cpp"
    );
    fs::write(p.join("grid.cpp"), code.replace("id, true", "id,, true")).unwrap();
    assert_ne!(
        scan(p, "grid.cpp#keep")["coverage"]["scope"]["entry"],
        "local_cpp"
    );
}
