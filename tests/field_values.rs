//! A producer can name the value just before returning its representation.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

fn query(dir: &Path, args: &[&str], body: &[u8]) -> Value {
    let mut process = Command::new(env!("CARGO_BIN_EXE_weave"))
        .env_clear()
        .env("PATH", "")
        .current_dir(dir)
        .args(args)
        .arg("--json")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    process.stdin.take().unwrap().write_all(body).unwrap();
    let r = process.wait_with_output().unwrap();
    assert!(
        r.status.success(),
        "{args:?} {}",
        String::from_utf8_lossy(&r.stderr)
    );
    serde_json::from_slice(&r.stdout).unwrap()
}
fn scan(p: &Path, k: &str) -> Value {
    query(p, &["scan", "--anchor", k, "--stateless"], b"")
}
fn role<'a>(r: &'a Value, k: &str) -> Option<&'a Value> {
    r["investigation"]["evidence"]
        .as_array()?
        .iter()
        .find(|e| e["role"] == k)
}
const SHOW: &str = "from shared import count\ndef show(raw):\n    n = count(raw)\n    # Ensure another line cannot act as a new entry.\n    return Product(width=n, words=raw.decode())\ndef badge(v):\n    return show(v).width\n";
const RESERVE: &str = "from shared import count as estimate\ndef pack(data):\n    length = estimate(data)\n    return Payment(amount=length)\ndef reserve(data):\n    return pack(data).amount\n";
fn setup(p: &Path) {
    for (name, source) in [
        ("show.py", SHOW),
        ("peer.py", RESERVE),
        ("shared.py", "def count(x):return len(x)\n"),
        ("other.py", "def count(x):return len(x)\n"),
    ] {
        fs::write(p.join(name), source).unwrap();
    }
}
#[test]
fn both_origins_are_cited_from_the_calculation_to_the_returned_field() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    setup(p);
    for k in [
        "show.py#badge",
        "show.py#show",
        "show.py:3",
        "show.py:5",
        "show.py:7",
    ] {
        let r = scan(p, k);
        let origin = role(&r, "field_input").unwrap_or_else(|| panic!("{k} {r}"));
        let peer = role(&r, "peer_input").unwrap();
        assert_eq!(origin["line"], 3);
        assert_eq!(origin["end_line"], 5);
        assert_eq!(peer["line"], 3);
        assert_eq!(peer["end_line"], 4);
        assert_eq!(role(&r, "field_calculation").unwrap()["path"], "shared.py");
        assert!(r["investigation"]["evidence"].as_array().unwrap().len() <= 8);
    }
    assert!(role(&scan(p, "show.py:4"), "peer_input").is_none());
    let cold = scan(p, "show.py#badge");
    let obs = json!({"snapshot":cold["snapshot"],"at":"show.py#show","via":"show.py:7","calls":1})
        .to_string();
    let reported = query(p, &["scan", "--stateless", "--observe"], obs.as_bytes());
    assert!(role(&reported, "peer_input").is_some());
    query(p, &["setup"], b"");
    let prepared = query(p, &["scan", "--observe"], obs.as_bytes());
    assert_eq!(prepared["investigation"], reported["investigation"]);
    let edit = |s: &str| {
        query(
            p,
            &[
                "what-if",
                "--scan",
                "--anchor",
                "show.py#badge",
                "--replace",
                "peer.py",
            ],
            s.as_bytes(),
        )
    };
    let renamed = edit(&RESERVE.replace("length", "cost"));
    assert_eq!(
        renamed["replay_experiment"]["reason"],
        "shared_path_changed"
    );
    assert!(role(&renamed["after"], "peer_input").is_some());
    assert!(
        edit(&format!("\n{RESERVE}"))
            .get("replay_experiment")
            .is_none()
    );
    let wrong = edit(&RESERVE.replace("from shared", "from other"));
    assert!(role(&wrong["after"], "peer_input").is_none());
    assert!(wrong.get("replay_experiment").is_some());
    assert_eq!(fs::read_to_string(p.join("peer.py")).unwrap(), RESERVE);
}

#[test]
fn newline_conversion_does_not_hide_real_edits_or_transfer_counts() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    setup(p);
    let anchor = "show.py#badge";
    let entry = scan(p, anchor);
    let replacement = p.join("peer.py");
    let win = RESERVE.replace('\n', "\r\n");
    let proposed = |text: &str| {
        query(
            p,
            &[
                "what-if",
                "--scan",
                "--stateless",
                "--anchor",
                anchor,
                "--replace",
                "peer.py",
            ],
            text.as_bytes(),
        )
    };
    let diff = proposed(&win);
    assert_ne!(diff["before"]["snapshot"], diff["after"]["snapshot"]);
    assert!(diff.get("replay_experiment").is_none(), "{diff}");
    let edit = proposed(&win.replace("length", "length_in_bytes"));
    assert_eq!(edit["replay_experiment"]["reason"], "shared_path_changed");
    let file = d.path().join("temp.txt");
    fs::write(&file, &win).unwrap();
    let start = scan(p, anchor);
    let obs = json!({"snapshot":start["snapshot"],"at":"show.py#show","via":"show.py:7","calls":1});
    let measured = query(
        p,
        &[
            "what-if",
            "--scan",
            "--stateless",
            "--anchor",
            anchor,
            "--observe",
            "--replace",
            "peer.py",
            "--with",
            "temp.txt",
        ],
        obs.to_string().as_bytes(),
    );
    assert_eq!(
        measured["replay_experiment"]["reason"],
        "baseline_observation"
    );
    assert!(measured["after"].get("reported").is_none());
    fs::remove_file(&file).unwrap();
    assert_eq!(entry["snapshot"], scan(p, anchor)["snapshot"]);
    fs::write(&replacement, win).unwrap();
    assert!(
        proposed(&format!("\n{RESERVE}"))
            .get("replay_experiment")
            .is_none()
    );
}
#[test]
fn only_the_direct_single_binding_can_supply_the_named_value() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    setup(p);
    assert!(role(&scan(p, "show.py#badge"), "peer_input").is_some());
    for s in [
        RESERVE.replace("amount=length", "amount=length+1"),
        RESERVE.replace("amount=length", "amount=different"),
        RESERVE.replace("amount=length", "other=(length := 10), amount=length"),
        RESERVE.replace("amount=length", "amount=length, **extra"),
        RESERVE.replace("    return Payment", "    length = 1\n    return Payment"),
        RESERVE.replace(
            "    return Payment",
            "    consume(length)\n    return Payment",
        ),
        RESERVE.replace("estimate(data)", "estimate(data.strip())"),
        RESERVE.replace("length = estimate", "if data: length = estimate"),
        RESERVE.replace("length = estimate", "length, other = estimate"),
        RESERVE
            .replace("length = estimate", "data = estimate")
            .replace("amount=length", "amount=data"),
    ] {
        fs::write(p.join("peer.py"), &s).unwrap();
        let q = scan(p, "show.py#badge");
        assert!(role(&q, "peer_input").is_none(), "{s} {q}");
    }
}
#[test]
fn shorthand_fields_need_the_same_source_as_explicit_ones() {
    let d = tempfile::tempdir().unwrap();
    let p = d.path();
    let js = "function total(bytes){return bytes.length;}\nfunction make(bytes){const width=total(bytes);return {width, detail:bytes.trim()};}\nfunction hint(s){return make(s).width;}\nfunction pay(raw){\n const amount=total(raw);\n return {amount};\n}\nfunction send(raw){return pay(raw).amount;}\n";
    let rs = "struct Card { width: usize }\nstruct Message { amount: usize }\nfn make(bytes:&str)->Card{let width=bytes.len(); Card{width}}\nfn hint(s:&str)->usize{make(s).width}\nfn pay(raw:&str)->Message{\n let amount=raw.len();\n Message{amount}\n}\nfn send(raw:&str)->usize {pay(raw).amount}\n";
    for (file, src, key, miss) in [
        ("m.ts", js, "return {amount}", "return {amount, ...rest}"),
        ("m.js", js, "return {amount}", "return {amount, amount:0}"),
        ("m.rs", rs, "Message{amount}", "Message{amount:amount+1}"),
    ] {
        let anchor = format!("{file}#hint");
        fs::write(p.join(file), src).unwrap();
        let q = scan(p, &anchor);
        assert!(role(&q, "peer_input").is_some(), "{q}");
        fs::write(p.join(file), src.replace(key, miss)).unwrap();
        assert!(role(&scan(p, &anchor), "peer_input").is_none());
        fs::remove_file(p.join(file)).unwrap();
    }
}
