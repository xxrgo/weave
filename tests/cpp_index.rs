//! The same byte positions must explain totals, a map edge and a targeted scan.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn get(p: &Path, args: &[&str]) -> Value {
    let o = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        o.status.success(),
        "{args:?}: {}",
        String::from_utf8_lossy(&o.stderr)
    );
    serde_json::from_slice(&o.stdout).unwrap()
}
fn scan(p: &Path, at: &str) -> Value {
    get(p, &["scan", "--stateless", "--anchor", at])
}
fn rows<'a>(r: &'a Value, key: &str) -> &'a [Value] {
    r["cpp"][key]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
}
fn put(root: &Path, name: &str, s: &str) {
    let p = root.join(name);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, s).unwrap();
}
fn fixture(p: &Path) {
    put(
        p,
        "include/lib/queue.hpp",
        r#"#ifndef LIB_QUEUE
#define LIB_QUEUE
namespace shelf {
class Queue {
public:
  void send(int);
  void wait();
  static int make(int n, int tries = 2);
};
int size(int);
}
#endif
"#,
    );
    put(
        p,
        "src/queue.cpp",
        r#"#include "lib/queue.hpp"
namespace shelf {
namespace { int increment(int v) { return v+1; } }
int size(int n) { return increment(n); }
void Queue::wait() {}
void Queue::send(int value) {
  if(value) wait();
  cache.wait();
  // send(3);
}
int Queue::make(int n,int tries) {return size(n);}
}
"#,
    );
    put(p, "tests/fixture.hpp", "#include \"lib/queue.hpp\"\n");
    put(
        p,
        "tests/check.cpp",
        r#"#include "fixture.hpp"
using namespace shelf;
int main() {
  shelf::Queue channel;
  Harness desk;
  desk.run([&](int a){
     channel.send(a);
  });
  desk.expect(visible());
  desk.expect(equal(3,4));
  CHECK(size(7) == size(9));
  CHECK(Queue::make(4) != 3);
  if (ok) channel.wait();
  auto other = obtain();
  other.send(1);
  // channel.send(44);
  const char *unused="channel.send(13)";
}
"#,
    );
}
#[test]
fn native_status_and_map_count_actual_bodies_and_separate_test_evidence() {
    let t = tempdir().unwrap();
    let p = t.path();
    fixture(p);
    let m = get(p, &["map", "--stateless"]);
    assert!(!p.join(".weave").exists());
    let links = m["links"].as_array().unwrap();
    let edge = links
        .iter()
        .find(|v| {
            v["line"] == 7
                && v["from"].as_str().unwrap().starts_with("tests/check.cpp#")
                && v["to"].as_str().unwrap().ends_with("Queue::send")
        })
        .unwrap_or_else(|| panic!("{links:?}"));
    assert_eq!(edge["kind"], "test");
    assert_eq!(edge["cpp"]["deferred"], true);
    assert_eq!(edge["cpp"]["checks"][0]["line"], 9);
    let setup = get(p, &["setup"]);
    let status = get(p, &["status"]);
    assert_eq!(setup["coverage"]["cpp"], status["coverage"]["cpp"]);
    assert!(status["coverage"]["syntax_files"].as_u64().unwrap() >= 3);
    assert_eq!(status["functions"], 6);
    assert_eq!(status["coverage"]["cpp"]["test_definitions"], 1);
    assert_eq!(status["coverage"]["cpp"]["assertion_sites"], 4);
    assert!(status["calls"].as_u64().unwrap() >= 12);
    assert_eq!(status["calls"], status["coverage"]["cpp"]["call_sites"]);
    assert_eq!(get(p, &["map"])["links"], m["links"]);
}
#[test]
fn qualified_receiver_cross_file_defaults_checks_and_columns_are_recoverable() {
    let t = tempdir().unwrap();
    let p = t.path();
    fixture(p);
    let r = scan(p, "src/queue.cpp#Queue::send");
    let callers = rows(&r, "callers");
    assert_eq!(callers.len(), 1, "{r}");
    assert_eq!(callers[0]["line"], 7);
    assert_eq!(callers[0]["deferred"], true);
    assert_eq!(callers[0]["checks"][1]["line"], 10);
    assert_eq!(rows(&r, "callees").len(), 1);
    assert_eq!(rows(&r, "callees")[0]["line"], 7);
    assert_eq!(rows(&r, "callees")[0]["guarded"], true);
    let size = scan(p, "src/queue.cpp#shelf::size");
    let same = rows(&size, "callers")
        .iter()
        .filter(|v| v["from"] == "tests/check.cpp#main" && v["line"] == 11)
        .collect::<Vec<_>>();
    assert_eq!(same.len(), 2, "{size}");
    assert_ne!(same[0]["column"], same[1]["column"]);
    assert_eq!(same[0]["checks"][0]["kind"], "enclosing");
    assert!(
        rows(&size, "callees")[0]["to"]
            .as_str()
            .unwrap()
            .ends_with("increment")
    );
    let make = scan(p, "tests/check.cpp:12");
    assert_eq!(rows(&make, "callees").len(), 1, "{make}");
    assert!(
        rows(&make, "callees")[0]["to"]
            .as_str()
            .unwrap()
            .ends_with("Queue::make")
    );
    assert!(rows(&scan(p, "tests/check.cpp:15"), "callees").is_empty());
}
#[test]
fn overloads_inactive_branches_shadowed_receivers_and_changed_headers_stay_separate() {
    let t = tempdir().unwrap();
    let p = t.path();
    fixture(p);
    put(
        p,
        "over.cpp",
        "struct Q { void a(); void b(); void push(int); void push(float); };\nvoid Q::a() {}\nvoid Q::b() {}\nvoid Q::push(int x){a();}\nvoid Q::push(float f){b();}\nvoid run(Q &v){v.push(1);}\n#if 0\nvoid disabled(Q &q){q.a();}\n#endif\n",
    );
    let r = scan(p, "over.cpp#Q::push");
    assert_eq!(r["coverage"]["scope"]["entry"], "ambiguous");
    assert!(rows(&r, "callees").is_empty());
    assert_eq!(rows(&r, "overloads").len(), 2);
    assert_eq!(
        rows(&scan(p, "over.cpp:4"), "callees")[0]["to"],
        "over.cpp#Q::a"
    );
    assert_eq!(
        rows(&scan(p, "over.cpp:5"), "callees")[0]["to"],
        "over.cpp#Q::b"
    );
    assert!(rows(&scan(p, "over.cpp#run"), "callees").is_empty());
    let a = scan(p, "over.cpp#Q::a");
    assert_eq!(rows(&a, "callers").len(), 1, "{a}");
    put(
        p,
        "tests/block.cpp",
        "#include \"fixture.hpp\"\nvoid test_shadow(){ shelf::Queue q; { Other q; q.send(3); } }\n",
    );
    let target = "src/queue.cpp#Queue::send";
    get(p, &["setup"]);
    let before = get(p, &["scan", "--anchor", target]);
    assert_eq!(rows(&before, "callers").len(), 1);
    put(p, "tests/fixture.hpp", "#include \"foreign.hpp\"\n");
    let after = get(p, &["scan", "--anchor", target]);
    assert_ne!(before["snapshot"], after["snapshot"]);
    assert!(rows(&after, "callers").is_empty());
    assert_eq!(after["cpp"], scan(p, target)["cpp"]);
}

#[test]
fn field_receivers_come_from_the_visible_owner_and_respect_shadowing() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(
        p,
        "lib.hpp",
        "namespace rules { struct Policy { int rate(int); }; struct Reader { Policy config; void apply(); }; }\n",
    );
    put(
        p,
        "rules.cpp",
        r#"#include "lib.hpp"
namespace rules {
int Policy::rate(int n){return n;}
void Reader::apply(){
 if (!ready) return;
 config.rate(1);
 { Other config; config.rate(2); }
 { auto config = source(); config.rate(3); }
 this->config.rate(4);
}
}
"#,
    );
    let r = scan(p, "rules.cpp#Reader::apply");
    let lines = rows(&r, "callees")
        .iter()
        .map(|e| e["line"].as_u64().unwrap())
        .collect::<Vec<_>>();
    assert_eq!(lines, [6, 9], "{r}");
    assert_eq!(rows(&r, "callees")[0]["receiver_declaration"], "lib.hpp:1");
    assert_eq!(rows(&r, "callees")[0]["guarded"], true);
    assert_eq!(rows(&r, "callees")[0]["caller"], "rules::Reader::apply");
    put(
        p,
        "lib.hpp",
        "namespace rules { struct Policy { int rate(int); }; struct Reader { Other config; void apply(); }; }\n",
    );
    assert!(rows(&scan(p, "rules.cpp#Reader::apply"), "callees").is_empty());
}

#[test]
fn native_recovery_is_confined_to_specific_valid_cpp_shapes() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(
        p,
        "a.cpp",
        r#"int count(){return 0;}
enum : int { good=1 };
struct State { void restrict(){ count(); } };
int valid(bool b){ if (b) int val=1; return count(); }
bool member(Obj *p,Row &r){ return p && !(p->*r.member); }
int open(bool ok){ if(ok) io::File held(name, flags); return count(); }
"#,
    );
    for name in ["count", "valid", "member", "open", "State::restrict"] {
        let r = scan(p, &format!("a.cpp#{name}"));
        assert_eq!(r["coverage"]["scope"]["entry"], "local_cpp", "{r}");
    }
    assert_eq!(rows(&scan(p, "a.cpp#count"), "callers").len(), 3);
    put(
        p,
        "a.cpp",
        "void broken(bool b){ if(b) int wrong=; }\nvoid ok(){}\n",
    );
    assert_ne!(
        scan(p, "a.cpp#broken")["coverage"]["scope"]["entry"],
        "local_cpp"
    );
}

#[test]
fn never_link_a_macro_inactive_body_or_unrelated_overload_by_name() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(
        p,
        "f.cpp",
        "void load(int a) {}\nvoid run(){\n#if 0\nload(3);\n#endif\n}\n",
    );
    let r = scan(p, "f.cpp#run");
    assert!(rows(&r, "callees").is_empty());
    assert!(!r["follow"].to_string().contains("load"), "{r}");
    put(
        p,
        "f.cpp",
        "void load(int a) {}\n#define load(value) other(value)\nvoid run(){ load(9); }\n",
    );
    let r = scan(p, "f.cpp#run");
    assert!(rows(&r, "callees").is_empty());
    assert!(!r["follow"].to_string().contains("load"));
}

#[test]
fn inline_overload_survives_beside_a_forward_declared_template() {
    let t = tempdir().unwrap();
    let p = t.path();
    put(
        p,
        "lib.hpp",
        r#"namespace util {
inline void validate(bool ok, int n){}
template<class T> void validate(const Handle<T>& h, int n);
template<class T> void validate(const Handle<T>& h, int n){ verify(h); }
}
"#,
    );
    put(
        p,
        "view.cpp",
        "#include \"lib.hpp\"\nnamespace util {void draw(){validate(view!=nullptr,1);validate(get_handle(),2);}}",
    );
    let r = scan(p, "view.cpp#draw");
    assert!(rows(&r, "callees").is_empty(), "{r}");
    assert!(!r["follow"].to_string().contains("lib.hpp"));
    assert!(
        get(p, &["map", "--stateless"])["links"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn identical_build_region_is_evidence_not_a_claim_about_the_active_build() {
    let t = tempdir().unwrap();
    let p = t.path();
    put(
        p,
        "port.cpp",
        "#if defined(ON_CARD)\nvoid put(int n) {}\nvoid copy() { put(1); }\n#endif\n#if defined(OTHER)\nvoid unrelated() { put(2); }\n#endif\nvoid host(){put(3);}\n",
    );
    let r = scan(p, "port.cpp#put");
    assert_eq!(rows(&r, "callers").len(), 1, "{r}");
    let link = &rows(&r, "callers")[0];
    assert_eq!(link["line"], 3);
    assert_eq!(link["build_guard"], "defined(ON_CARD)");
    assert_eq!(link["guard_line"], 1);
    assert_eq!(
        get(p, &["map", "--stateless"])["links"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    put(
        p,
        "port.cpp",
        "#if 0\nvoid put(int n) {}\nvoid copy() { put(1); }\n#endif\n",
    );
    assert!(
        get(p, &["map", "--stateless"])["links"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        scan(p, "port.cpp#put")["follow"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );
}
#[test]
fn nested_platform_guards_check_the_cross_product_or_stay_incomplete() {
    let t = tempdir().unwrap();
    let p = t.path();
    let code = "void sample() {\n#if !defined(MOBILE)\n  if (preview) { draw(); }\n#ifdef DEVICE\n  else { upload(); }\n#endif\n#endif\n  done();\n}\n";
    put(p, "a.cpp", code);
    let r = scan(p, "a.cpp#sample");
    assert_eq!(r["coverage"]["scope"]["entry"], "conditional_cpp", "{r}");
    assert!(
        r["findings"][0]["summary"]
            .as_str()
            .unwrap()
            .contains("MOBILE")
    );
    assert!(
        r["findings"][0]["summary"]
            .as_str()
            .unwrap()
            .contains("DEVICE")
    );
    put(p, "a.cpp", &code.replace("upload();", "upload(;"));
    assert_ne!(
        scan(p, "a.cpp#sample")["coverage"]["scope"]["entry"],
        "conditional_cpp"
    );
}

#[test]
fn local_anonymous_function_competes_with_visible_public_and_const_ref_overloads() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(
        p,
        "names.hpp",
        "namespace n {struct Reader { float& dim(); float dim() const; void print(); }; int encode(const Path& p); }\n",
    );
    put(
        p,
        "api.cpp",
        "#include \"names.hpp\"\nnamespace n { int encode(const Path& p){return 1;}\nfloat& Reader::dim(){return value;}\nfloat Reader::dim() const {return 1;}\n}\n",
    );
    put(
        p,
        "actions.cpp",
        "#include \"names.hpp\"\nnamespace n { namespace { int encode(const Text& s){return 1;} int another(){return encode(value);} }\nvoid Reader::print(){use(dim());} }\n",
    );
    for anchor in ["actions.cpp#another", "actions.cpp#Reader::print"] {
        let q = scan(p, anchor);
        assert!(rows(&q, "callees").is_empty(), "{q}");
    }
    let both = scan(p, "api.cpp#Reader::dim");
    assert_eq!(rows(&both, "overloads").len(), 2, "{both}");
}

#[test]
fn conditional_tests_inline_sources_and_unresolved_sites_are_explicit() {
    let t = tempdir().unwrap();
    let p = t.path();
    put(p, "detail.inl", "void finish() {}\n");
    put(
        p,
        "code.cpp",
        "#include \"detail.inl\"\nvoid save(){finish(); remote().sync();}\n",
    );
    put(
        p,
        "tests/work.cpp",
        "int main(){\nint x=try_it(/*once=*/true);\nif(x) idle();\n#ifdef QUICK\nelse if (x==2) fast();\n#else\nelse if(x==3) fallback();\n#endif\nreturn x;\n}\n",
    );
    let r = scan(p, "code.cpp#save");
    assert_eq!(rows(&r, "callees")[0]["to"], "detail.inl#finish");
    assert!(
        rows(&r, "unresolved_sites")
            .iter()
            .any(|v| v["name"] == "sync")
    );
    let test = scan(p, "tests/work.cpp#main");
    assert_eq!(
        test["coverage"]["scope"]["entry"], "conditional_cpp",
        "{test}"
    );
    assert_eq!(test["findings"][0]["kind"], "cpp_variants");
    assert_eq!(test["coverage"]["cpp"]["unavailable"], 0);
    assert_eq!(test["coverage"]["cpp"]["variant_functions"], 1);
}
#[test]
fn a_missing_method_must_not_create_a_cross_file_target_without_visibility() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "in.cpp", "namespace a { void run(){ hop(); } }\n");
    put(p, "elsewhere.cpp", "namespace a { void hop(){} }\n");
    let r = scan(p, "in.cpp#run");
    assert!(rows(&r, "callees").is_empty());
    assert!(!r["follow"].to_string().contains("elsewhere"));
}

#[test]
fn callback_declarators_and_renamed_captures_shadow_only_their_own_scope() {
    let t = tempdir().unwrap();
    let p = t.path();
    for decl in [
        "int (*normalize)(int)",
        "int (&normalize)(int)",
        "int normalize(int)",
        "Callback normalize",
    ] {
        put(
            p,
            "f.cpp",
            &format!(
                "int normalize(int n){{return n+1;}}\nint run({decl}, int n){{return normalize(n);}}\nint plus(int n){{return normalize(n);}}\n"
            ),
        );
        let r = scan(p, "f.cpp#normalize");
        assert_eq!(rows(&r, "callers").len(), 1, "{decl} {r}");
        assert_eq!(rows(&r, "callers")[0]["caller"], "plus");
        assert!(rows(&scan(p, "f.cpp#run"), "callees").is_empty());
    }
    put(
        p,
        "f.cpp",
        "int normalize(int n){return n;}\nvoid demo(){ auto apply=[normalize=other](int n){return normalize(n);}; normalize(2); }\n",
    );
    let r = scan(p, "f.cpp#normalize");
    assert_eq!(rows(&r, "callers").len(), 1);
    assert_eq!(rows(&r, "callers")[0]["deferred"], false);
}

#[test]
fn capture_initializers_run_at_creation_and_nested_lambdas_keep_the_outer_context() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(
        p,
        "capture.cpp",
        r#"int init(){return 1;}
int later(int v){return v+1;}
auto get(){
    return [v=init()](){
        auto follow = [next=init()](){return later(next);};
        return later(v);
    };
}
auto same(){ return [init=init()](){ return init(); }; }
"#,
    );
    let report = scan(p, "capture.cpp#get");
    let sites = rows(&report, "callees")
        .iter()
        .map(|c| {
            (
                c["callee"].as_str().unwrap(),
                c["line"].as_u64().unwrap(),
                c["deferred"].as_bool().unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        sites,
        [
            ("init", 4, false),
            ("init", 5, true),
            ("later", 5, true),
            ("later", 6, true)
        ]
    );
    let same = scan(p, "capture.cpp#same");
    assert_eq!(rows(&same, "callees").len(), 1);
    assert_eq!(rows(&same, "callees")[0]["deferred"], false);
    let map = get(p, &["map", "--stateless"]);
    assert_eq!(map["coverage"]["cpp"]["deferred_calls"], 4);
    let captures = map["links"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|v| v["cpp"]["callee"] == "init" && v["cpp"]["deferred"] == false)
        .count();
    assert_eq!(captures, 2);
}
