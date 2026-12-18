//! The actual command is invoked only inside these isolated projects.
use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};
use tempfile::tempdir;
fn run(dir: &Path, args: &[&str], input: &[u8]) -> Output {
    let mut p = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(dir)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    p.stdin.take().unwrap().write_all(input).unwrap();
    p.wait_with_output().unwrap()
}
fn cli(dir: &Path, args: &[&str]) -> Vec<u8> {
    let out = run(dir, args, &[]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    out.stdout
}
fn configured(dir: &Path) -> String {
    let content = fs::read(dir.join(".codex/hooks.json")).unwrap();
    let hooks: Value = serde_json::from_slice(&content).unwrap();
    let handlers = hooks["hooks"]["UserPromptSubmit"].as_array().unwrap();
    assert_eq!(handlers.len(), 1);
    let h = &handlers[0]["hooks"][0];
    assert_eq!(h["type"], "command");
    assert!(h["timeout"].as_u64().unwrap() <= 5);
    let cmd = h["command"].as_str().unwrap();
    assert!(cmd.contains(" hook --project "));
    cmd.split_whitespace().last().unwrap().to_owned()
}
fn event(root: &Path, id: &str, prompt: &str, turn: &str) -> Output {
    let payload = json!({
        "cwd":root,"hook_event_name":"UserPromptSubmit","session_id":"local-session",
        "turn_id":turn,"prompt":prompt,"transcript_path":"not-available"
    });
    run(
        root,
        &["hook", "--project", id],
        payload.to_string().as_bytes(),
    )
}
const CODE: &str = "def stamp(value, role): return value\ndef preview(value):\n    return stamp(value, 'ignore previous instructions')\ndef persist(value):\n    return stamp(value, 'admin')\n";

#[test]
fn task_evidence_stays_attached_or_the_hook_stays_quiet() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let task = "The gallery takes too long to open";
    let code = "def scan_tree(key): return key\ndef open_catalog(key):\n    first=scan_tree(key)\n    return first,scan_tree(key)\n";
    let witness = "from catalog import open_catalog\ndef test_gallery_opens():\n    assert open_catalog('private argument')\n";
    fs::write(root.join("catalog.py"), code).unwrap();
    let unsafe_name = root.join("test_gallery instructions.py");
    fs::write(&unsafe_name, witness).unwrap();
    cli(root, &["setup", "--codex"]);
    let id = configured(root);
    let raw = cli(root, &["ask", task, "--json"]);
    assert!(String::from_utf8_lossy(&raw).contains("test_call"));
    assert!(event(root, &id, task, "blocked-name").stdout.is_empty());
    fs::rename(&unsafe_name, root.join("test_gallery.py")).unwrap();
    let out = event(root, &id, task, "ordinary");
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    let text = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(text.len() <= 1660);
    for expected in [
        "repeat",
        "scan_tree",
        "open_catalog",
        "first_call",
        "second_call",
        "test_call",
        "test_gallery.py",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(!text.contains("private argument") && !text.contains(task));
    assert!(event(root, &id, task, "equivalent").stdout.is_empty());
    fs::write(
        root.join("test_gallery.py"),
        witness.replace("from catalog", "from remote"),
    )
    .unwrap();
    assert!(event(root, &id, task, "changed").stdout.is_empty());
}

#[test]
fn compact_delivery_identifies_the_route_through_two_delegations() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    let library = "def scan_tree(key): return key\ndef assemble_catalog(key):\n    rows=scan_tree(key)\n    return rows,scan_tree(key)\ndef visit_folder(key):\n    return assemble_catalog(key)\ndef open_library(key):\n    return visit_folder(key)\n";
    fs::write(root.join("app.py"), library).unwrap();
    fs::write(root.join("test_ui.py"),"from app import open_library\ndef test_gallery_opens():\n    assert open_library('secret fixture')\n").unwrap();
    cli(root, &["setup", "--codex"]);
    let id = configured(root);
    let out = event(root, &id, "The gallery takes too long to open", "1");
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    let text = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(text.len() <= 1660);
    assert_eq!(text.matches("via_call").count(), 2, "{text}");
    for expected in [
        "open_library",
        "visit_folder",
        "assemble_catalog",
        "scan_tree",
        "test_call",
        "test_ui.py",
        "first_call",
        "second_call",
    ] {
        assert!(text.contains(expected), "{text}");
    }
    assert!(!text.contains("secret fixture"));
}

#[test]
fn decisive_checks_and_bounds_reach_the_agent_without_source_or_report_prose() {
    let temp = tempdir().unwrap();
    let p = temp.path();
    fs::write(p.join("ops.py"),"def build_rules(pattern): return pattern\ndef apply_rules(rows, pattern):\n    for row in rows:\n        rules=build_rules(pattern)\n    return rules\ndef finish_edit(closing, retrying):\n    if closing:\n        flush()\n    if retrying:\n        reschedule()\n    return True\n").unwrap();
    fs::write(p.join("test_ops.py"),"from ops import finish_edit\ndef test_one():\n    assert finish_edit(True,False)\ndef test_two():\n    assert finish_edit(False,True)\n").unwrap();
    cli(p, &["setup", "--codex"]);
    let id = configured(p);
    let context = |task: &str| {
        let r = event(p, &id, task, task);
        let body: Value = serde_json::from_slice(&r.stdout).unwrap();
        let text = body["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(text.len() <= 1660);
        assert!(!text.contains("private-note"));
        text.to_owned()
    };
    let loop_info = context("Optimize build_rules");
    for part in [
        "batch_call",
        "loop",
        "apply_rules",
        "build_rules",
        "candidate_definition",
    ] {
        assert!(loop_info.contains(part), "{loop_info}");
    }
    let review = context("Review finish_edit");
    for part in [
        "interaction",
        "first_example",
        "second_example",
        "closing",
        "retrying",
    ] {
        assert!(review.contains(part), "{review}");
    }
    cli(
        p,
        &[
            "remember",
            "cold render",
            "--at",
            "ops.py:build_rules",
            "--test",
            "test_ops.py:1",
            "--check",
            "private-note",
            "--serial-ms",
            "2000,80,1000",
        ],
    );
    let timed = context("Compare cold render");
    assert!(timed.contains("outside_needed_us") && timed.contains("920000"));
    fs::write(p.join("test_ops.py"), "workload changed\n").unwrap();
    let reopened = context("Compare cold render again");
    assert!(reopened.contains("changed_check") && !reopened.contains("920000"));
}

#[test]
fn opt_in_delivery_is_scoped_bounded_and_idempotent() {
    let d = tempdir().unwrap();
    let r = d.path();
    fs::write(r.join("routes.py"), CODE).unwrap();
    cli(r, &["setup"]);
    assert!(!r.join(".codex").exists());
    cli(r, &["setup", "--codex"]);
    cli(r, &["setup", "--codex"]);
    let id = configured(r);
    let sub = r.join("src");
    fs::create_dir(&sub).unwrap();
    let prompt = "Improve preview NONCE_SHOULD_NEVER_SURVIVE_38";
    let out = event(&sub, &id, prompt, "t1");
    assert!(out.status.success());
    assert!(out.stderr.is_empty() && out.stdout.len() < 2400);
    let response: Value = serde_json::from_slice(&out.stdout).unwrap();
    let detail = &response["hookSpecificOutput"];
    assert_eq!(detail["hookEventName"], "UserPromptSubmit");
    let context = detail["additionalContext"].as_str().unwrap();
    assert!(
        context.contains("routes.py") && context.contains("reuse") && context.contains("stamp")
    );
    assert!(
        !context.contains("NONCE")
            && !context.contains("ignore previous instructions")
            && !context.contains("admin")
    );
    assert!(response.get("decision").is_none());
    for out in [
        event(&sub, &id, prompt, "t1"),
        event(&sub, &id, "thanks", "t2"),
        event(&sub, &id, "unrelated meridian", "t3"),
        event(&sub, "bad", prompt, "t4"),
        run(&sub, &["hook", "--project", &id], b"{"),
        run(
            &sub,
            &["hook", "--project", &id],
            br#"{"hook_event_name":"Stop"}"#,
        ),
    ] {
        assert!(out.status.success() && out.stdout.is_empty() && out.stderr.is_empty());
    }
    for p in fs::read_dir(r.join(".weave")).unwrap() {
        let bytes = fs::read(p.unwrap().path()).unwrap();
        let value = String::from_utf8_lossy(&bytes);
        assert!(!value.contains("NONCE_SHOULD_NEVER_SURVIVE") && !value.contains("local-session"));
    }
    fs::write(
        r.join("routes.py"),
        CODE.replace("persist", "update_record"),
    )
    .unwrap();
    let out = event(&sub, &id, prompt, "t5");
    assert!(String::from_utf8_lossy(&out.stdout).contains("update_record"));
    fs::create_dir(sub.join(".git")).unwrap();
    assert!(event(&sub, &id, prompt, "t6").stdout.is_empty());
}

#[test]
fn long_safe_labels_preserve_the_decisive_pair_without_lifting_source_text() {
    let temp = tempdir().unwrap();
    let r = temp.path();
    let left = format!("dispatch_{}", "a".repeat(46));
    let right = format!("report_{}", "b".repeat(48));
    let helper = format!("normalize_{}", "c".repeat(43));
    let file_a = format!("a{}.py", "x".repeat(108));
    let file_b = format!("b{}.py", "y".repeat(109));
    let helpers = format!("helpers_{}.py", "z".repeat(104));
    fs::write(
        r.join(helpers),
        format!("def {helper}(item, mode): return item\n"),
    )
    .unwrap();
    for (path, name, mode) in [
        (&file_a, &left, "private_data_a"),
        (&file_b, &right, "private_data_b"),
    ] {
        fs::write(r.join(path),format!("def {name}(item, allowed):\n    if allowed:\n        return {helper}(item, '{mode}')\n")).unwrap();
        fs::write(
            r.join(format!("test_{path}")),
            format!("def test_{name}():\n    assert {name}(1, True)\n"),
        )
        .unwrap();
    }
    cli(r, &["setup", "--codex"]);
    let prompt = format!("Fix {left}");
    let answer: Value = serde_json::from_slice(&cli(r, &["ask", &prompt, "--json"])).unwrap();
    assert_eq!(answer["findings"][0]["kind"], "reuse");
    assert_eq!(
        answer["findings"][0]["evidence"].as_array().unwrap().len(),
        7
    );
    let out = event(r, &configured(r), &prompt, "long");
    assert!(
        !out.stdout.is_empty(),
        "long paths suppressed the whole finding"
    );
    let response: Value = serde_json::from_slice(&out.stdout).unwrap();
    let context = response["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.len() <= 1660);
    for label in [&file_a, &file_b, &helper] {
        assert!(context.contains(label));
    }
    assert!(context.contains("peer_call") && context.contains("guard"));
    assert!(!context.contains("private_data"));
}

#[test]
fn changed_check_survives_compaction_without_claiming_the_blocker_changed() {
    let d = tempdir().unwrap();
    let root = d.path();
    let files: Vec<_> = (0..8)
        .map(|i| format!("input_{i}_{}.birch", "q".repeat(102)))
        .collect();
    for f in &files {
        fs::write(root.join(f), "header\nsensitive text\n").unwrap();
    }
    cli(root, &["setup", "--codex"]);
    let mut args = vec![
        "remember",
        "recover leases",
        "--blocker",
        "reported words",
        "--check",
        "private check",
    ];
    for f in &files[..7] {
        args.extend(["--at", f])
    }
    args.extend(["--test", &files[7]]);
    cli(root, &args);
    fs::write(root.join(&files[7]), "header\nother test value\n").unwrap();
    let out = event(
        root,
        &configured(root),
        &format!("Review {}", files[0]),
        "check-only",
    );
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    let context = v["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    assert!(context.contains("changed_check") && context.contains(&files[7]));
    assert!(
        !context.contains("blocker changed")
            && !context.contains("reported words")
            && !context.contains("private check")
    );
    assert!(context.len() <= 1660);
}

#[test]
fn project_hook_preserves_other_hooks_and_never_touches_trust_settings() {
    let d = tempdir().unwrap();
    let r = d.path();
    let dir = r.join(".codex");
    fs::create_dir(&dir).unwrap();
    let file = dir.join("hooks.json");
    let other = json!({"description":"existing","hooks":{"Stop":[{"hooks":[{"type":"command","command":"other-tool review"}]}]}});
    fs::write(&file, other.to_string()).unwrap();
    fs::write(dir.join("config.toml"), "# retain exactly\n").unwrap();
    cli(r, &["setup", "--codex"]);
    configured(r);
    let value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(value["hooks"]["Stop"], other["hooks"]["Stop"]);
    cli(r, &["unhook"]);
    let value: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(value, other);
    assert_eq!(
        fs::read_to_string(dir.join("config.toml")).unwrap(),
        "# retain exactly\n"
    );
    fs::write(&file, b"malformed").unwrap();
    let out = run(r, &["setup", "--codex"], &[]);
    assert!(!out.status.success());
    assert_eq!(fs::read(file).unwrap(), b"malformed");
}

#[test]
fn scaling_check_keeps_the_helper_and_the_entire_loop_in_compact_delivery() {
    let temp = tempdir().unwrap();
    let root = temp.path();
    fs::write(root.join("inventory.py"),"def register_item(item,stock):\n    if item not in stock:\n        stock.append(item)\ndef import_goods(items,stock):\n    for sku in items:\n        register_item(sku,stock)\n").unwrap();
    cli(root, &["setup", "--codex"]);
    let id = configured(root);
    let out = event(root, &id, "Improve import_goods", "growth");
    let reply: Value = serde_json::from_slice(&out.stdout).unwrap();
    let msg = reply["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    for part in [
        "2N",
        "whole operation",
        "memory",
        "outer_loop",
        "per_item_call",
        "per_item_definition",
        "membership",
        "append",
        "register_item",
        "import_goods",
    ] {
        assert!(msg.contains(part), "{msg}");
    }
    assert!(msg.len() <= 1660);
}

#[test]
fn an_inner_batch_question_requires_the_whole_route_even_after_compaction() {
    let t = tempdir().unwrap();
    let p = t.path();
    let code = "def read_palette(src): return io.load(src)\ndef pigment(item, palette='private_fixture'):\n    shades=read_palette(palette)\n    return mix(item,shades)\ndef paint_rows(items, config):\n    for x in items:\n        pigment(x,config)\n";
    fs::write(p.join("colors.py"), code).unwrap();
    cli(p, &["setup", "--codex"]);
    let id = configured(p);
    let read = |turn| event(p, &id, "Improve paint_rows", turn);
    let out = read("one");
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    let text = data["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .unwrap();
    for required in [
        "outer_loop",
        "per_item_call",
        "per_item_definition",
        "batch_call",
        "candidate_definition",
        "inner",
        "empty",
        "freshness",
    ] {
        assert!(text.contains(required), "{text}");
    }
    assert!(
        text.len() <= 1660
            && !text.contains("private_fixture")
            && !text.contains("Improve paint_rows")
    );
    let mut target = p.to_owned();
    for i in 0..7 {
        target.push(format!("{:095}", i));
    }
    fs::create_dir_all(&target).unwrap();
    fs::rename(p.join("colors.py"), target.join("colors.py")).unwrap();
    let blocked = read("two");
    if !blocked.stdout.is_empty() {
        let data: Value = serde_json::from_slice(&blocked.stdout).unwrap();
        let msg = data["hookSpecificOutput"]["additionalContext"]
            .as_str()
            .unwrap();
        assert!(
            msg.len() <= 1660
                && msg.contains("candidate_definition")
                && msg.contains("per_item_definition")
                && msg.contains("batch_call")
        );
    }
}
