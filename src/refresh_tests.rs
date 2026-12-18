//! End-to-end source work counts and deterministic edits at the publication boundary.
use super::*;
use crate::workspace::counts::{self, Work};
use std::{fs, sync::Arc};
use tempfile::tempdir;

const ENTRY: &str = "def cost(order): return order\n\ndef quote(order):\n    return cost(order)\n";
const PEER: &str = "from entry import cost\ndef charge(order):\n    return cost(order)\n";

fn fixture() -> tempfile::TempDir {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("entry.py"), ENTRY).unwrap();
    fs::write(dir.path().join("peer.py"), PEER).unwrap();
    for i in 0..14 {
        fs::write(
            dir.path().join(format!("keep_{i:02}.py")),
            format!("def keep_{i:02}(arg): return arg\n"),
        )
        .unwrap();
    }
    dir
}

fn request() -> Ask {
    let Command::Ask(ask) = Cli::parse_from(["weave", "ask", "improve quote"]).command else {
        unreachable!()
    };
    ask
}

fn clean(root: &Path, ask: &Ask) -> Report {
    let mut fresh = request();
    fresh.stateless = true;
    fresh.task.clone_from(&ask.task);
    fresh.anchor.clone_from(&ask.anchor);
    fresh.max_files = ask.max_files;
    let mut report = investigate(root, &fresh).unwrap();
    report.mode = "project".into();
    report
}

#[test]
fn prepared_repeat_rechecks_every_byte_once_and_restart_reconciles() {
    let dir = fixture();
    let root = dir.path();
    let ask = request();
    let expected = clean(root, &ask);
    assert_eq!(expected.findings[0].kind, "reuse");
    assert_eq!(expected.coverage.bytes, 543);
    prepare(root).unwrap();
    let full = Work {
        reads: (32, 1086),
        classified: (16, 543),
        digested: (16, 543),
        compared: (16, 543),
    };
    counts::take();
    let mut prior = None;
    assert_eq!(investigate_again(root, &ask, &mut prior).unwrap(), expected);
    assert_eq!(counts::take(), full);
    let previous = &prior.as_ref().unwrap().snapshot;
    assert_eq!(previous.reused, 16);
    assert_eq!(previous.indexed_lines(), (1, ENTRY.len()));
    let entry = Arc::clone(&previous.files[0]);
    store::DECODES.with(|n| n.set(0));
    assert_eq!(investigate_again(root, &ask, &mut prior).unwrap(), expected);
    assert_eq!(store::DECODES.with(|n| n.get()), 0);
    assert_eq!(
        counts::take(),
        Work {
            reads: (16, 543),
            compared: (16, 543),
            ..Work::default()
        }
    );
    assert!(Arc::ptr_eq(
        &entry,
        &prior.as_ref().unwrap().snapshot.files[0]
    ));
    assert_eq!(investigate(root, &ask).unwrap(), expected);
    assert_eq!(store::DECODES.with(|n| n.get()), 1);
    assert_eq!(counts::take(), full);
}

#[test]
fn repeated_reads_reconcile_same_size_edits_scope_changes_and_untracked_sources() {
    let dir = fixture();
    let root = dir.path();
    prepare(root).unwrap();
    let ask = request();
    let mut prior = None;
    let mut compare = || {
        let live = investigate_again(root, &ask, &mut prior).unwrap();
        assert_eq!(live, clean(root, &ask));
        live.findings[0].kind.clone()
    };
    assert_eq!(compare(), "reuse");
    let peer = root.join("peer.py");
    let modified = fs::metadata(&peer).unwrap().modified().unwrap();
    fs::write(&peer, PEER.replace("cost", "lost")).unwrap();
    fs::File::options()
        .write(true)
        .open(&peer)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    assert_eq!(compare(), "lookup");
    fs::write(root.join("new.py"), PEER).unwrap();
    assert_eq!(compare(), "reuse");
    fs::write(root.join(".weaveignore"), "new.py\n").unwrap();
    assert_eq!(compare(), "lookup");
    fs::rename(root.join("new.py"), root.join("renamed.py")).unwrap();
    assert_eq!(compare(), "reuse");
    fs::remove_file(root.join("renamed.py")).unwrap();
    assert_eq!(compare(), "lookup");
}

#[test]
fn changed_resident_source_is_read_twice_but_only_its_observations_are_rebuilt() {
    let dir = fixture();
    let root = dir.path();
    let ask = request();
    prepare(root).unwrap();
    let mut prior = None;
    investigate_again(root, &ask, &mut prior).unwrap();
    let first = prior.as_ref().unwrap().snapshot.clone();
    fs::write(root.join("peer.py"), PEER.replace("cost", "lost")).unwrap();
    counts::take();
    let changed = investigate_again(root, &ask, &mut prior).unwrap();
    let work = counts::take();
    assert_eq!(changed, clean(root, &ask));
    assert_eq!(changed.findings[0].kind, "lookup");
    assert_eq!(
        work,
        Work {
            reads: (32, 1086),
            compared: (32, 1086),
            classified: (1, PEER.len()),
            digested: (1, PEER.len()),
        }
    );
    let next = &prior.as_ref().unwrap().snapshot;
    assert_eq!(next.reused, 15);
    for (a, b) in first.files.iter().zip(&next.files) {
        assert_eq!(Arc::ptr_eq(a, b), a.path != "peer.py");
    }
    assert_eq!(investigate(root, &ask).unwrap(), changed);
}

#[test]
fn editing_scope_during_query_retries_once_and_rejects_a_second_race() {
    let dir = fixture();
    let root = dir.path();
    prepare(root).unwrap();
    let project = prepared(root).unwrap();
    let ask = request();
    let task = Task::new(&ask.task, None);
    let mut prior = None;
    investigate_again(root, &ask, &mut prior).unwrap();
    let original = fs::read(project.dir.join("graph.v1")).unwrap();
    let mut calls = 0;
    let (current, result) = checked_query(
        root,
        workspace::DEFAULT_FILES,
        project.generation().unwrap(),
        prior.take(),
        |s| {
            let (coverage, findings) = evidence(root, &ask, &task, Some(&project), s);
            calls += 1;
            if calls == 1 {
                assert_eq!(findings[0].kind, "reuse");
                fs::write(root.join(".ignore"), "peer.py\n").unwrap();
                fs::write(root.join("visible.py"), "def caller(): pass\n").unwrap();
            }
            Report::new("project", &s.id, coverage, findings)
        },
    );
    assert_eq!(calls, 2);
    let current_report = result.unwrap();
    assert_eq!(current_report, clean(root, &ask));
    assert_eq!(current_report.findings[0].kind, "lookup");
    assert!(current.changed);
    assert_eq!(fs::read(project.dir.join("graph.v1")).unwrap(), original);

    investigate_again(root, &ask, &mut prior).unwrap();
    let refreshed = fs::read(project.dir.join("graph.v1")).unwrap();
    let mut calls = 0;
    let (_, result) = checked_query(
        root,
        workspace::DEFAULT_FILES,
        project.generation().unwrap(),
        prior,
        |s| {
            let answer = evidence(root, &ask, &task, Some(&project), s);
            calls += 1;
            fs::write(
                root.join("visible.py"),
                format!("def caller(): return {calls}\n"),
            )
            .unwrap();
            answer
        },
    );
    assert_eq!(calls, 2);
    assert!(result.is_none());
    assert_eq!(fs::read(project.dir.join("graph.v1")).unwrap(), refreshed);
}

#[test]
fn repeat_honors_current_records_and_refuses_incompatible_or_damaged_state() {
    let dir = fixture();
    let root = dir.path();
    prepare(root).unwrap();
    let project = prepared(root).unwrap();
    let ask = request();
    let mut prior = None;
    let first = investigate_again(root, &ask, &mut prior).unwrap();
    let note = records::capture(
        &prior.as_ref().unwrap().snapshot,
        "improve quote",
        "verify",
        "repeat",
        &["entry.py:quote".into()],
        &[],
    )
    .unwrap();
    let id = note.id.clone();
    records::storage::change(&project, Some(note), None).unwrap();
    let reported = investigate_again(root, &ask, &mut prior).unwrap();
    assert_eq!(reported.findings[0].record_id.as_deref(), Some(id.as_str()));
    records::storage::change(&project, None, Some(&id)).unwrap();
    assert_eq!(investigate_again(root, &ask, &mut prior).unwrap(), first);
    let graph = project.dir.join("graph.v1");
    let valid = fs::read(&graph).unwrap();
    let mut damaged = valid.clone();
    damaged[38] ^= 1;
    fs::write(&graph, &damaged).unwrap();
    assert_eq!(investigate_again(root, &ask, &mut prior).unwrap(), first);
    assert_eq!(fs::read(&graph).unwrap(), valid);
    assert_eq!(prior.as_ref().unwrap().snapshot.reused, 0);
    damaged[..4].copy_from_slice(&u32::MAX.to_le_bytes());
    fs::write(&graph, &damaged).unwrap();
    let degraded = investigate_again(root, &ask, &mut prior).unwrap();
    assert_eq!(degraded.status, "partial");
    assert!(
        degraded
            .coverage
            .reasons
            .iter()
            .any(|s| s == "index format unavailable")
    );
    assert!(prior.is_none());
    assert_eq!(fs::read(&graph).unwrap(), damaged);
    fs::write(&graph, &valid).unwrap();
    assert_eq!(investigate_again(root, &ask, &mut prior).unwrap(), first);
    fs::write(project.dir.join("project"), b"foreign").unwrap();
    let isolated = investigate_again(root, &ask, &mut prior).unwrap();
    assert_eq!(isolated.mode, "stateless");
    assert!(
        isolated
            .coverage
            .reasons
            .iter()
            .any(|s| s == "project index unavailable")
    );
    assert!(prior.is_none());
}

#[test]
fn repeat_does_not_retain_stateless_or_cut_off_scans() {
    let dir = fixture();
    let root = dir.path();
    let mut ask = request();
    let mut prior = None;
    investigate_again(root, &ask, &mut prior).unwrap();
    assert!(prior.is_none());
    assert!(!root.join(".weave").exists());
    prepare(root).unwrap();
    investigate_again(root, &ask, &mut prior).unwrap();
    assert!(prior.is_some());
    ask.stateless = true;
    store::DECODES.with(|n| n.set(0));
    let fresh = investigate_again(root, &ask, &mut prior).unwrap();
    assert_eq!(fresh.mode, "stateless");
    assert_eq!(store::DECODES.with(|n| n.get()), 0);
    assert!(prior.is_none());
    ask.stateless = false;
    ask.max_files = 4;
    let limited = investigate_again(root, &ask, &mut prior).unwrap();
    assert_eq!(limited, clean(root, &ask));
    assert_eq!(limited.status, "partial");
    assert!(prior.is_none());
    ask.max_files = workspace::DEFAULT_FILES as u32;
    fs::write(root.join("extra.py"), b"password=hidden\n").unwrap();
    let partial = investigate_again(root, &ask, &mut prior).unwrap();
    assert_eq!(partial, clean(root, &ask));
    assert!(!serde_json::to_string(&partial).unwrap().contains("hidden"));
    assert!(prior.is_none());
    fs::write(root.join("extra.py"), "def cost(order): return order\n").unwrap();
    let changed = investigate_again(root, &ask, &mut prior).unwrap();
    assert_eq!(changed, clean(root, &ask));
    assert_eq!(changed.findings[0].kind, "lookup");
    assert!(prior.is_some());
}

#[test]
fn proposal_reuses_one_selection_and_agrees_with_a_clean_checkout() {
    let dir = fixture();
    let staged = fixture();
    let root = dir.path();
    let target = staged.path().join("entry.py");
    let replacement = ENTRY.replace(
        "    return cost(order)",
        "    price = cost(order)\n    return cost(order)",
    );
    fs::write(&target, &replacement).unwrap();
    let ask = request();
    let before = clean(root, &ask);
    let mut expected = clean(staged.path(), &ask);
    expected.mode = "hypothetical".into();
    assert_eq!(before.findings[0].kind, "reuse");
    assert_eq!(expected.findings[0].kind, "repeat");
    prepare(root).unwrap();
    let graph = root.join(".weave/graph.v1");
    let original = fs::read(&graph).unwrap();
    let compare = || {
        let Command::WhatIf(request) = Cli::parse_from([
            "weave",
            "what-if",
            &ask.task,
            "--replace",
            "entry.py",
            "--with",
            target.to_str().unwrap(),
        ])
        .command
        else {
            unreachable!()
        };
        counts::take();
        let compared = preview::compare(root, request).unwrap();
        assert_eq!(
            counts::take(),
            Work {
                reads: (32, 1086),
                classified: (16, 543),
                digested: (16, 543),
                compared: (16, 543)
            }
        );
        assert_eq!(fs::read(&graph).unwrap(), original);
        assert_eq!(fs::read_to_string(root.join("entry.py")).unwrap(), ENTRY);
        assert_eq!(compared.before, before);
        compared
    };
    assert_eq!(compare().after, expected);
    fs::write(&target, ENTRY).unwrap();
    let identical = compare();
    assert!(identical.added.is_empty() && identical.withdrawn.is_empty());
    assert_eq!(
        identical.after,
        Report {
            mode: "hypothetical".into(),
            ..before
        }
    );
}
