//! Structured inputs, no executable search path or external project services.
use serde_json::Value;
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
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn scan(p: &Path, entry: &str) -> Value {
    run(p, &["scan", "--anchor", entry, "--limit", "1"], "")["findings"][0].clone()
}

fn has(hit: &Value, role: &str) -> bool {
    hit["evidence"]
        .as_array()
        .is_some_and(|e| e.iter().any(|item| item["role"] == role))
}
fn question(p: &Path, a: &str) -> Value {
    run(p, &["scan", "--stateless", "--anchor", a], "")["findings"][0].clone()
}

#[test]
fn distinguish_same_owner_multi_recipient_work_from_lookalikes() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::create_dir(p.join("events")).unwrap();
    fs::write(p.join("common.hpp"),"class View { Driver *sound; Cache *catalog; Item* current(); Item* source(); void move(); void changed(); void tick(); };\n").unwrap();
    fs::write(
        p.join("events/key.cpp"),
        r#"#include "../common.hpp"
Item *View::current() { return cursor; }
void View::changed() {
 auto *row = current();
 if (row) catalog->send(*row);
}
void View::move() { changed(); }
"#,
    )
    .unwrap();
    fs::write(p.join("bridge.cpp"),"#include \"common.hpp\"\nItem *View::source(){ if (remote) return alternate(); return current(); }\n").unwrap();
    let tick = "#include \"common.hpp\"\nvoid View::tick(){\n auto *active = other ? pick() : source();\n if (active) sound->play(*active);\n}\n";
    fs::write(p.join("paint.cpp"), tick).unwrap();
    fs::write(
        p.join("sound.cpp"),
        "void Driver::play(Item v){ start(v); }\n",
    )
    .unwrap();
    let a = "events/key.cpp#View::move";
    let first = question(p, a);
    assert_eq!(first["kind"], "dispatch_pair", "{first}");
    for role in [
        "via_call",
        "forwarded_value",
        "producer",
        "peer_call",
        "consumer_call",
    ] {
        assert!(has(&first, role), "{first}");
    }
    assert!(has(&question(p, "paint.cpp:4"), "span"));
    assert!(has(
        &question(p, "sound.cpp#Driver::play"),
        "receiver_field"
    ));
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], "");
    assert_eq!(scan(p, a), first);
    for bad in [
        tick.replace("View::", "Other::"),
        tick.replace("common.hpp", "missing.hpp"),
        tick.replace("*active);", "*unrelated);"),
        tick.replace(" if (active)", " active=other;\n if (active)"),
        tick.replace(
            " if (active) sound->play(*active);",
            " subscribe([&](){ sound->play(*active); });",
        ),
        tick.replace("source()", "other_source()"),
    ] {
        fs::write(p.join("paint.cpp"), bad).unwrap();
        let changed = scan(p, a);
        assert_ne!(changed["kind"], "dispatch_pair", "{changed}");
        assert_eq!(changed, question(p, a));
    }
}
#[test]
fn report_order_reconstruction_with_consumers_and_preserve_the_input() {
    let d = tempdir().unwrap();
    let p = d.path();
    let src = r#"fn order(s: &State) -> Vec<usize> {
 let mut data = s.rows.iter().rev().filter(|r| r.live).collect::<Vec<_>>();
 data.sort_by_key(|r| bucket(r,s));
 data.into_iter().map(|r| r.key).collect()
}
fn extend(s: &State, b: usize) {
 let all=order(s);
 use_order(all,b);
}
fn handle(s: &State) {
 let rows=order(s);
 extend(s,rows[0]);
}
"#;
    fs::write(p.join("ops.rs"), src).unwrap();
    for a in ["ops.rs#order", "ops.rs#handle", "ops.rs#extend", "ops.rs:3"] {
        let hit = question(p, a);
        assert_eq!(hit["kind"], "repeated_order", "{a} {hit}");
        for role in [
            "ordering",
            "projection",
            "second_call",
            "via_call",
            "first_call",
        ] {
            assert!(has(&hit, role), "{hit}")
        }
    }
    fs::write(
        p.join("ops.rs"),
        src.replace("let all=order(s);", "let all=other(s);"),
    )
    .unwrap();
    assert_ne!(question(p, "ops.rs#order")["kind"], "repeated_order");
}
#[test]
fn repeat_filtering_requires_key_and_outer_value_in_the_predicate() {
    let d = tempdir().unwrap();
    let p = d.path();
    let src = "fn list(rows: &[Entry]) {\n for (group, head) in headings().into_iter().enumerate() {\n let part=rows.iter().filter(|x| category(x) == group).collect::<Vec<_>>();\n show(head,part);\n }\n}\n";
    fs::write(p.join("rows.rs"), src).unwrap();
    assert_eq!(question(p, "rows.rs#list")["kind"], "partitions");
    fs::write(p.join("rows.rs"), src.replace("== group", "== selected")).unwrap();
    assert_ne!(question(p, "rows.rs#list")["kind"], "partitions");
}
#[test]
fn unavailable_diagnostic_discloses_no_sensitive_payload_or_location() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("x.rs"),
        "fn hidden() {\n let password=\"SECRET_CANARY\";\n}\n",
    )
    .unwrap();
    fs::write(p.join("next.rs"), "fn live() {}\n").unwrap();
    for a in ["x.rs#hidden", "x.rs:1"] {
        let hit = run(p, &["scan", "--stateless", "--anchor", a], "");
        assert!(hit["findings"].as_array().unwrap().is_empty());
        assert!(
            hit["coverage"]["reasons"]
                .to_string()
                .contains("selected source withheld"),
            "{hit}"
        );
        assert!(!hit.to_string().contains("SECRET_CANARY"));
    }
    assert!(
        !run(p, &["scan", "--anchor", "next.rs#live"], "")
            .to_string()
            .contains("selected source withheld")
    );
}
#[test]
fn config_and_result_chain_are_distinct_from_runtime_api_support() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::create_dir(p.join("src")).unwrap();
    let cfg = r#"{"compilerOptions":{"target":"ES2020","lib":["ES2020","DOM"]},"include":["src"]}"#;
    fs::write(p.join("tsconfig.json"), cfg).unwrap();
    let src = "const history = () => values.filter(ok).map(toRow);\nconst decoded = () => { const x=history(); return x; };\nexport function last(){ return decoded().at(-1); }\n";
    fs::write(p.join("src/view.ts"), src).unwrap();
    let a = "src/view.ts:3";
    let hit = question(p, a);
    assert_eq!(hit["kind"], "runtime_surface", "{hit}");
    for role in [
        "library_setting",
        "api_call",
        "array_origin",
        "returned_value",
    ] {
        assert!(has(&hit, role), "{hit}");
    }
    let proposal = cfg.replace("\"DOM\"", "\"DOM\",\"ES2022.Array\"");
    let preview = run(
        p,
        &[
            "what-if",
            "--scan",
            "--anchor",
            a,
            "--replace",
            "tsconfig.json",
        ],
        &proposal,
    );
    assert_eq!(
        preview["challenges"][0]["reason"], "declarations_changed",
        "{preview}"
    );
    assert_eq!(fs::read_to_string(p.join("tsconfig.json")).unwrap(), cfg);
    fs::write(
        p.join("src/view.ts"),
        src.replace("values.filter(ok).map(toRow)", "custom"),
    )
    .unwrap();
    assert_ne!(question(p, a)["kind"], "runtime_surface");
    fs::write(p.join("src/view.ts"), src).unwrap();
    fs::write(p.join("src/tsconfig.json"), proposal).unwrap();
    assert_ne!(question(p, a)["kind"], "runtime_surface");
}

#[test]
fn separate_typed_recipients_do_not_prove_shared_identity() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(
        p.join("view.hpp"),
        "class View { Driver *driver; Index *idx; void update(); void notify(); };\n",
    )
    .unwrap();
    let x = "#include \"view.hpp\"\nvoid View::update(){ const Record *r=selected(); if (r) driver->post(*r,2); }\n";
    let y = "#include \"view.hpp\"\nvoid View::notify(){ const Record *s=alternate(); if (s) idx->post(*s); }\n";
    fs::write(p.join("a.cpp"), x).unwrap();
    fs::write(p.join("b.cpp"), y).unwrap();
    let ty = "void Driver::post(const Record &r,int n){go(r,n);}\nvoid Index::post(const Record &r){cache(r);}\n";
    fs::write(p.join("ops.cpp"), ty).unwrap();
    for a in ["a.cpp#View::update", "b.cpp:2", "ops.cpp#Driver::post"] {
        let hit = question(p, a);
        assert_eq!(hit["kind"], "typed_recipients", "{hit}");
        assert!(hit["objection"].as_str().unwrap().contains("identity"));
        assert!(!has(&hit, "producer"));
    }
    fs::write(
        p.join("ops.cpp"),
        ty.replace("Index::post(const Record", "Index::post(const Alternate"),
    )
    .unwrap();
    assert_ne!(
        question(p, "a.cpp#View::update")["kind"],
        "typed_recipients"
    );
    fs::write(p.join("ops.cpp"), ty).unwrap();
    for bad in [
        y.replace("alternate()", "nullptr"),
        y.replace("idx->post(*s)", "idx->post(other)"),
        y.replace("const Record", "const Other"),
        y.replace("if (s)", "s = replacement();if (s)"),
    ] {
        fs::write(p.join("b.cpp"), bad).unwrap();
        assert_ne!(
            question(p, "a.cpp#View::update")["kind"],
            "typed_recipients"
        );
    }
}

#[test]
fn a_guarded_second_container_write_needs_a_failure_check() {
    let t = tempdir().unwrap();
    let p = t.path();
    let code = r#"void add(Key k){
 values.push_back(k);
 auto undo=[](std::vector<Key>* p){ p->pop_back(); };
 std::unique_ptr<std::vector<Key>,decltype(undo)> guard{&values,undo};
 names.emplace_back(k);
 guard.release();
}"#;
    fs::write(p.join("a.cpp"), code).unwrap();
    let hit = question(p, "a.cpp:5");
    assert_eq!(hit["kind"], "rollback", "{hit}");
    assert!(has(&hit, "cleanup") && has(&hit, "release"));
    for bad in [
        code.replace("&values", "&other"),
        code.replace("pop_back", "clear"),
        code.replace("guard.release", "shadow.release"),
        code.replace("names.emplace", "values.emplace"),
    ] {
        fs::write(p.join("a.cpp"), bad).unwrap();
        assert_ne!(question(p, "a.cpp:5")["kind"], "rollback");
    }
}
#[test]
fn asynchronous_steps_reuse_the_prior_outcome_and_can_stop_on_failure() {
    let t = tempdir().unwrap();
    let p = t.path();
    let src = "export async function transform(source,steps){\n let result=source;\n for (const f of steps){\n result=await f(result);\n }\n return result;\n}\n";
    fs::write(p.join("m.ts"), src).unwrap();
    for a in ["m.ts#transform", "m.ts:4"] {
        let hit = question(p, a);
        assert_eq!(hit["kind"], "serial_callback", "{hit}");
        assert!(has(&hit, "callback_invocation"));
    }
    for variant in [
        src.replace("await f(result)", "await f(source)"),
        src.replace("result=await", "source=await"),
        src.replace("await f(result)", "register(f)"),
        src.replace("return result", "return source"),
    ] {
        fs::write(p.join("m.ts"), variant).unwrap();
        assert_ne!(question(p, "m.ts:4")["kind"], "serial_callback");
    }
}
#[test]
fn seek_the_other_ordering_policy_only_when_inputs_and_use_agree() {
    let t = tempdir().unwrap();
    let p = t.path();
    let raw = "fn plan(rows: Vec<i32>,key:fn(&i32)->i32) -> std::vec::IntoIter<i32> {\n let mut v=Vec::from_iter(rows);\n v.sort_by_key(key);\n v.into_iter()\n}\n";
    let peer = raw
        .replace("plan", "other")
        .replace("sort_by_key", "sort_by_cached_key");
    fs::write(p.join("a.rs"), raw).unwrap();
    fs::write(p.join("b.rs"), &peer).unwrap();
    let hit = question(p, "a.rs#plan");
    assert_eq!(hit["kind"], "ordering_policy", "{hit}");
    assert!(has(&hit, "alternative_definition"));
    for bad in [
        peer.replace("from_iter(rows)", "from_iter(other)"),
        peer.replace("v.into_iter()", "x.into_iter()"),
        peer.replace("cached_key(key)", "cached_key(other_key)"),
    ] {
        fs::write(p.join("b.rs"), bad).unwrap();
        assert_ne!(question(p, "a.rs#plan")["kind"], "ordering_policy");
    }
}
#[test]
fn a_changed_recipient_keeps_the_untouched_recipient_as_an_objection() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(
        p.join("view.hpp"),
        "class View {Driver *sound; Stats *counts; void tick(); void change();};",
    )
    .unwrap();
    fs::write(p.join("ui.cpp"),"#include \"view.hpp\"\nvoid View::tick(){const Row *r=active();sound->play(*r);}\nvoid View::change(){const Row *r=chosen();counts->play(*r);}\n").unwrap();
    fs::write(
        p.join("a.cpp"),
        "void Driver::play(const Row &r){open(r);}\n",
    )
    .unwrap();
    fs::write(
        p.join("b.cpp"),
        "void Stats::play(const Row &r){write(r);}\n",
    )
    .unwrap();
    let preview = run(
        p,
        &[
            "what-if",
            "--scan",
            "--stateless",
            "--anchor",
            "a.cpp#Driver::play",
            "--replace",
            "a.cpp",
        ],
        "void Driver::play(const Row &r){if (ready()) open(r);}\n",
    );
    let c = &preview["challenges"][0];
    assert_eq!(c["reason"], "other_recipient", "{preview}");
    assert_eq!(c["stages"][1]["path"], "b.cpp");
    assert!(!p.join(".weave").exists());
}

#[test]
fn read_lifetime_stops_at_rebinding_and_the_original_model_must_reach_the_helper() {
    let d = tempdir().unwrap();
    let p = d.path();
    let body = r#"fn sorted(s: &State) -> Vec<Id> {
 let mut rows = s.data.iter().collect::<Vec<_>>();
 rows.sort_by_key(|x| x.bucket);
 rows.into_iter().map(|x| x.id).collect()
}
fn focus(obj:&App, value:Id){
 let state = obj.values.borrow();
 let all=sorted(&state);
 x(all,value);
}
fn click(ui:&App, other:&App){
 let data = ui.values.borrow();
 let keys = sorted(&data);
 focus(ui, keys[0]);
}
"#;
    let check = |code: &str| {
        fs::write(p.join("ops.rs"), code).unwrap();
        question(p, "ops.rs#sorted")
    };
    assert_eq!(check(body)["kind"], "repeated_order");
    for wrong in [
        body.replace("obj.values", "obj.history"),
        body.replace("focus(ui,", "focus(other,"),
        body.replace(" focus(ui,", " let ui=other;\n focus(ui,"),
        body.replace(" let all=", " let state=another();\n let all="),
        body.replace(" focus(ui, keys[0]);", " register(|| focus(ui, keys[0]));"),
        body.replace("rows.sort_by_key", "unrelated.sort_by_key"),
    ] {
        let hit = check(&wrong);
        assert_ne!(hit["kind"], "repeated_order", "{hit}");
    }
}
#[test]
fn ts_config_comments_exclusions_and_custom_receivers() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::create_dir(p.join("code")).unwrap();
    let cfg = "{\n // config for modules\n \"compilerOptions\": { \"lib\": [\"ES2019\",], },\n \"include\":[\"code/**/*.ts\"], \"exclude\":[\"generated\"],\n}";
    let path = p.join("code/ops.ts");
    fs::write(p.join("tsconfig.json"), cfg).unwrap();
    let src = "export function read(xs: readonly number[]) { return xs.toSorted(); }\n";
    fs::write(&path, src).unwrap();
    let entry = "code/ops.ts#read";
    let check = || question(p, entry);
    let hit = check();
    assert_eq!(hit["kind"], "runtime_surface", "{hit}");
    assert!(hit["summary"].as_str().unwrap().contains("ES2023.Array"));
    for wrong in [
        "export function read(xs: Registry) { return xs.toSorted(); }",
        "export function read(xs: Registry) { return 'xs.toSorted()'; }",
        "export function read(xs: Registry){ const a=custom(); return a.at(-1); }",
    ] {
        fs::write(&path, wrong).unwrap();
        assert_ne!(check()["kind"], "runtime_surface");
    }
    fs::write(&path, src).unwrap();
    for conf in [
        cfg.replace("ES2019", "ES2023"),
        cfg.replace("generated", "code"),
        cfg.replace("code/**/*.ts", "other/**/*.ts"),
        cfg.replace("ES2019", "ES2023.Array"),
        cfg.replace(
            " // config for modules",
            " \"extends\":\"./alternate.json\",",
        ),
    ] {
        fs::write(p.join("tsconfig.json"), &conf).unwrap();
        assert_ne!(check()["kind"], "runtime_surface", "{conf}");
    }
}
#[test]
fn history_follows_the_actual_receiver_and_only_reopens_its_own_check() {
    let t = tempdir().unwrap();
    let p = t.path();
    fs::write(
        p.join("view.hpp"),
        "class Board { Player *sound; Counter *counts; };",
    )
    .unwrap();
    fs::write(p.join("ui.cpp"),"#include \"view.hpp\"\nvoid Board::draw(){const Row *r=active();sound->take(*r);}\nvoid Board::step(){const Row *x=chosen();counts->take(*x);}\n").unwrap();
    fs::write(
        p.join("play.cpp"),
        "void Player::take(const Row &r){open(r);}\n",
    )
    .unwrap();
    fs::write(
        p.join("count.cpp"),
        "void Counter::take(const Row &r){record(r);}\n",
    )
    .unwrap();
    fs::write(
        p.join("quiet.cpp"),
        "void Idle::take(const Row &r){store(r);}\n",
    )
    .unwrap();
    let entry = "play.cpp#Player::take";
    assert_eq!(question(p, entry)["kind"], "typed_recipients");
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], "");
    for (goal, at) in [
        ("playback", "play.cpp:Player::take"),
        ("library", "count.cpp:Counter::take"),
    ] {
        run(
            p,
            &[
                "remember",
                goal,
                "--at",
                at,
                "--check",
                "burst and release",
                "--must-hold",
                goal,
            ],
            "",
        );
    }
    let before = fs::read(p.join(".weave/records.v1.json")).unwrap();
    assert_eq!(scan(p, entry)["connections"].as_array().unwrap().len(), 2);
    fs::write(
        p.join("count.cpp"),
        "void Counter::take(const Row &r){if(ready())record(r);}\n",
    )
    .unwrap();
    let linked = scan(p, entry);
    let states = linked["connections"].as_array().unwrap();
    assert_eq!(states.len(), 2);
    assert_eq!(states[0]["standing"], "recheck");
    assert_eq!(states[0]["foundations"]["intent"]["outcome"], "library");
    assert_eq!(states[1]["standing"], "reported");
    assert!(scan(p, "quiet.cpp#Idle::take")["connections"].is_null());
    assert!(question(p, entry)["connections"].is_null());
    assert_eq!(fs::read(p.join(".weave/records.v1.json")).unwrap(), before);
}

#[test]
fn replacing_the_ordering_algorithm_does_not_prove_the_second_build_disappeared() {
    let d = tempdir().unwrap();
    let p = d.path();
    let src = "fn indices(rows: &Rows) -> Vec<u32> {\n let mut v=rows.items.iter().collect::<Vec<_>>();\n v.sort_by_key(|r| r.x);\n v.into_iter().map(|r|r.id).collect()\n}\nfn select(m:&Model) {\n let data=m.src.borrow();\n let ids=indices(&data);\n process(ids);\n}\nfn action(x:&Model){\n let order=indices(&x.src.borrow());\n select(x);\n}\n";
    fs::write(p.join("ops.rs"), src).unwrap();
    let new = src.replace("v.sort_by_key(|r| r.x);", "classify(&mut v);");
    let preview = |body: &str| {
        run(
            p,
            &[
                "what-if",
                "--scan",
                "--anchor",
                "ops.rs#indices",
                "--replace",
                "ops.rs",
            ],
            body,
        )
    };
    let hit = preview(&new);
    assert_eq!(hit["challenges"][0]["reason"], "order_routes", "{hit}");
    assert!(
        hit["challenges"][0]["stages"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v["role"] == "proposed_second_call")
    );
    for variant in [
        new.replace("indices(&data)", "different(&data)"),
        new.replace("select(x)", "select(peer)"),
        new.replace("m.src.borrow()", "m.other.borrow()"),
        format!("{src}fn unrelated(){{ }}\n"),
    ] {
        assert_ne!(preview(&variant)["challenges"][0]["reason"], "order_routes");
    }
}
