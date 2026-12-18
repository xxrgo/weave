//! Exercise an ordinary question across parser, text and ignore boundaries in one checkout.
use serde_json::Value;
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_weave"))
        .current_dir(root)
        .args(args)
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    serde_json::from_slice(&out.stdout).unwrap()
}

fn lookup(root: &Path) -> Value {
    let task = "Where is refresh_cache?";
    let warm = run(root, &["ask", task]);
    let cold = run(root, &["ask", task, "--stateless"]);
    assert_eq!(warm["mode"], "project");
    for field in ["status", "findings", "snapshot"] {
        assert_eq!(warm[field], cold[field], "warm and fresh differ on {field}");
    }
    warm
}

#[test]
fn unchanged_bytes_change_meaning_when_their_path_or_visibility_changes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let parsed = root.join("module.py");
    let unfamiliar = root.join("module.onyx");
    let rules = root.join(".weaveignore");
    fs::write(&parsed, "def refresh_cache():\n    return 1\n").unwrap();
    // This near match must never take the place of the requested identifier.
    fs::write(root.join("sibling.onyx"), "fn refresh_cache_next()\n").unwrap();
    run(root, &["setup"]);
    let original = lookup(root);
    let definition = &original["findings"][0]["evidence"][0];
    assert_eq!(definition["path"], "module.py");
    assert_eq!(definition["basis"], "syntax");
    assert_eq!(definition["role"], "definition");

    fs::rename(&parsed, &unfamiliar).unwrap();
    let moved = lookup(root);
    assert_ne!(moved["snapshot"], original["snapshot"]);
    assert_eq!(moved["status"], "partial");
    let hit = &moved["findings"][0];
    assert_eq!(hit["kind"], "text");
    let evidence = hit["evidence"].as_array().unwrap();
    assert_eq!(evidence.len(), 1);
    assert_eq!(evidence[0]["path"], "module.onyx");
    assert_eq!(evidence[0]["basis"], "text");
    assert_ne!(evidence[0]["role"], "definition");

    fs::write(&rules, "module.onyx\n").unwrap();
    let hidden = lookup(root);
    assert_eq!(hidden["status"], "partial");
    assert!(hidden["findings"].as_array().unwrap().is_empty());

    fs::remove_file(rules).unwrap();
    fs::rename(unfamiliar, parsed).unwrap();
    assert_eq!(lookup(root)["findings"], original["findings"]);
}

#[test]
fn optimization_lead_depends_on_the_call_sites_and_survives_ordinary_phrasing() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let source = root.join("catalog.py");
    let code = "def scan_tree(folder):\n    return list(folder)\n\ndef open_catalog(root, other):\n    entries = scan_tree(root)\n    return entries, scan_tree(root)\n";
    fs::write(&source, code).unwrap();
    run(root, &["setup"]);
    let prompts = [
        "Optimize open_catalog",
        "Optimize open_catalog. Find me 5000x gains.",
    ];
    for prompt in prompts {
        let report = run(root, &["ask", prompt]);
        let lead = report["findings"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["kind"] == "repeat")
            .expect("two calls with the same argument merit investigation");
        assert_eq!(lead["standing"], "hypothesis");
        for (role, line) in [
            ("first_call", 5),
            ("second_call", 6),
            ("candidate_definition", 1),
        ] {
            assert!(
                lead["evidence"].as_array().unwrap().iter().any(|e| {
                    e["role"] == role && e["path"] == "catalog.py" && e["line"] == line
                }),
                "missing {role} witness: {lead}"
            );
        }
        assert!(
            lead["objection"]
                .as_str()
                .is_some_and(|s| !s.trim().is_empty())
        );
        assert!(lead["check"].as_str().unwrap().contains("open_catalog"));
    }

    // Keep the same request, helper and number of calls. Only the second input changes.
    fs::write(
        source,
        code.replace("entries, scan_tree(root)", "entries, scan_tree(other)"),
    )
    .unwrap();
    for prompt in prompts {
        let report = run(root, &["ask", prompt]);
        assert!(
            report["findings"]
                .as_array()
                .unwrap()
                .iter()
                .all(|f| f["kind"] != "repeat"),
            "the task wording cannot justify reusing a different input: {report}"
        );
    }
}

#[test]
fn opposite_branches_redirect_the_investigation_without_claiming_duplicate_work() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let code = "def scan_tree(folder):\n    return list(folder)\n\ndef open_catalog(root):\n    if root:\n        return scan_tree(root)\n    else:\n        return scan_tree(root)\n";
    fs::write(root.join("catalog.py"), code).unwrap();
    let report = run(root, &["ask", "Optimize open_catalog", "--stateless"]);
    let findings = report["findings"].as_array().unwrap();
    assert!(findings.iter().all(|f| f["kind"] != "repeat"));
    let lead = findings
        .iter()
        .find(|f| f["kind"] == "contrast")
        .expect("show the competing routes and a way to tell which executes");
    let evidence = lead["evidence"].as_array().unwrap();
    for (line, role) in [
        (5, "condition"),
        (6, "alternative_call"),
        (8, "alternative_call"),
    ] {
        assert!(
            evidence
                .iter()
                .any(|e| e["line"] == line && e["role"] == role)
        );
    }
    let check = lead["check"].as_str().unwrap();
    assert!(check.contains("scan_tree") && check.contains("open_catalog"));
}

#[test]
fn changing_a_premise_reopens_two_goals_without_changing_their_guarantee() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    // Neither AEL nor a language grammar supplies these relationships.
    for (path, text) in [
        ("loader.birch", "loader owns cache"),
        ("policy.birch", "keep file identity after rename"),
        ("open.birch", "rebuild on mismatch"),
        ("keys.birch", "session key"),
        ("verify.birch", "rename before reopening"),
    ] {
        fs::write(root.join(path), text).unwrap();
    }
    run(root, &["setup"]);
    let goals = [
        ("restore", "open saved projects", "session handles expire"),
        (
            "preview",
            "preserve previews",
            "new sessions cannot resolve old thumbnail IDs",
        ),
    ];
    let guarantee = "Never confuse renamed files";
    for (id, outcome, why) in goals {
        run(
            root,
            &[
                "remember",
                outcome,
                "--intent-id",
                id,
                "--at",
                "loader.birch:1",
                "--architecture",
                "loader owns cache",
                "--intent-at",
                "policy.birch:1",
                "--must-hold",
                guarantee,
                "--may-improve",
                "reopen time",
                "--measure",
                "time to first usable view",
                "--behavior-at",
                "open.birch:1",
                "--behavior",
                "rebuild on mismatch",
                "--decision",
                "discard prior cache",
                "--because",
                why,
                "--premise",
                "key-lifetime",
                "--premise-at",
                "keys.birch:1",
                "--test",
                "verify.birch:1",
                "--check",
                "rename before reopening",
            ],
        );
    }
    // The same implementation file alone does not imply the same premise.
    run(
        root,
        &[
            "remember",
            "change icons",
            "--at",
            "loader.birch:1",
            "--intent-id",
            "icons",
        ],
    );
    let partial = run(root, &["ask", "Review file handling", "--anchor", "icons"]);
    let unknown = &partial["findings"][0]["foundations"];
    assert_eq!(unknown["intent"]["id"], "icons");
    assert_eq!(unknown["behavior"]["state"], "unknown");
    assert!(unknown["behavior"]["operation"].is_null());
    assert!(unknown["reasoning"]["premise"].is_null());

    let query = [
        "ask",
        "Review file handling",
        "--anchor",
        "key-lifetime",
        "--limit",
        "5",
    ];
    let live = run(root, &query);
    let proposal = tempdir().unwrap();
    let replacement = proposal.path().join("durable.birch");
    fs::write(&replacement, "persistent key").unwrap();
    let preview = run(
        root,
        &[
            "what-if",
            query[1],
            "--anchor",
            "key-lifetime",
            "--limit",
            "5",
            "--replace",
            "keys.birch",
            "--with",
            replacement.to_str().unwrap(),
        ],
    );
    for (answer, changed) in [
        (&live, false),
        (&preview["before"], false),
        (&preview["after"], true),
    ] {
        let hits = answer["findings"].as_array().unwrap();
        assert_eq!(hits.len(), 2);
        for (id, outcome, why) in goals {
            let hit = hits
                .iter()
                .find(|h| h["foundations"]["intent"]["id"] == id)
                .unwrap();
            let f = &hit["foundations"];
            assert_eq!(f["origin"], "reported");
            assert_eq!(f["intent"]["outcome"], outcome);
            assert_eq!(f["intent"]["must_hold"], guarantee);
            assert_eq!(f["intent"]["may_improve"], "reopen time");
            assert_eq!(f["intent"]["measure"], "time to first usable view");
            assert_eq!(f["architecture"]["structure"], "loader owns cache");
            assert_eq!(f["behavior"]["operation"], "rebuild on mismatch");
            assert_eq!(f["behavior"]["checks"][0]["path"], "verify.birch");
            assert_eq!(f["reasoning"]["decision"], "discard prior cache");
            assert_eq!(f["reasoning"]["why"], why);
            for facet in ["intent", "architecture", "behavior"] {
                assert_eq!(f[facet]["state"], "unchanged");
            }
            let state = if changed { "changed" } else { "unchanged" };
            assert_eq!(f["reasoning"]["premise"]["state"], state);
            assert_eq!(
                hit["standing"],
                if changed { "recheck" } else { "reported" }
            );
            assert_eq!(hit["shared"]["premise_id"], "key-lifetime");
            assert_eq!(hit["shared"]["goal_count"], 2);
            assert_eq!(hit["shared"]["changed"], changed);
            let edges = f["relations"].as_array().unwrap();
            let dependency = edges.iter().find(|e| e["kind"] == "depends_on").unwrap();
            assert_eq!(dependency["from"]["id"], f["reasoning"]["id"]);
            assert_eq!(dependency["to"]["id"], "key-lifetime");
            assert_eq!(dependency["state"], state);
            let index = dependency["evidence_indices"][0].as_u64().unwrap() as usize;
            assert_eq!(hit["evidence"][index]["path"], "keys.birch");
            assert!(edges.iter().any(|e| e["kind"] == "preserves"
                && e["from"]["id"] == f["behavior"]["id"]
                && e["to"]["id"] == id));
        }
    }
    assert_eq!(run(root, &query), live, "preview changed the live answer");
    assert_eq!(
        fs::read_to_string(root.join("keys.birch")).unwrap(),
        "session key"
    );
}
