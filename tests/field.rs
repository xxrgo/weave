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
#[test]
fn compare_a_nested_stage_with_a_distant_helper_only_on_shared_origins() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("api.py"),
        "from itertools import islice as part\ndef stream(s,n):\n    yield list(part(s,n))\n",
    )
    .unwrap();
    fs::write(
        p.join("other.py"),
        "from unrelated import islice\ndef decoy(s,n): return list(islice(s,n))\n",
    )
    .unwrap();
    let query = || scan(p, "api.py#stream");
    assert_ne!(query()["kind"], "consumers");
    fs::write(
        p.join("tools.py"),
        "from itertools import islice\ndef prefix(data,limit): return list(islice(data,limit))\n",
    )
    .unwrap();
    let hit = query();
    assert_eq!(hit["kind"], "consumers", "{hit}");
    assert!(hit.to_string().contains("prefix"));
    assert!(!hit.to_string().contains("decoy"));
    assert_eq!(scan(p, "api.py:3")["kind"], "consumers");
    assert!(!p.join(".weave").exists());
    run(p, &["setup"], "");
    assert_eq!(query(), hit);
    for body in [
        "from itertools import islice\ndef prefix(islice,limit): return list(islice(data,limit))\n",
        "from itertools import islice\ndef prefix(data,limit): return list(islice(data,0,limit))\n",
        "from itertools import islice\nlist = custom\ndef prefix(data,limit): return list(islice(data,limit))\n",
    ] {
        fs::write(p.join("tools.py"), body).unwrap();
        assert_ne!(query()["kind"], "consumers");
    }
}
#[test]
fn proposal_compares_consumption_even_without_a_peer() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("api.py"),
        "def produce(s): yield from s\ndef read(s): return list(produce(s))\n",
    )
    .unwrap();
    let preview = |edit: &str| {
        run(
            p,
            &[
                "what-if",
                "--scan",
                "--anchor",
                "api.py#read",
                "--replace",
                "api.py",
            ],
            edit,
        )
    };
    let edit = "def produce(s): yield from s\ndef read(s): return produce(s)\n";
    let c = preview(edit);
    assert_eq!(c["challenges"][0]["reason"], "consumption_changed", "{c}");
    assert_ne!(
        preview(&edit.replace("return produce(s)", "return produce([])"))["challenges"][0]["reason"],
        "consumption_changed"
    );
}
#[test]
fn independent_options_survive_supersession_and_a_returned_assignment() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("api.py"),
        "def read(s): return s[0]\ndef quiet(s): return s\n",
    )
    .unwrap();
    fs::write(p.join("store.py"), "def build(s): return s[-1]\n").unwrap();
    fs::write(p.join("a.py"),"from store import build as create\ndef alt(s):\n    data = create(s)\n    result = data\n    return result\n").unwrap();
    fs::write(
        p.join("b.py"),
        "def build(s): return s[0]\ndef alt(s): return build(s)\n",
    )
    .unwrap();
    run(p, &["setup"], "");
    for (path, why) in [
        ("a.py:alt", "old"),
        ("b.py:alt", "size"),
        ("a.py:alt", "identity"),
    ] {
        run(
            p,
            &[
                "remember",
                "first row",
                "--at",
                "api.py:read",
                "--alternative",
                "index",
                "--alternative-at",
                path,
                "--watch-calls",
                "1",
                "--blocker",
                why,
                "--check",
                "swap keys",
            ],
            "",
        );
    }
    let hit = scan(p, "api.py#read");
    assert_eq!(hit["connections"].as_array().unwrap().len(), 2, "{hit}");
    fs::write(p.join("store.py"), "def build(s): return s[0]\n").unwrap();
    let changed = scan(p, "api.py#read");
    assert_eq!(changed["connections"][0]["standing"], "recheck");
    assert_eq!(changed["connections"][1]["standing"], "reported");
    assert!(scan(p, "api.py#quiet")["connections"].is_null());
}
#[test]
fn follow_explicit_reexport_and_receiver_alias_with_all_hops() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("store.py"),
        "class Reader:\n    def pick(self,s): return sorted(s)[0]\n",
    )
    .unwrap();
    fs::write(p.join("exports.py"), "from store import Reader as Source\n").unwrap();
    let body = "from exports import Source as Kind\ndef fetch(s):\n    original = Kind()\n    other = original\n    return other.pick(s)\n";
    fs::write(p.join("api.py"), body).unwrap();
    let hit = scan(p, "api.py#fetch");
    assert_eq!(hit["kind"], "demand", "{hit}");
    for role in ["construction", "receiver_alias", "reexport", "via_call"] {
        assert!(
            hit["evidence"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["role"] == role),
            "{hit}"
        );
    }
    for bad in [
        "other = unknown()",
        "other = original\n    original.pick = fake",
        "other = original\n    escape(other)",
    ] {
        fs::write(p.join("api.py"), body.replace("other = original", bad)).unwrap();
        assert_ne!(scan(p, "api.py#fetch")["kind"], "demand");
    }
}

#[test]
fn indexed_results_invite_a_smaller_call_without_claiming_what_the_extra_slot_means() {
    let d = tempdir().unwrap();
    let p = d.path();
    let entry = "import api as backend\ndef serve(items):\n    lookup = dict(backend.walk(items))\n    def get(key):\n        return lookup[key]\n    return get\n";
    fs::write(p.join("serve.py"), entry).unwrap();
    fs::write(p.join("compare.py"),"from api import walk as work\ndef compute(xs, origin):\n    part = work(xs,origin)\n    return len(part)\n").unwrap();
    let check = || scan(p, "serve.py#serve");
    let hit = check();
    assert!(
        hit["evidence"]
            .as_array()
            .unwrap()
            .iter()
            .any(|e| e["role"] == "key_read" && e["line"] == 5),
        "{hit}"
    );
    assert_eq!(hit["standing"], "question");
    for edit in [
        entry.replace("get(key)", "get(key,lookup)"),
        entry.replace("lookup[key]", "items[key]"),
        entry.replace("import api", "import foreign"),
        entry.replace("return lookup[key]", "lookup[key] = 0"),
    ] {
        fs::write(p.join("serve.py"), edit).unwrap();
        assert!(!check().to_string().contains("key_read"));
    }
}
#[test]
fn forwarding_callbacks_require_an_invocation_and_a_live_binding() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("policy.py"),
        "def choose(xs): return sorted(xs)[0]\n",
    )
    .unwrap();
    fs::write(p.join("run.py"),"from policy import choose as select\nfrom via import invoke\ndef run(xs): return invoke(xs,select)\n").unwrap();
    let body = "def invoke(data,fn):\n    value = fn(data)\n    return value\n";
    fs::write(p.join("via.py"), body).unwrap();
    let hit = scan(p, "run.py#run");
    assert!(hit.to_string().contains("callback_invocation"), "{hit}");
    assert!(hit.to_string().contains("forwarded_result"));
    for edit in ["lambda: fn(data)", "register(fn)", "fn"] {
        fs::write(p.join("via.py"), body.replace("fn(data)", edit)).unwrap();
        assert_ne!(scan(p, "run.py#run")["kind"], "demand");
    }
}

#[test]
fn challenge_the_actual_order_of_effects_even_when_the_return_is_unchanged() {
    let d = tempdir().unwrap();
    let p = d.path();
    let pre = "from events import notify, commit\ndef send(x):\n";
    let both = "    commit(x)\n    notify(x)\n";
    let check = |body: &str| {
        run(
            p,
            &[
                "what-if",
                "--scan",
                "--anchor",
                "client.py#send",
                "--replace",
                "client.py",
            ],
            &format!("{pre}{body}    return x\n"),
        )
    };
    fs::write(p.join("client.py"), format!("{pre}{both}    return x\n")).unwrap();
    let swapped = check("    notify(x)\n    commit(x)\n");
    assert_eq!(
        swapped["challenges"][0]["reason"], "effect_order_changed",
        "{swapped}"
    );
    assert_eq!(
        swapped["challenges"][0]["stages"].as_array().unwrap().len(),
        4
    );
    let dropped = check("    notify(x)\n");
    assert_eq!(dropped["challenges"][0]["reason"], "effect_removed");
    for bad in [
        "    notify(y)\n    commit(x)\n",
        "    if x: notify(x)\n    commit(x)\n",
        both,
    ] {
        assert!(check(bad)["challenges"][0]["stages"].is_null());
    }
}

#[test]
fn distinguish_selection_from_invocation_across_complete_bodies() {
    let d = tempdir().unwrap();
    let p = d.path();
    let strategy = "def select(xs,k):\n    for item in xs:\n        if item.key == k:\n            return item\n    return fallback[k]\n";
    let consume = "def run(xs,k,**opts):\n    for item in xs:\n        if item.key == k:\n            return item(**opts)\n    return fallback[k](**opts)\n";
    let query = |second: &str| {
        fs::write(p.join("f.py"), format!("{strategy}{second}")).unwrap();
        scan(p, "f.py#run")
    };
    let good = query(consume);
    assert_eq!(good["kind"], "selection_pair", "{good}");
    for edit in [
        consume.replace("==", "!="),
        consume.replace("fallback[k]", "fallback[0]"),
        consume.replace("return item", "touch(item)\n            return item"),
        consume.replace("item(**opts)", "item"),
    ] {
        assert_ne!(query(&edit)["kind"], "selection_pair");
    }
}
#[test]
fn compare_keyed_yields_without_promising_dispatch_or_aliasing() {
    let d = tempdir().unwrap();
    let p = d.path();
    let code = "class Group:\n    def short(self):\n        for k,v in self.rows():\n            yield k,v[0]\n    def full(self):\n        for k,v in self.rows():\n            yield k,list(v)\n    def export(self,flat):\n        if flat: return dict(self.short())\n        return dict(self.full())\n";
    fs::write(p.join("f.py"), code).unwrap();
    for a in ["f.py#Group::full", "f.py:9-10"] {
        let hit = scan(p, a);
        assert_eq!(hit["kind"], "representation", "{hit}");
        assert!(hit.to_string().contains("short") && hit.to_string().contains("full"));
    }
    fs::write(
        p.join("f.py"),
        code.replace("yield k,v[0]", "yield k,other[0]"),
    )
    .unwrap();
    assert_ne!(scan(p, "f.py#Group::full")["kind"], "representation");
}
#[test]
fn compare_fallbacks_only_when_the_bound_collection_is_revisited() {
    let d = tempdir().unwrap();
    let p = d.path();
    let source = "from lib import keys\ndef render(xs,rows):\n    xs=list(xs or keys())\n    for r in rows:\n        for k in xs: yield r,k\n";
    fs::write(p.join("a.py"), source).unwrap();
    fs::write(p.join("b.py"), source.replace("render", "export")).unwrap();
    assert_eq!(scan(p, "a.py#render")["kind"], "consumers");
    fs::write(
        p.join("b.py"),
        source
            .replace("render", "export")
            .replace("in xs:", "in rows:"),
    )
    .unwrap();
    assert_ne!(scan(p, "a.py#render")["kind"], "consumers");
}
#[test]
fn local_imports_belong_to_their_own_route() {
    let d = tempdir().unwrap();
    let p = d.path();
    let source = "from stats import summarize\ndef run(xs):\n    from lib import order\n    data = list(order(xs))\n    return summarize(data)\n";
    fs::write(p.join("a.py"), source).unwrap();
    fs::write(p.join("b.py"), source.replace("run", "export")).unwrap();
    assert_eq!(scan(p, "a.py#run")["kind"], "consumers");
    fs::write(
        p.join("b.py"),
        source
            .replace("run", "export")
            .replace("from lib", "from mock"),
    )
    .unwrap();
    assert_ne!(scan(p, "a.py#run")["kind"], "consumers");
}

#[test]
fn explicit_entry_gets_a_slot_at_capacity_without_bypassing_admission() {
    let d = tempdir().unwrap();
    let p = d.path();
    for i in 0..5 {
        fs::write(p.join(format!("a{i}.py")), "def decoy(s): return s\n").unwrap();
    }
    fs::create_dir(p.join("z")).unwrap();
    fs::write(
        p.join("z/last.py"),
        "def choose(items): return sorted(items)[0]\n",
    )
    .unwrap();
    let request = || {
        run(
            p,
            &["ask", "--anchor", "z/last.py#choose", "--max-files", "2"],
            "",
        )
    };
    let result = request();
    assert_eq!(result["status"], "partial", "{result}");
    assert_eq!(result["coverage"]["files"], 2);
    assert_eq!(result["findings"][0]["kind"], "demand", "{result}");
    run(p, &["setup"], "");
    let graph = fs::read(p.join(".weave/graph.v1")).unwrap();
    assert_eq!(request()["findings"], result["findings"]);
    assert_eq!(fs::read(p.join(".weave/graph.v1")).unwrap(), graph);
    fs::write(p.join("z/.weaveignore"), "last.py\n").unwrap();
    assert!(request()["findings"].as_array().unwrap().is_empty());
}

#[test]
fn bind_two_distinct_methods_to_a_shared_factory_not_a_common_spelling() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("entry.py"),"from lib import tool as make\ndef describe(item):\n    t = make(item)\n    a=t.kind()\n    b=t.info()\n    return a,b\n").unwrap();
    let body = "from lib import tool\ndef process(batch):\n    a=tool(batch[0]).kind()\n    b=tool(batch[-1]).info()\n    return a,b\n";
    fs::write(p.join("other.py"), body).unwrap();
    let hit = scan(p, "entry.py#describe");
    assert!(hit.to_string().contains("method_use"), "{hit}");
    for bad in [
        body.replace("lib", "foreign"),
        body.replace(".info()", ".kind()"),
        body.replace("tool(batch[-1])", "delegate(batch[-1])"),
    ] {
        fs::write(p.join("other.py"), bad).unwrap();
        assert!(
            !scan(p, "entry.py#describe")
                .to_string()
                .contains("method_use")
        );
    }
}
#[test]
fn distinguish_acquisition_failure_from_a_conditional_reraise_during_use() {
    let d = tempdir().unwrap();
    let p = d.path();
    let f = "def read(stream):\n    with acquire(stream) as rows:\n        for item in rows:\n            try:\n                item.validate()\n            except ValueError:\n                if ignore(item): continue\n                raise\n";
    fs::write(p.join("a.py"), f).unwrap();
    let hit = scan(p, "a.py#read");
    assert_eq!(hit["kind"], "recovery", "{hit}");
    fs::write(
        p.join("a.py"),
        f.replace("for item in rows", "for item in unrelated"),
    )
    .unwrap();
    assert_ne!(scan(p, "a.py#read")["kind"], "recovery");
}
#[test]
fn follow_stored_input_through_a_mapping_expansion_and_a_concrete_consumer() {
    let d = tempdir().unwrap();
    let p = d.path();
    let f = "class Builder:\n    def __init__(self, flags):\n        self.opts = flags or {}\n    def build(self):\n        values = {'enabled':True, **self.opts}\n        return create(values)\n";
    fs::write(p.join("a.py"), f).unwrap();
    let hit = scan(p, "a.py#Builder::build");
    assert!(hit.to_string().contains("mapping_expansion"), "{hit}");
    for changed in [
        f.replace("create(values)", "create(other)"),
        f.replace("**self.opts", "**self.other"),
        f.replace("return create", "values={}\n        return create"),
    ] {
        fs::write(p.join("a.py"), changed).unwrap();
        assert!(
            !scan(p, "a.py#Builder::build")
                .to_string()
                .contains("mapping_expansion")
        );
    }
}

#[test]
fn decorated_method_is_a_lexical_anchor_without_proving_dispatch() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("a.py"),"class X:\n    @classmethod\n    def read(cls, items): return sorted(items)[0]\nclass Y:\n    def read(self, items): return items\n").unwrap();
    let hit = scan(p, "a.py#X::read");
    assert_eq!(hit["evidence"][0]["line"], 3);
    assert!(scan(p, "a.py#Z::read").is_null());
}

#[test]
fn competing_roots_and_star_imports_stop_the_extra_hop() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("leaf.py"), "def policy(xs): return sorted(xs)[0]\n").unwrap();
    fs::write(
        p.join("use.py"),
        "from api import rank\ndef use(xs): return rank(xs)\n",
    )
    .unwrap();
    fs::create_dir(p.join("api")).unwrap();
    let facade = "from leaf import policy as rank\n";
    fs::write(p.join("api/__init__.py"), facade).unwrap();
    assert_eq!(scan(p, "use.py#use")["kind"], "demand");
    fs::write(
        p.join("api/__init__.py"),
        format!("{facade}from unknown import *\n"),
    )
    .unwrap();
    assert_ne!(scan(p, "use.py#use")["kind"], "demand");
    fs::write(p.join("api/__init__.py"), facade).unwrap();
    fs::write(p.join("api.py"), "pass\n").unwrap();
    assert_ne!(scan(p, "use.py#use")["kind"], "demand");
}

#[test]
fn linked_report_limit_diversifies_current_goals_and_closes_old_series() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("m.py"),"def work(x): return x\ndef first(x): return x\ndef second(x): return x\ndef third(x): return x\n").unwrap();
    run(p, &["setup"], "");
    let add = |goal: &str, candidate: &str| {
        run(
            p,
            &[
                "remember",
                goal,
                "--at",
                "m.py:work",
                "--alternative-at",
                candidate,
                "--check",
                "check",
            ],
            "",
        )
    };
    let prior = add("ordering", "m.py:first");
    for choice in ["m.py:first", "m.py:second", "m.py:third"] {
        add("cost", choice);
    }
    let hit = scan(p, "m.py#work");
    let links = hit["connections"].as_array().unwrap();
    assert_eq!(links.len(), 3);
    assert!(links.iter().any(|n| n["record_id"] == prior["id"]));
    let path = p.join("m.py");
    let source = fs::read_to_string(&path).unwrap();
    fs::write(
        &path,
        source
            .replace("second(x): return x", "second(x): return -x")
            .replace("third(x): return x", "third(x): return 0"),
    )
    .unwrap();
    let changed = scan(p, "m.py#work");
    let visible = changed["connections"].as_array().unwrap();
    assert_eq!(
        visible
            .iter()
            .filter(|c| c["standing"] == "recheck")
            .count(),
        2
    );
    assert_eq!(visible[2]["record_id"], prior["id"]);
    fs::write(&path, source).unwrap();
    run(
        p,
        &["remember", "cost", "--at", "m.py:work", "--check", "retire"],
        "",
    );
    add("cost", "m.py:second");
    assert_eq!(
        scan(p, "m.py#work")["connections"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
}

#[test]
fn names_bound_by_unpacking_and_context_managers_hide_imports() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(
        p.join("other.py"),
        "from lib import rows\ndef entries(xs): return list(rows(xs))\n",
    )
    .unwrap();
    for middle in [
        "rows, flags = xs\n    ",
        "with xs as rows:\n        ",
        "list, other = xs\n    ",
    ] {
        fs::write(
            p.join("use.py"),
            format!(
                "from lib import rows\ndef open_rows(xs):\n    {middle}return list(rows(xs))\n"
            ),
        )
        .unwrap();
        assert_ne!(scan(p, "use.py#open_rows")["kind"], "consumers");
    }
}
#[test]
fn a_materializer_alone_is_too_weak_to_pair_independent_work() {
    let d = tempdir().unwrap();
    let p = d.path();
    fs::write(p.join("left.py"),"from lib import rows\ndef prepare(xs):\n    data = list(rows(xs))\n    return assemble(data)\n").unwrap();
    fs::write(
        p.join("right.py"),
        "from lib import rows\ndef plan(xs):\n    data = list(rows(xs))\n    return render(data)\n",
    )
    .unwrap();
    assert_ne!(scan(p, "left.py#prepare")["kind"], "consumers");
}

#[test]
fn carry_omitted_defaults_and_the_import_to_a_downstream_failure_boundary() {
    let d = tempdir().unwrap();
    let p = d.path();
    let lib = "import host\ndef read(stream, policy=None):\n    with host.read(stream) as data:\n        for x in data:\n            try:\n                consume(x)\n            except LookupError:\n                if skip(x): continue\n                raise\n";
    fs::write(p.join("reader.py"), lib).unwrap();
    for source in [
        "import reader as provider\ndef visit(items): return provider.read(items)\n",
        "from reader import read as load\ndef visit(items): return load(items)\n",
    ] {
        fs::write(p.join("visit.py"), source).unwrap();
        let hit = scan(p, "visit.py#visit");
        assert_eq!(hit["kind"], "recovery", "{hit}");
        for role in [
            "import",
            "default_argument",
            "via_call",
            "acquire",
            "handler",
            "reraise",
        ] {
            assert!(hit.to_string().contains(role), "{hit}");
        }
        fs::write(p.join("reader.py"), lib.replace("policy=None", "policy")).unwrap();
        assert_ne!(scan(p, "visit.py#visit")["kind"], "recovery");
        fs::write(p.join("reader.py"), lib).unwrap();
        fs::write(
            p.join("visit.py"),
            source.replace("return ", "provider = load = None; return "),
        )
        .unwrap();
        assert_ne!(scan(p, "visit.py#visit")["kind"], "recovery");
    }
}
