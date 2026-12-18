//! Alternative implementations need a reason to compare and a reason
//! they might not be interchangeable. Names are deliberately unrelated.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;
fn run(p: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(p)
        .args(args)
        .arg("--json")
        .env("PATH", "")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}
fn scan(p: &Path, selector: &str) -> Value {
    run(p, &["scan", "--anchor", selector])
}
fn cites(r: &Value, symbol: &str, role: &str) -> bool {
    r["findings"][0]["evidence"]
        .as_array()
        .is_some_and(|v| v.iter().any(|e| e["symbol"] == symbol && e["role"] == role))
}
fn compare(r: &Value, name: &str, issue: &str) {
    let lead = &r["findings"][0];
    assert_eq!(lead["standing"], "question", "{r}");
    assert!(cites(r, name, "alternative_definition"), "{name}: {r}");
    assert!(
        lead["check"]
            .as_str()
            .unwrap()
            .to_lowercase()
            .contains(issue),
        "{lead}"
    );
    assert!(lead["evidence"].as_array().unwrap().len() <= 8);
    assert!(
        r["follow"].as_array().unwrap().iter().any(
            |e| e["relation"] == "alternative" && e["anchor"].as_str().unwrap().ends_with(name)
        ),
        "{r}"
    );
}
const STORE: &str = "def group(stops):\n    return {s['code']: s for s in stops}\n\ndef first(stops, desired):\n    for node in stops:\n        if node['code'] == desired:\n            return node\n    return None\n";
const CLI: &str = "from table import first\ndef visit(stops, parcels):\n    out=[]\n    for box in parcels:\n        row=first(stops,box.code)\n        out.append(row)\n    return out\ndef display(stops, parcels):return visit(stops,parcels)\n";
#[test]
fn a_prior_index_is_compared_on_the_linked_call_path_and_rechecks_separately() {
    let root = tempdir().unwrap();
    let p = root.path();
    fs::write(p.join("table.py"), STORE).unwrap();
    fs::write(p.join("client.py"), CLI).unwrap();
    for r in [
        run(p, &["scan", "--stateless"]),
        run(p, &["scan", "--metric", "time", "--path", "client.py"]),
        scan(p, "client.py#display"),
        scan(p, "client.py:5"),
        scan(p, "table.py#first"),
    ] {
        compare(&r, "group", "duplicate");
    }
    assert!(!p.join(".weave").exists());
    run(p, &["setup"]);
    for (at, reason) in [
        ("client.py:visit", "earliest stop wins"),
        ("table.py:group", "last stop wins"),
    ] {
        run(
            p,
            &[
                "remember",
                reason,
                "--at",
                at,
                "--blocker",
                reason,
                "--revisit",
                "keys are unique",
                "--check",
                "two stops with one code",
            ],
        );
    }
    let r = scan(p, "client.py#display");
    compare(&r, "group", "duplicate");
    assert!(cites(&r, "display", "via_call"));
    assert_eq!(
        r["findings"][0]["connections"].as_array().unwrap().len(),
        2,
        "{r}"
    );
    fs::write(
        p.join("table.py"),
        STORE.replace("for s in stops", "for s in stops  "),
    )
    .unwrap();
    let changed = scan(p, "client.py#display");
    let links = changed["findings"][0]["connections"].as_array().unwrap();
    assert_eq!(links[0]["standing"], "recheck");
    assert_eq!(links[1]["standing"], "reported");
    for bad in [
        STORE.replace("s['code']", "s['zone']"),
        STORE.replace("]: s for", "]: 1 for"),
        STORE.replace("in stops}", "in stops if s.active}"),
        STORE.replace("return node", "return node.name"),
        format!("{STORE}\ndef mismatch(stops): return {{x['code']: x for x in stops}}\n"),
    ] {
        fs::write(p.join("table.py"), bad).unwrap();
        let r = scan(p, "client.py#display");
        assert!(!cites(&r, "group", "alternative_definition"), "{r}");
        assert!(!r.to_string().contains("last stop wins"), "{r}");
    }
}

#[test]
fn batch_alternative_stays_beside_the_wait_and_keeps_its_objection() {
    let root = tempdir().unwrap();
    let p = root.path();
    let lib = "const pool = new Map();\nfunction complete(x){return Promise.resolve(x)}\nexport function read(key){return complete(pool.get(key));}\nexport function fill(keys){const out=new Map();for(const i of new Set(keys)){out.set(i,pool.get(i));}return complete(out);}\n";
    fs::write(p.join("view.js"),"import { read } from './data';\nasync function labels(tasks){for (const work of tasks){const v=await read(work.id); show(v);}}\n").unwrap();
    fs::write(p.join("data.js"), lib).unwrap();
    fs::write(p.join("start.js"),"import { labels } from './view';\nlisten(async (jobs) => {\n    await labels(jobs);\n});\n").unwrap();
    let view = fs::read_to_string(p.join("view.js")).unwrap();
    fs::write(
        p.join("view.js"),
        view.replace("async function", "export async function"),
    )
    .unwrap();
    for r in [
        scan(p, "view.js#labels"),
        scan(p, "start.js:2-4"),
        run(p, &["scan", "--metric", "throughput"]),
    ] {
        compare(&r, "fill", "order");
        assert!(cites(&r, "labels", "wait"), "{r}");
        assert!(cites(&r, "read", "candidate_definition"), "{r}");
    }
    for bad in [
        lib.replace("pool.get(i)", "copy.get(i)"),
        lib.replace("new Set(keys)", "new Set(other)"),
        lib.replace("complete(out)", "another(out)"),
        lib.replace("pool.get(i)", "pool.get(other)"),
    ] {
        fs::write(p.join("data.js"), bad).unwrap();
        let r = scan(p, "view.js#labels");
        assert!(!cites(&r, "fill", "alternative_definition"), "{r}");
    }
}

#[test]
fn a_read_through_wrapper_requires_the_same_key_and_store_at_each_step() {
    let root = tempdir().unwrap();
    let p = root.path();
    let lib = "const shelf = new Map();\nfunction decode(name){return source.read(name);}\nfunction fetchOnce(key){if(!shelf.has(key)) shelf.set(key,decode(key)); return shelf.get(key);}\nfunction publish(page){return decode(page);}\n";
    fs::write(p.join("view.js"), lib).unwrap();
    for r in [
        scan(p, "view.js#publish"),
        scan(p, "view.js#decode"),
        run(p, &["scan", "--metric", "time"]),
    ] {
        compare(&r, "fetchOnce", "change");
    }
    assert!(!cites(
        &scan(p, "view.js#fetchOnce"),
        "fetchOnce",
        "alternative_definition"
    ));
    for bad in [
        lib.replace("decode(key)", "decode('same')"),
        lib.replace("shelf.set", "other.set"),
        lib.replace("shelf.get(key)", "shelf.get(backup)"),
        lib.replace("!shelf", "shelf"),
        lib.replace("shelf.set(key", "shelf.set(fallback"),
    ] {
        fs::write(p.join("view.js"), bad).unwrap();
        let r = scan(p, "view.js#publish");
        assert!(!cites(&r, "fetchOnce", "alternative_definition"), "{r}");
    }
}

#[test]
fn different_module_policies_can_be_alternatives_even_without_a_performance_pattern() {
    let root = tempdir().unwrap();
    let p = root.path();
    let src = "from a import encode\nfrom b import journal\ndef save(doc, recover):\n    if recover:\n        return journal(doc)\n    else:\n        return encode(doc)\n";
    fs::write(p.join("a.py"), "def encode(doc): return doc.copy()\n").unwrap();
    fs::write(p.join("b.py"), "def journal(x): return x.events\n").unwrap();
    fs::write(p.join("entry.py"), src).unwrap();
    for r in [
        scan(p, "entry.py#save"),
        scan(p, "b.py#journal"),
        run(p, &["scan", "--path", "entry.py"]),
    ] {
        compare(&r, "encode", "branch");
        assert!(cites(&r, "save", "peer_call"), "{r}");
        assert!(cites(&r, "save", "call"), "{r}");
    }
    for bad in [
        src.replace("encode(doc)", "encode(copy)"),
        src.replace("journal(doc)", "journal(doc) + checksum"),
        src.replace("encode(doc)", "encode(doc).replace('x', 'y')"),
        src.replace("from b", "from foreign"),
        src.replace("return journal", "return discard(journal")
            .replace("journal(doc)\n", "journal(doc))\n"),
        src.replace("return journal(doc)", "journal(doc)\n        return None"),
    ] {
        fs::write(p.join("entry.py"), bad).unwrap();
        let r = scan(p, "entry.py#save");
        assert!(!cites(&r, "encode", "alternative_definition"), "{r}");
    }
}

#[test]
fn position_lookup_needs_the_exact_source_mapping_and_owner() {
    let root = tempdir().unwrap();
    let p = root.path();
    let code = "class Board:\n    def __init__(self,cards):\n        self.deck = cards\n        self.offsets = {v: n for n,v in enumerate(self.deck)}\n    def walk(self,key):\n        if key in self.deck:\n            return self.deck.index(key)\n        return -1\n    def seek(self,label):\n        return self.offsets.get(label,-1)\n";
    fs::write(p.join("board.py"), code).unwrap();
    fs::write(p.join("board.py"),format!("{code}\nclass Bystander:\n    def __init__(self): pass\n    def seek(self,arg): return 0\n")).unwrap();
    compare(&scan(p, "board.py#Board::walk"), "seek", "duplicate");
    fs::write(p.join("board.py"), code).unwrap();
    for r in [scan(p, "board.py#Board::walk"), run(p, &["scan"])] {
        compare(&r, "seek", "duplicate");
        assert!(cites(&r, "__init__", "preparation"), "{r}");
    }
    for bad in [
        code.replace("enumerate(self.deck)", "enumerate(self.other)"),
        code.replace("v: n", "n: v"),
        code.replace("offsets.get", "cache.get"),
        code.replace("n,v in", "v,n in"),
        code.replace("    def seek", "class Second:\n    def seek"),
        code.replace(
            "return self.deck.index(key)",
            "return self.deck.index(another)",
        ),
        code.replace("enumerate(self.deck)", "enumerate(self.deck, 1)"),
    ] {
        fs::write(p.join("board.py"), bad).unwrap();
        assert!(!cites(
            &scan(p, "board.py#Board::walk"),
            "seek",
            "alternative_definition"
        ));
    }
}

#[test]
fn typed_preparation_and_its_consumer_need_multiple_matching_operations() {
    let root = tempdir().unwrap();
    let p = root.path();
    let code = "struct Rack { baked: Vec<Tone> }\nimpl Rack {\n    fn build(spec: &Palette)->Self {\n        let baked=spec.colors.iter().map(|c|Tone::mix(c)).collect();\n        Self {baked}\n    }\n    fn apply(&self, slot:&Pixel) -> bool {\n        self.baked.iter().any(|t|t.fits(slot))\n    }\n}\nfn adjust<'a>(src:&'a Palette, px:&Pixel)->bool {\n    for color in &src.colors {\n        let tone=Tone::mix(color);\n        if tone.fits(px){return true;}\n    }\n    false\n}\nfn preview(p:&Palette, values:&[Pixel]) {for val in values {adjust(p,val);}}\n";
    fs::write(p.join("effects.rs"), code).unwrap();
    let other = "struct Chart; impl Chart {fn build()->Self {Chart} fn apply(&self) {}}";
    fs::write(p.join("effects.rs"), format!("{code}\n{other}\n")).unwrap();
    compare(&scan(p, "effects.rs#preview"), "apply", "setup");
    fs::write(p.join("effects.rs"), code).unwrap();
    for r in [
        run(p, &["scan", "--metric", "time"]),
        scan(p, "effects.rs#adjust"),
        scan(p, "effects.rs#preview"),
    ] {
        compare(&r, "apply", "setup");
        assert!(cites(&r, "build", "preparation"), "{r}");
        assert!(r["follow"].to_string().contains("Rack::apply"), "{r}");
    }
    for bad in [
        code.replace("spec: &Palette", "spec: &Style"),
        code.replace("slot:&Pixel", "slot:&Unit"),
        code.replace("Tone::mix(c)", "Other::mix(c)"),
        code.replace("t.fits(slot)", "t.inspect(slot)"),
        code.replace("self.baked", "self.unrelated"),
        code.replace("let baked=spec.colors", "let baked=spec.other"),
        code.replace("Self {baked}", "Self {baked: other}"),
        code.replace("impl Rack", "impl Mode for Rack"),
    ] {
        fs::write(p.join("effects.rs"), &bad).unwrap();
        let result = scan(p, "effects.rs#preview");
        assert!(
            !cites(&result, "apply", "alternative_definition"),
            "{bad} {result}"
        );
    }
}
