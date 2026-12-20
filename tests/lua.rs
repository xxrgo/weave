//! Public pack contract, with no interpreter or service on PATH.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .env("PATH", "")
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn put(p: &Path, path: &str, code: &str) {
    let f = p.join(path);
    fs::create_dir_all(f.parent().unwrap()).unwrap();
    fs::write(f, code).unwrap();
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
            .any(|e| e["path"] == path && e["role"] == role)
    })
}
fn follows(r: &Value, at: &str) -> bool {
    r["follow"]
        .as_array()
        .is_some_and(|links| links.iter().any(|l| l["anchor"] == at))
}
const RANK: &str = "local M = {}\nlocal function first(xs)\n table.sort(xs)\n return xs[1]\nend\nfunction M.pick(xs)\n return first(xs)\nend\nreturn M\n";
const SCREEN: &str = "local ranking = require 'core.rank'\nlocal function show(xs)\n return ranking.pick(xs)\nend\nreturn show\n";
const AT: &str = "screen.lua#show";

#[test]
fn missing_and_excluded_local_imports_explain_the_stop_at_the_caller_only() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(
        p,
        "screen.lua",
        "local function show(xs)\n local r=require 'outside'\n return r.pick(xs)\nend",
    );
    put(p, "decoy.lua", RANK);
    for excluded in [false, true] {
        if excluded {
            put(p, ".weaveignore", "outside.lua\n");
            put(p, "outside.lua", RANK);
        }
        let r = scan(p, AT);
        let stop = &r["coverage"]["scope"]["stops"][0];
        assert_eq!(stop["reason"], "unavailable_import", "{r}");
        assert_eq!(stop["at"]["line"], 3);
        assert!(
            !r.to_string().contains("outside") && !has(&r, "ordering", "decoy.lua"),
            "{r}"
        );
    }
}

#[test]
fn local_scope_begins_at_the_declaration_even_on_a_single_line() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "rank.lua", RANK);
    for client in [
        "local function show(xs) return r.pick(xs) end;local r=require 'rank';return show",
        "local function show(xs) return low(xs) end;local function low(xs) table.sort(xs);return xs[1] end;return show",
        "local function show(xs) local x=r.pick(xs); local r=require 'rank'; return x end",
        "local function show(xs) return r.pick(xs) end;local r={};function r.pick(xs) table.sort(xs);return xs[1] end",
    ] {
        put(p, "screen.lua", client);
        let r = scan(p, AT);
        assert!(
            r["follow"]
                .as_array()
                .is_none_or(|a| a.iter().all(|l| l["relation"] != "callee")),
            "{client} {r}"
        );
    }
    put(
        p,
        "screen.lua",
        "local r=require 'rank';local function show(xs) return r.pick(xs) end;return show",
    );
    assert!(has(&scan(p, AT), "ordering", "rank.lua"));
}

#[test]
fn cached_module_aliases_and_self_writes_can_change_the_export() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "core/rank.lua", RANK);
    for update in [
        "local q=require 'core.rank'; q.pick=function(xs) return xs[1] end",
        "local q=require 'core.rank'; q.pick=alternate",
        "local function mock() local q=require('core.rank'); q.pick=other end; mock()",
    ] {
        put(
            p,
            "screen.lua",
            &SCREEN.replace(
                "local function show",
                &format!("{update}\nlocal function show"),
            ),
        );
        let r = scan(p, AT);
        assert!(
            !has(&r, "ordering", "core/rank.lua") && !follows(&r, "core/rank.lua#M::pick"),
            "{update} {r}"
        );
    }
    put(p, "screen.lua", SCREEN);
    put(
        p,
        "core/rank.lua",
        &RANK.replace(
            "return M",
            "function M:reset() self.pick=function(xs) return xs[1] end end; M:reset(); return M",
        ),
    );
    let r = scan(p, AT);
    assert!(
        !has(&r, "ordering", "core/rank.lua") && !follows(&r, "core/rank.lua#M::pick"),
        "{r}"
    );
}

#[test]
fn changing_an_unrelated_field_preserves_a_method_but_alternate_returns_and_duplicate_keys_do_not()
{
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "screen.lua", SCREEN);
    for change in [
        "M.version=1",
        "function M.reset() M.state={} end",
        "M.count=(M.count or 0)+1",
    ] {
        put(
            p,
            "core/rank.lua",
            &RANK.replace("return M", &format!("{change}\nreturn M")),
        );
        let r = scan(p, AT);
        assert!(has(&r, "ordering", "core/rank.lua"), "{change} {r}");
    }
    put(
        p,
        "core/rank.lua",
        &RANK.replace("return M", "return {pick=M.pick}"),
    );
    assert!(has(&scan(p, AT), "ordering", "core/rank.lua"));
    for change in [
        "if enabled then return other end\nreturn M",
        "return {pick=first,pick=false}",
        "return {pick=first,pick=M.pick}",
        "return {pick=M.pick, pick=function(xs) return xs[1] end}",
        "M.pick = 7\nreturn M",
        "M.pick = nil\nreturn M",
        "M.pick = obj.other\nreturn M",
    ] {
        put(p, "core/rank.lua", &RANK.replace("return M", change));
        let r = scan(p, AT);
        assert!(
            !has(&r, "ordering", "core/rank.lua") && r.get("follow").is_none(),
            "{change} {r}"
        );
    }
    put(p, "core/rank.lua", RANK);
    put(p,"screen.lua",&SCREEN.replace("return ranking","local function mock() ranking.pick=function(a) return a[1] end end\n mock()\n return ranking"));
    assert!(!has(&scan(p, AT), "ordering", "core/rank.lua"));
}

#[test]
fn pack_reaches_a_one_based_demand_through_a_literal_module_and_local_helper() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "screen.lua", SCREEN);
    put(p, "core/rank.lua", RANK);
    put(p, "other/rank.lua", &RANK.replace("table.sort(xs)", ""));
    put(p, "decoy.ts", "export function first(xs) {return xs[0];}");
    let r = scan(p, AT);
    assert_eq!(r["coverage"]["packs"]["lua"], 3, "{r}");
    assert_eq!(r["coverage"]["scope"]["packs"]["lua"], 1);
    for (role, path) in [
        ("ordering", "core/rank.lua"),
        ("demand", "core/rank.lua"),
        ("import", "screen.lua"),
        ("export", "core/rank.lua"),
        ("via_call", "screen.lua"),
        ("via_call", "core/rank.lua"),
    ] {
        assert!(has(&r, role, path), "{r}");
    }
    assert!(follows(&r, "core/rank.lua#M::pick"), "{r}");
    assert!(follows(&scan(p, "core/rank.lua#M.pick"), AT));
    assert!(has(&scan(p, "screen.lua:3"), "ordering", "core/rank.lua"));
    assert!(!p.join(".weave").exists());
    run(p, &["setup"]);
    let warm = || run(p, &["scan", "--anchor", AT]);
    assert_eq!(warm()["findings"], r["findings"]);
    put(p, "screen.lua", &SCREEN.replace("core.rank", "other.rank"));
    let moved = warm();
    assert!(
        follows(&moved, "other/rank.lua#M::pick") && !has(&moved, "ordering", "core/rank.lua"),
        "{moved}"
    );
    put(p, "screen.lua", SCREEN);
    put(p, "core/rank.lua", &RANK.replace("xs[1]", "xs[0]"));
    assert!(!has(&warm(), "demand", "core/rank.lua"));
    put(p, "core/rank.lua", RANK);
    assert_eq!(warm()["findings"], r["findings"]);
}

#[test]
fn ambiguity_shadowing_reassignment_and_dynamic_loading_never_pick_a_namesake() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "core/rank/init.lua", RANK);
    put(p, "screen.lua", SCREEN);
    assert!(follows(&scan(p, AT), "core/rank/init.lua#M::pick"));
    put(p, "core/rank.lua", RANK);
    let r = scan(p, AT);
    assert!(
        !has(&r, "ordering", "core/rank.lua") && !follows(&r, "core/rank/init.lua#M::pick"),
        "{r}"
    );
    fs::remove_file(p.join("core/rank/init.lua")).unwrap();
    for bad in [
        SCREEN.replace("show(xs)", "show(xs, ranking)"),
        SCREEN.replace("return ranking", "local ranking = other\n return ranking"),
        SCREEN.replace(
            "return ranking",
            "ranking.pick = alternate\n return ranking",
        ),
        SCREEN.replace("ranking.pick(xs)", "ranking:pick(xs)"),
        SCREEN.replace("require 'core.rank'", "require(name)"),
        SCREEN.replace("require 'core.rank'", "require('other.rank')"),
        format!("local require = stub\n{SCREEN}"),
        SCREEN.replace("local function", "ranking = mock\nlocal function"),
        SCREEN.replace(
            "return ranking.pick(xs)",
            "return function() return ranking.pick(xs) end",
        ),
    ] {
        put(p, "screen.lua", &bad);
        let r = scan(p, AT);
        assert!(
            !follows(&r, "core/rank.lua#M::pick") && !has(&r, "ordering", "core/rank.lua"),
            "{bad} {r}"
        );
    }
    put(p, "screen.lua", SCREEN);
    for s in [
        "return {}",
        "return setmetatable({}, {__index = M})",
        "M.pick = other\nreturn M",
        "return M, other",
        "return M\nend",
    ] {
        put(p, "core/rank.lua", &RANK.replace("return M", s));
        assert!(!follows(&scan(p, AT), "core/rank.lua#M::pick"), "{s}");
    }
}

#[test]
fn common_module_shapes_preserve_the_implementation_and_its_name() {
    let d = tempdir().unwrap();
    let p = d.path();
    let control = "local function low(xs) table.sort(xs); return xs[1] end\n";
    for (lib, anchor) in [
        (format!("{control}local M={{pick=low}}\nreturn M"), "low"),
        (
            format!("{control}local M={{}}\nM.pick = low\nreturn M"),
            "low",
        ),
        (
            "local M = {pick = function(xs) table.sort(xs); return xs[1] end}\nreturn M".into(),
            "M::pick",
        ),
        (
            "local M={}\nM.pick=function(xs) table.sort(xs); return xs[1] end\nreturn M".into(),
            "M::pick",
        ),
    ] {
        put(p, "rank.lua", &lib);
        for client in [
            "local r = require 'rank'\nlocal function show(xs) return r.pick(xs) end",
            "local function show(xs) local r=require('rank'); return r.pick(xs) end",
            "local pick = require('rank').pick\nlocal function show(xs) return pick(xs) end",
            "local function show(xs)\n local f = require('rank').pick\n return f(xs)\nend",
        ] {
            put(p, "screen.lua", client);
            let r = scan(p, AT);
            let to = format!("rank.lua#{anchor}");
            assert!(
                follows(&r, &to) && has(&r, "ordering", "rank.lua"),
                "{client} {lib} {r}"
            );
            assert!(follows(&scan(p, &to), AT), "{client} {lib}");
        }
    }
    put(
        p,
        "rank.lua",
        "return function(xs) table.sort(xs); return xs[1] end",
    );
    put(
        p,
        "screen.lua",
        "local low=require 'rank'\nlocal function show(xs) return low(xs) end",
    );
    let r = scan(p, AT);
    assert!(
        has(&r, "ordering", "rank.lua") && follows(&r, "rank.lua#return"),
        "{r}"
    );
}

#[test]
fn writes_to_a_table_or_its_alias_prevent_a_false_route() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "screen.lua", SCREEN);
    for change in [
        "local b = M; b.pick = function(xs) return xs[1] end",
        "function M.replace() M.pick = function(xs) return xs[1] end end\nM.replace()",
        "rawset(M, 'pick', function(xs) return xs[1] end)",
        "M['pick']=other",
        "M.pick=other",
        "M.pick=function(xs) return xs[1] end",
        "local alias=M; rawset(alias,'pick',other)",
    ] {
        put(
            p,
            "core/rank.lua",
            &RANK.replace("return M", &format!("{change}\nreturn M")),
        );
        let r = scan(p, AT);
        assert!(
            !follows(&r, "core/rank.lua#M::pick") && !has(&r, "ordering", "core/rank.lua"),
            "{change} {r}"
        );
    }
    put(p, "core/rank.lua", RANK);
    for change in [
        "local function mock() ranking.pick=function(xs) return xs[1] end end; mock()",
        "rawset(ranking, 'pick', replacement)",
        "local alias = ranking; alias.pick = replacement",
        "package.loaded['core.rank'] = mock",
    ] {
        put(
            p,
            "screen.lua",
            &SCREEN.replace(
                "local function show",
                &format!("{change}\nlocal function show"),
            ),
        );
        let r = scan(p, AT);
        assert!(
            !has(&r, "ordering", "core/rank.lua") && !follows(&r, "core/rank.lua#M::pick"),
            "{change} {r}"
        );
    }
}

#[test]
fn methods_use_the_selected_owner_and_the_correct_receiver_convention() {
    let d = tempdir().unwrap();
    let p = d.path();
    let src = "local A, B = {}, {}\nfunction A:cost(xs) table.sort(xs); return xs[1] end\nfunction B:cost(xs) return xs[1] end\nfunction A:quote(xs) return self:cost(xs) end\nfunction B:quote(xs) return self:cost(xs) end\nreturn A";
    put(p, "store.lua", src);
    let r = scan(p, "store.lua#A::quote");
    assert!(
        follows(&r, "store.lua#A::cost") && has(&r, "ordering", "store.lua"),
        "{r}"
    );
    assert!(!has(
        &scan(p, "store.lua#B::quote"),
        "ordering",
        "store.lua"
    ));
    assert!(!has(&scan(p, "store.lua#quote"), "ordering", "store.lua"));
    // Both calls enter A:cost with xs=nil, even if its body then raises.
    for text in ["self:cost()", "self:cost(nil)"] {
        put(p, "store.lua", &src.replace("self:cost(xs)", text));
        assert!(follows(&scan(p, "store.lua#A::quote"), "store.lua#A::cost"));
    }
    for text in ["self.cost(xs)", "other:cost(xs)", "self:cost(xs, xs)"] {
        put(p, "store.lua", &src.replace("self:cost(xs)", text));
        assert!(!follows(
            &scan(p, "store.lua#A::quote"),
            "store.lua#A::cost"
        ));
    }
}

#[test]
fn trailing_omissions_resolve_the_same_binding_as_explicit_nil() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let code = "local function apply_settings(a,b,c,d)\n return a and b and not c and not d\nend\nlocal function choose(entries)\n if not apply_settings(entries,true) then return false end\n return true\nend\nreturn choose";
    let from = "example.lua#choose";
    let to = "example.lua#apply_settings";
    put(
        p,
        "decoy.lua",
        "local function apply_settings(a,b) return false end",
    );
    put(
        p,
        "example.lua",
        &code.replace("entries,true", "entries,true,nil,nil"),
    );
    let explicit = scan(p, from);
    assert!(follows(&explicit, to));
    put(p, "example.lua", code);
    let short = scan(p, from);
    assert!(follows(&short, to), "{short}");
    assert_eq!(short["follow"][0]["relation"], "callee");
    assert_eq!(short["follow"][0]["from"]["line"], 5);
    assert!(!follows(&short, "decoy.lua#apply_settings"));
    assert!(follows(&scan(p, to), from));
    run(p, &["setup"]);
    let warm = |at| run(p, &["scan", "--anchor", at]);
    assert_eq!(warm(from)["follow"], short["follow"]);
    put(
        p,
        "example.lua",
        &code.replace("choose(entries)", "choose(entries,apply_settings)"),
    );
    assert!(!follows(&warm(from), to));
    put(p, "example.lua", code);
    assert!(follows(&warm(from), to));

    put(
        p,
        "core/rank.lua",
        &RANK.replace("pick(xs)", "pick(xs,mode)"),
    );
    put(p, "screen.lua", SCREEN);
    assert!(follows(&warm(AT), "core/rank.lua#M::pick"));
    put(p, "core/rank/init.lua", RANK);
    assert!(!has(&warm(AT), "ordering", "core/rank.lua"));
    assert!(!follows(&warm(AT), "core/rank/init.lua#M::pick"));
}

#[test]
fn lua_code_without_stored_credentials_is_rechecked_before_cache_reuse() {
    let dir = tempdir().unwrap();
    let p = dir.path();
    let src = concat!(
        "local function token(v) return v end\n",
        "if enabled then\n token=function(v)\n  return encode(v)\n end\nend\n",
        "local function submit(form)\n if not form then\n  return\n end\n",
        " local data={user=user,password=form.password}\n",
        " state.fields={user='',password=''}\n return send(data)\nend\nreturn submit",
    );
    put(p, "form.lua", src);
    let at = "form.lua#submit";
    assert_eq!(scan(p, at)["coverage"]["syntax_files"], 1);
    run(p, &["setup"]);
    let warm = || run(p, &["scan", "--anchor", at]);
    assert_eq!(warm()["coverage"]["syntax_files"], 1);
    for changed in [
        src.replace("form.password", "'PRIVATE_CANARY'"),
        src.replace("form.password", "form.password or 'PRIVATE_CANARY'"),
        src.replace("password=''", "password=''..'PRIVATE_CANARY'"),
        src.replace("password=''", "password='',token='PRIVATE_CANARY'"),
        src.replace("function(v)", "function(v) return 'PRIVATE_CANARY'"),
        src.replace("return encode(v)", "return 'PRIVATE_CANARY'"),
        src.replace("token=function(v)", "token=function(v) -- PRIVATE_CANARY"),
        src.replace("password=form.password", "password=PRIVATE_CANARY"),
        src.replace(
            "password=form.password",
            "password=form.password,secret=PRIVATE_CANARY",
        ),
        format!("{src}\nsecret='PRIVATE_CANARY'"),
        format!("local password='PRIVATE_CANARY'\n{src}"),
        format!("local\ttoken = [[PRIVATE_CANARY]]\n{src}"),
        format!("state.form.password = \"PRIVATE_CANARY\"\n{src}"),
        format!("form.password =\n 'PRIVATE_CANARY'\n{src}"),
        "password=form.password".into(),
        "token=function(v)".into(),
        "local data={password=PRIVATE_CANARY}".into(),
    ] {
        put(p, "form.lua", &changed);
        let r = warm();
        assert_eq!(
            r["coverage"]["excluded"]["sensitive input excluded"], 1,
            "{changed} {r}"
        );
        let bytes = fs::read(p.join(".weave/graph.v1")).unwrap();
        for denied in ["form.lua", "PRIVATE_CANARY"] {
            assert!(!r.to_string().contains(denied));
            assert!(!String::from_utf8_lossy(&bytes).contains(denied));
        }
    }
    put(p, "form.lua", src);
    assert_eq!(warm()["coverage"]["syntax_files"], 1);
}

#[test]
fn named_values_and_table_exports_keep_the_aliased_function() {
    let d = tempdir().unwrap();
    let p = d.path();
    let a = "local ranks=require('lib')\nlocal show=function(xs) return ranks.pick(xs) end\nreturn show\n";
    put(p, "screen.lua", a);
    put(
        p,
        "lib.lua",
        "local smallest = function(xs) table.sort(xs); return xs[1] end\nreturn {pick=smallest}",
    );
    let r = scan(p, AT);
    assert!(
        follows(&r, "lib.lua#smallest") && has(&r, "ordering", "lib.lua"),
        "{r}"
    );
    assert!(follows(&scan(p, "lib.lua#smallest"), AT));
    put(
        p,
        "lib.lua",
        "return { pick = function(xs) table.sort(xs); return xs[1] end }",
    );
    assert!(has(&scan(p, AT), "ordering", "lib.lua"));
    put(
        p,
        "lib.lua",
        "local function smallest(xs) table.sort(xs); return xs[1] end\nreturn smallest",
    );
    put(p, "screen.lua", &a.replace("ranks.pick", "ranks"));
    assert!(has(&scan(p, AT), "ordering", "lib.lua"));
}

#[test]
fn repeated_pairs_are_compared_only_for_distinct_inputs_and_an_actual_key_match() {
    let d = tempdir().unwrap();
    let p = d.path();
    let src = "local function pair(users, orders)\n for _, user in ipairs(users) do\n  for _, order in pairs(orders) do\n   if user.id == order.owner then send(user, order) end\n  end\n end\nend";
    put(p, "join.lua", src);
    let r = scan(p, "join.lua#pair");
    assert!(
        has(&r, "key_match", "join.lua") && has(&r, "outer_loop", "join.lua"),
        "{r}"
    );
    for bad in [
        src.replace("pairs(orders)", "pairs(user.orders)"),
        src.replace("user.id", "other.id"),
        src.replace("==", "~="),
    ] {
        put(p, "join.lua", &bad);
        assert!(
            !has(&scan(p, "join.lua#pair"), "key_match", "join.lua"),
            "{bad}"
        );
    }
}

#[test]
fn checkout_and_scoped_maps_keep_test_references_separate_from_production() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(
        p,
        "lua/core/rank.lua",
        "local M = {}\nfunction M.pick(xs) table.sort(xs); return xs[1] end\nreturn M",
    );
    put(
        p,
        "rank_spec.lua",
        "local r=require('core.rank')\ndescribe('rank', function()\n it('picks lowest',function()\n  assert.are.equal(1,r.pick({4,1}))\n end)\nend)",
    );
    let report = run(p, &["scan", "--stateless"]);
    assert!(has(&report, "assertion", "rank_spec.lua"), "{report}");
    let map = run(p, &["map", "--stateless", "--path", "lua/core/rank.lua"]);
    assert!(
        map["links"]
            .as_array()
            .unwrap()
            .iter()
            .any(|l| l["kind"] == "test" && l["to"] == "lua/core/rank.lua#M::pick"),
        "{map}"
    );
    put(
        p,
        "rank_spec.lua",
        "local r=require('core.rank')\nlocal function test_log() assert(true, r.pick({4,1})) end",
    );
    assert!(!has(
        &run(p, &["scan", "--stateless"]),
        "assertion",
        "rank_spec.lua"
    ));
}

#[test]
fn top_level_iterators_keep_their_chunk_without_any_named_functions() {
    let d = tempdir().unwrap();
    let p = d.path();
    for iter in ["ipairs", "pairs"] {
        put(
            p,
            "loop.lua",
            &format!("local xs = {{1,2}}\nfor _, v in {iter}(xs) do assert(v > 0) end\n"),
        );
        let r = scan(p, "loop.lua#chunk");
        assert_eq!(r["coverage"]["scope"]["intact"], 1, "{r}");
        assert_eq!(r["findings"][0]["evidence"][0]["symbol"], "chunk", "{r}");
        assert_eq!(r["findings"][0]["evidence"][0]["line"], 2, "{r}");
    }
    // Skipping loop analysis for the chunk would also avoid the crash.
    put(
        p,
        "loop.lua",
        "local xs, ys = {{id=1}}, {{id=1}}\n\
         for _, x in ipairs(xs) do\n\
           for _, y in pairs(ys) do\n\
             if x.id == y.id then print(x, y) end\n\
           end\n\
         end\n",
    );
    let r = scan(p, "loop.lua:4");
    for role in ["outer_loop", "inner_loop", "key_match"] {
        assert!(has(&r, role, "loop.lua"), "{r}");
    }
}

#[test]
fn a_script_keeps_loop_comparisons_on_their_declared_functions() {
    let d = tempdir().unwrap();
    let p = d.path();
    let at = "lookup.lua#one";
    let src = "local function one(id) return wrap(store.get(id)) end\n\
               local function several(ids)\n\
                 for _, key in ipairs(ids) do wrap(store.get(key)) end\n\
               end\n\
               one(1)\n";
    put(p, "lookup.lua", src);
    let r = scan(p, at);
    assert!(follows(&r, "lookup.lua#several"), "{r}");
    run(p, &["setup"]);
    let warm = || run(p, &["scan", "--anchor", at]);
    assert_eq!(warm()["findings"], r["findings"]);

    // A top-level loop has no input parameter, even if its collection
    // shares a name with the parameters of two preceding functions.
    put(
        p,
        "lookup.lua",
        "local function one(ids) return wrap(store.get(ids)) end\n\
         local function other(ids) return ids end\n\
         local ids = {1,2}\n\
         for _, key in ipairs(ids) do wrap(store.get(key)) end\n",
    );
    let changed = warm();
    assert!(has(&changed, "definition", "lookup.lua"), "{changed}");
    assert!(
        !has(&changed, "alternative_definition", "lookup.lua"),
        "{changed}"
    );
    assert_eq!(changed["findings"], scan(p, at)["findings"]);
}

#[test]
fn standalone_script_lines_and_nested_calls_have_their_own_scope() {
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "core/rank.lua", RANK);
    put(
        p,
        "main.lua",
        "local r=require 'core.rank'\nlocal xs={4,2}\nprint(r.pick(xs))\n",
    );
    let r = scan(p, "main.lua:3");
    assert!(
        has(&r, "ordering", "core/rank.lua") && follows(&r, "core/rank.lua#M::pick"),
        "{r}"
    );
    put(
        p,
        "main.lua",
        "local xs={4,2}\ntable.sort(xs)\nreturn xs[1]\n",
    );
    assert!(has(&scan(p, "main.lua:2"), "ordering", "main.lua"));
    put(
        p,
        "main.lua",
        "local r=require 'core.rank'\nlocal function unused(xs) return r.pick(xs) end\nprint('done')",
    );
    assert!(!has(&scan(p, "main.lua:3"), "ordering", "core/rank.lua"));
}

#[test]
fn a_foreign_sort_an_unrelated_table_and_an_extra_result_do_not_support_selection() {
    let d = tempdir().unwrap();
    let p = d.path();
    let rank = "local function pick(xs)\n table.sort(xs)\n return xs[1]\nend";
    for bad in [
        rank.replace("pick(xs)", "pick(xs,table)"),
        rank.replace("table.sort(xs)", "local table=custom;table.sort(xs)"),
        rank.replace("table.sort(xs)", "table.sort(other)"),
        rank.replace("return xs[1]", "return xs[1], xs"),
        rank.replace("return xs[1]", "return xs[0]"),
        rank.replace("table.sort(xs)", "-- table.sort(xs)"),
        rank.replace("table.sort(xs)", "local note = [=[table.sort(xs)]=]"),
        format!("local table = other\n{rank}"),
    ] {
        put(p, "rank.lua", &bad);
        let r = scan(p, "rank.lua#pick");
        assert!(!has(&r, "ordering", "rank.lua"), "{bad} {r}");
    }
}

#[test]
fn preview_and_measured_calls_recheck_module_identity() {
    use std::{io::Write, process::Stdio};
    let d = tempdir().unwrap();
    let p = d.path();
    put(p, "core/rank.lua", RANK);
    put(p, "other/rank.lua", &RANK.replace("table.sort(xs)", ""));
    put(p, "screen.lua", SCREEN);
    put(p, "change.txt", &SCREEN.replace("core.rank", "other.rank"));
    let trial = run(
        p,
        &[
            "what-if",
            "--stateless",
            "--scan",
            "--anchor",
            AT,
            "--replace",
            "screen.lua",
            "--with",
            "change.txt",
        ],
    );
    assert!(
        has(&trial["before"], "ordering", "core/rank.lua")
            && follows(&trial["after"], "other/rank.lua#M::pick"),
        "{trial}"
    );
    assert_eq!(fs::read_to_string(p.join("screen.lua")).unwrap(), SCREEN);
    let sample = |snapshot: &Value, at: &str| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_weave"))
            .current_dir(p)
            .env("PATH", "")
            .args(["scan", "--stateless", "--anchor", AT, "--observe", "--json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let input = serde_json::json!({"snapshot":snapshot,"via":"screen.lua:3","at":at,"calls":2});
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.to_string().as_bytes())
            .unwrap();
        child.wait_with_output().unwrap()
    };
    let snap = &scan(p, AT)["snapshot"];
    let primary = "core/rank.lua#M::pick";
    let other = "other/rank.lua#M::pick";
    let r = sample(snap, primary);
    assert!(r.status.success(), "{}", String::from_utf8_lossy(&r.stderr));
    assert!(!sample(snap, other).status.success());
    put(p, "screen.lua", &SCREEN.replace("core.rank", "other.rank"));
    assert!(!sample(snap, primary).status.success());
    let new = &scan(p, AT)["snapshot"];
    assert!(!sample(new, primary).status.success());
    assert!(sample(new, other).status.success());
}
