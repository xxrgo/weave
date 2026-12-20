//! A replacement exists in one in-memory snapshot only. No publication, record
//! writes or branch updates. Both answers use the same selected observations.
use crate::{
    model::{Challenge, Coverage, Obligation, Report, SCHEMA},
    query::design,
    records,
    snapshot::{Cache, Snapshot},
    store::Project,
    terms::Task,
    text, workspace,
};
use anyhow::{Context, Result, ensure};
use clap::Args;
use serde::Serialize;
use std::{
    borrow::Cow,
    collections::BTreeMap,
    io::{self, IsTerminal, Read},
    path::{Path, PathBuf},
};

#[derive(Args)]
pub struct Request {
    /// Preview an architecture map as well. With --from -, supply --with FILE.
    #[arg(long, value_name = "FILE")]
    from: Option<PathBuf>,
    /// Recompute a structured scan on both inputs.
    #[arg(long, conflicts_with = "task")]
    scan: bool,
    #[command(flatten)]
    selection: super::Selection,
    /// The same question to ask of both snapshots. Optional with --anchor.
    #[arg(default_value = "")]
    task: String,
    /// Existing source path or NAME:path with --also. Repeat for a composition.
    #[arg(long, required_unless_present = "design")]
    replace: Vec<String>,
    /// Replacement file for each --replace, in order. One edit can use stdin.
    #[arg(long)]
    with: Vec<PathBuf>,
    /// Inspect proposed changes, prerequisites and affected callers. JSON file or - for stdin.
    #[arg(long, value_name = "FILE", conflicts_with = "task")]
    design: Option<PathBuf>,
    /// Explore another change in the same design.
    #[arg(long, requires = "design", value_name = "ID")]
    focus: Option<String>,
    /// Admit a separate project for this query only. No saved state is read there.
    #[arg(long, requires = "design", value_name = "NAME=DIR")]
    also: Vec<String>,
    #[arg(long)]
    anchor: Option<String>,
    #[arg(long)]
    stateless: bool,
    #[arg(long,default_value_t=2,value_parser=clap::value_parser!(u8).range(1..=5))]
    limit: u8,
}

#[derive(Serialize)]
pub struct Comparison {
    schema: u8,
    pub path: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<String>,
    pub before: Report,
    #[serde(skip_serializing_if = "unwritten")]
    pub after: Report,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub design: Option<crate::query::design::Design>,
    pub withdrawn: Vec<String>,
    pub added: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub challenges: Vec<Challenge>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replay_experiment: Option<ExperimentReplay>,
}
fn unwritten(report: &Report) -> bool {
    report.mode == "unwritten"
}

pub(crate) fn print_design(out: &mut impl io::Write, d: &design::Design) -> io::Result<()> {
    use crate::model::compact;
    let list = |v: &[String]| compact(&v.join(", "), 164);
    let needs = |groups: &[Vec<String>]| {
        compact(
            &groups
                .iter()
                .map(|g| g.join(" or "))
                .collect::<Vec<_>>()
                .join(" + "),
            144,
        )
    };
    writeln!(
        out,
        "Proposed · {} · untested · {}",
        d.focus,
        &d.trial[..12]
    )?;
    if d.limited {
        writeln!(
            out,
            "  Partial evidence. Check coverage before ruling anything out."
        )?;
        if d.search_limited {
            writeln!(
                out,
                "    Some choices remain unexplored. Use include to keep a route and test another change."
            )?;
        }
        for (name, scope) in &d.coverage {
            for (side, coverage) in [("current", &scope.current), ("proposed", &scope.proposed)] {
                if !coverage.reasons.is_empty()
                    && (side == "current" || scope.current.reasons != scope.proposed.reasons)
                {
                    writeln!(out, "    {name} · {side}  {}", list(&coverage.reasons))?;
                }
            }
        }
    }
    if !d.changed_projects.is_empty() {
        writeln!(
            out,
            "  Changed projects  {} · refresh the design and recheck compatibility",
            list(&d.changed_projects)
        )?;
    }
    if !d.unresolved.is_empty() {
        writeln!(out, "  Missing evidence  {}", list(&d.unresolved))?;
    }
    if d.snapshots.len() > 1 {
        writeln!(
            out,
            "  Verify the pinned versions, mixed deployments and rollback across projects."
        )?;
    }
    for r in d.routes.iter().take(3) {
        writeln!(out, "  Test together  {}", list(&r.together))?;
        for c in r.cycles.iter().take(2) {
            writeln!(out, "    Cycle  {} · test as a unit", list(c))?;
        }
        for item in r.also.iter().take(3) {
            write!(out, "    Also revisit  {} via {}", item.id, list(&item.via))?;
            match &item.add {
                Some(add) if add.len() > 1 => write!(out, " · try adding {}", list(add))?,
                Some(_) => (),
                None => write!(
                    out,
                    " · unresolved combination · needs {}",
                    needs(&item.needs)
                )?,
            }
            writeln!(out)?;
        }
        for item in r.closed.iter().take(2) {
            writeln!(
                out,
                "    Closed here  {} · {} {}",
                item.id,
                if item.reason == "incompatible_requirements" {
                    "requirements conflict across"
                } else {
                    "no available provider in"
                },
                list(&item.blocked_by)
            )?;
        }
        if r.also.len() > 3 || r.closed.len() > 2 || r.cycles.len() > 2 {
            writeln!(out, "    See --json for all listed branches and cycles.")?;
        }
    }
    if d.routes.len() > 3 {
        writeln!(out, "  {} more combinations in --json.", d.routes.len() - 3)?;
    }
    if !d.objections.is_empty() {
        writeln!(
            out,
            "  Earlier decisions · Does changing this input address the original objection? Replay it before relying on the new design."
        )?;
        for prior in d.objections.iter().take(2) {
            crate::initialization::map::print_objection(
                out,
                &prior.question,
                Some(&prior.change),
                None,
            )?;
        }
        if d.objections.len() > 2 {
            writeln!(
                out,
                "  {} more links to earlier decisions in --json.",
                d.objections.len() - 2
            )?;
        }
    }
    for b in d.blocked.iter().take(4) {
        if let Some(other) = &b.conflicts_with {
            writeln!(out, "  Conflict  {} with {other}", b.id)?;
        } else {
            writeln!(out, "  Fixed  {}", b.id)?;
        }
    }
    if d.routes.is_empty() && d.search_limited {
        writeln!(
            out,
            "  Some alternatives may be unexplored. Focus on another provider before ruling out the design."
        )?;
    } else if d.routes.is_empty() {
        writeln!(
            out,
            "  No combination listed under these assumptions. Keep the original or change the proposal."
        )?;
    }
    let test_changed = |c: &design::Review| c.test_state.is_some_and(|s| s != "located");
    let mut relevant = d
        .changes
        .iter()
        .filter(|c| {
            test_changed(c)
                || c.id == d.focus
                || d.routes.iter().any(|r| r.together.contains(&c.id))
                || d.selected.contains(&c.id)
        })
        .collect::<Vec<_>>();
    relevant.sort_by_key(|c| {
        (
            c.id != d.focus,
            !test_changed(c),
            c.revisit.is_empty(),
            c.callers.is_empty() && c.test.is_none(),
        )
    });
    let mut shown = std::collections::BTreeSet::new();
    for c in relevant.iter().take(6) {
        write!(out, "  {} · {}", c.id, c.state)?;
        if let Some(at) = c.at.as_ref().or(c.proposed.as_ref()) {
            write!(out, " · {} / {}:{}", c.project, at.path, at.line)?;
        }
        if !c.needs.is_empty() {
            write!(out, " · needs {}", needs(&c.needs))?;
        }
        writeln!(out)?;
        for (label, items) in [
            ("Caller", &c.callers),
            ("Proposed caller", &c.proposed_callers),
        ] {
            for e in items.iter().take(2) {
                writeln!(out, "    {label}  {}:{}  {}", e.path, e.line, e.symbol)?;
            }
        }
        if let Some(e) = c.test.as_ref().or(c.proposed_test.as_ref()) {
            writeln!(
                out,
                "    Replay  {}:{}  {} · {}",
                e.path,
                e.line,
                e.symbol,
                c.test_state.unwrap_or_default()
            )?;
        }
        if let Some(binding) = &c.test_binding {
            for (label, site) in [
                ("Original target", &binding.before),
                ("Proposed target", &binding.after),
            ] {
                if let Some(site) = site {
                    writeln!(
                        out,
                        "    {label}  {}:{}  {}",
                        site.path, site.line, site.symbol
                    )?;
                }
            }
        }
        if test_changed(c) {
            writeln!(
                out,
                "    Keep the original check. Compare the changed procedure and design separately."
            )?;
        }
        if !c.contracts.is_empty() {
            writeln!(out, "    Declared  {}", list(&c.contracts))?;
        }
        if let Some(id) = c.revisit.iter().find(|id| shown.insert(*id)) {
            writeln!(out, "    Revisit  weave ask --anchor {id}")?;
        }
    }
    if relevant.len() > 6 {
        let warnings = relevant.iter().skip(6).filter(|c| test_changed(c)).count();
        writeln!(
            out,
            "  {} changes omitted here, including {warnings} check warnings. See --json.",
            relevant.len() - 6
        )?;
    }
    writeln!(out, "  {}", d.check)?;
    writeln!(
        out,
        "  Follow a branch with --focus ID. Use --json for all returned links.\n"
    )
}

/// A reminder about before.investigation, independent of finding IDs.
/// The original coordinates refer to the baseline, never to the proposal.
#[derive(Serialize)]
pub struct ExperimentReplay {
    reason: &'static str,
    pub next: &'static str,
}

fn enclosing<'a>(
    s: &'a Snapshot,
    e: &crate::model::Evidence,
) -> Option<(&'a crate::snapshot::Document, &'a crate::facts::Function)> {
    let i = s.files.binary_search_by(|d| d.path.cmp(&e.path)).ok()?;
    let doc = &s.files[i];
    let f = doc
        .entry
        .syntax
        .functions
        .iter()
        .filter(|f| (f.start..=f.end).contains(&e.line))
        .min_by_key(|f| f.end - f.start)?;
    Some((doc, f))
}

fn enclosing_body<'a>(s: &'a Snapshot, e: &crate::model::Evidence) -> Option<&'a str> {
    let (doc, f) = enclosing(s, e)?;
    Some(doc.range(f.start, f.end))
}

/// Compare the actual cited guards and caller inputs. Source movement,
/// unrelated declarations and prose changes do not change a branch.
#[derive(PartialEq)]
enum Control<'a> {
    Arguments(Vec<&'a [String]>),
    Condition {
        lines: Vec<&'a str>,
        flag: Option<(usize, bool)>,
        rebound: bool,
        exits: (bool, bool),
    },
}

fn control<'a>(s: &'a Snapshot, e: &crate::model::Evidence) -> Option<Control<'a>> {
    let (doc, f) = enclosing(s, e)?;
    match e.role.as_str() {
        "producer_call" => Some(Control::Arguments(
            f.calls
                .iter()
                .filter(|c| c.line == e.line)
                .map(|c| c.args.as_slice())
                .collect(),
        )),
        "producer_condition" | "next_condition" => {
            let d = f.decisions.iter().find(|d| d.line == e.line)?;
            let rebound = d
                .flag
                .and_then(|(slot, _)| f.signature.as_ref()?.parameters.get(slot))
                .is_some_and(|name| f.writes.iter().any(|(_, key)| key == name));
            Some(Control::Condition {
                lines: doc
                    .range(d.line, d.condition_end.unwrap_or(d.line))
                    .lines()
                    .map(str::trim)
                    .filter(|line| !line.is_empty())
                    .collect(),
                flag: d.flag,
                rebound,
                exits: (d.then_exits, d.else_exits),
            })
        }
        _ => None,
    }
}

// For a source comparison, ignore a checkout's LF/CRLF convention.
// Snapshot identity and the scope of measurements remain byte-exact.
fn same_body(left: &str, right: &str) -> bool {
    left == right || left.lines().eq(right.lines())
}

fn replay_experiment(
    before: &Report,
    after: &Report,
    base: &Snapshot,
    proposal: &Snapshot,
) -> Option<ExperimentReplay> {
    let original = before.investigation.as_ref()?;
    if original.evidence.is_empty() || before.snapshot == after.snapshot {
        return None;
    }
    if before.reported.is_some() {
        return Some(ExperimentReplay {
            reason: "baseline_observation",
            next: "Counts apply only to the baseline. Remeasure the proposed path and any timing on the same workload. Check whether work moved to setup, rejection or deferred effects.",
        });
    }
    let Some(selected) = after
        .investigation
        .as_ref()
        .filter(|x| !x.evidence.is_empty())
    else {
        return Some(ExperimentReplay {
            reason: "experiment_absent",
            next: "The original experiment is no longer shown. Run its check on both versions and compare results, errors and effects.",
        });
    };
    // Compare the displayed question and the roles that support it. Line
    // movement or a different digest alone does not change the experiment.
    let same_sites = original
        .evidence
        .iter()
        .zip(&selected.evidence)
        .all(|(a, b)| a.role == b.role && a.path == b.path && a.symbol == b.symbol);
    if original.check == selected.check {
        if same_sites && original.evidence.len() == selected.evidence.len() {
            if original
                .evidence
                .iter()
                .any(|e| e.role == "producer_condition")
                && original
                    .evidence
                    .iter()
                    .zip(&selected.evidence)
                    .any(|(a, b)| a.digest != b.digest && control(base, a) != control(proposal, b))
            {
                return Some(ExperimentReplay {
                    reason: "condition_changed",
                    next: "The caller input or a cited condition changed. Replay both outcomes on the original and proposed paths. Check which validation and effects still happen.",
                });
            }
            // A shared producer can lose a field while every call, read and
            // headline is unchanged. Ignore edits to unrelated declarations.
            if original.evidence.iter().any(|e| {
                matches!(
                    e.role.as_str(),
                    "other_read"
                        | "other_reader_call"
                        | "unread_parameter"
                        | "guard_write"
                        | "second_effect"
                        | "opposite_call"
                        | "peer_producer"
                        | "peer_input"
                        | "conversion"
                        | "shared_setup"
                        | "shared_result"
                        | "receiver_replace"
                        | "payload_append"
                        | "state_install"
                        | "shared_policy"
                        | "selector_call"
                        | "ordered_input"
                        | "composed_call"
                        | "input_call"
                        | "input_again"
                        | "first_gate"
                )
            }) && original
                .evidence
                .iter()
                .zip(&selected.evidence)
                .any(|(a, b)| {
                    a.digest != b.digest
                        && match (enclosing_body(base, a), enclosing_body(proposal, b)) {
                            (Some(x), Some(y)) => !same_body(x, y),
                            (None, None) => false,
                            _ => true,
                        }
                })
            {
                return Some(ExperimentReplay {
                    reason: "shared_path_changed",
                    next: "A compared path changed. Replay both callers alone and together. Compare results, remaining state, failures and total work, including repeated setup.",
                });
            }
            return None;
        }
        return Some(ExperimentReplay {
            reason: "experiment_support_changed",
            next: "The same question now rests on different evidence. Verify the proposed path and replay the original check on both versions.",
        });
    }
    Some(ExperimentReplay {
        reason: "different_experiment",
        next: "The proposal highlights a different experiment. Run the original check on both versions before following the new question.",
    })
}

/// Reuse observations for untouched inputs but recompute every derived join.
fn overlay<'a>(
    base: &'a Snapshot,
    scan: impl Into<Coverage>,
    path: &str,
    replacement: String,
) -> Result<Cow<'a, Snapshot>> {
    let index = base
        .files
        .binary_search_by_key(&path, |doc| doc.path.as_str())
        .ok()
        .context("replacement target is missing, excluded or outside the selected tree")?;
    let original = &base.files[index];
    ensure!(
        replacement.len() <= workspace::MAX_FILE_BYTES
            && base.coverage.bytes - original.text.len() + replacement.len()
                <= base.byte_limit.unwrap_or(workspace::MAX_BYTES),
        "replacement exceeds analysis limits"
    );
    if replacement == original.text {
        return Ok(Cow::Borrowed(base));
    }
    text::classify(&replacement).map_err(anyhow::Error::msg)?;
    Ok(Cow::Owned(base.replacing(index, replacement, scan.into())))
}

fn compose<'a>(
    base: &'a Snapshot,
    scan: Coverage,
    paths: &[String],
    mut replacements: Vec<String>,
) -> Result<Cow<'a, Snapshot>> {
    if let [path] = paths {
        return overlay(
            base,
            scan,
            path,
            replacements.pop().context("missing replacement")?,
        );
    }
    let mut changes = Vec::new();
    let mut bytes = base.coverage.bytes;
    for (path, value) in paths.iter().zip(replacements) {
        let i = base
            .files
            .binary_search_by(|d| d.path.cmp(path))
            .ok()
            .context("replacement target is missing, excluded or outside the selected tree")?;
        let old = &base.files[i].text;
        if old == &value {
            continue;
        }
        text::classify(&value).map_err(anyhow::Error::msg)?;
        bytes = bytes - old.len() + value.len();
        changes.push((i, value));
    }
    ensure!(
        bytes <= base.byte_limit.unwrap_or(workspace::MAX_BYTES),
        "combined replacement exceeds analysis limits"
    );
    Ok(if changes.is_empty() {
        Cow::Borrowed(base)
    } else {
        Cow::Owned(base.replacing_many(changes, scan))
    })
}

/// Keep user priority and first occurrences. Most previews never need an index.
fn append_paths<'a>(paths: &mut Vec<String>, mut incoming: impl Iterator<Item = &'a str>) {
    while paths.len() < 16 {
        let Some(path) = incoming.next() else { return };
        if !paths.iter().any(|s| s == path) {
            paths.push(path.into());
        }
    }
    let mut rest = incoming.peekable();
    if rest.peek().is_none() {
        return;
    }
    let mut seen: std::collections::HashSet<_> = paths.iter().map(String::as_str).collect();
    let extra = rest
        .filter(|path| seen.insert(*path))
        .map(str::to_owned)
        .collect::<Vec<_>>();
    paths.extend(extra);
}

#[test]
fn priority_preserves_first_occurrence_past_inline_search() {
    let mut paths = vec!["first".to_owned()];
    let mut incoming = (0..256)
        .map(|i| format!("lib/{:03}.rs", i % 130))
        .collect::<Vec<_>>();
    incoming.insert(18, "first".into());
    let mut expected = paths.clone();
    for item in &incoming {
        if !expected.contains(item) {
            expected.push(item.clone())
        }
    }
    append_paths(&mut paths, incoming.iter().map(String::as_str));
    assert_eq!(paths, expected);
}

#[derive(Default)]
struct Edits {
    paths: Vec<String>,
    values: Vec<String>,
}

fn replacements(
    root: &Path,
    roots: &BTreeMap<String, PathBuf>,
    paths: &[String],
    files: &[PathBuf],
) -> Result<BTreeMap<String, Edits>> {
    ensure!(
        paths.len() <= 128 && (files.len() == paths.len() || paths.len() == 1 && files.is_empty()),
        "use up to 128 distinct --replace paths with one --with FILE per path"
    );
    let mut out = BTreeMap::<String, Edits>::new();
    let mut unique = std::collections::BTreeSet::new();
    let mut remaining: usize = 32 << 20;
    for (i, path) in paths.iter().enumerate() {
        let (project, key) = match path.split_once(':') {
            Some((id, key)) => {
                ensure!(roots.contains_key(id), "unknown replacement project");
                (id, key)
            }
            None => ("main", path.as_str()),
        };
        ensure!(
            workspace::allowed_path(key) && unique.insert(path),
            "invalid or repeated replacement target"
        );
        let bytes = if let Some(file) = files.get(i) {
            let file = file.canonicalize()?;
            ensure!(
                !file.starts_with(root.join(".weave"))
                    && !roots.values().any(|v| file.starts_with(v.join(".weave"))),
                "project state is not a replacement source"
            );
            workspace::read_bounded(&file, workspace::MAX_FILE_BYTES)?
        } else {
            ensure!(
                !io::stdin().is_terminal(),
                "provide replacement content on stdin or with --with FILE"
            );
            let mut data = Vec::new();
            io::stdin()
                .take(workspace::MAX_FILE_BYTES as u64 + 1)
                .read_to_end(&mut data)?;
            ensure!(
                data.len() <= workspace::MAX_FILE_BYTES,
                "replacement exceeds analysis limits"
            );
            data
        };
        remaining = remaining
            .checked_sub(bytes.len())
            .context("replacement inputs exceed 32 MiB in total")?;
        let edits = out.entry(project.into()).or_default();
        edits.paths.push(key.into());
        edits
            .values
            .push(String::from_utf8(bytes).context("replacement must be UTF-8")?);
    }
    Ok(out)
}

fn delta(old: &Report, new: &Report) -> Vec<String> {
    old.findings
        .iter()
        .filter(|hit| !new.findings.iter().any(|f| f.id == hit.id))
        .map(|f| f.id.clone())
        .collect()
}

/// Compare the exact selected bodies. File digests alone would also
/// flag edits to unrelated siblings in the candidate module.
fn selected_hash(s: &Snapshot, e: &crate::model::Evidence) -> Option<blake3::Hash> {
    let i = s.files.binary_search_by(|d| d.path.cmp(&e.path)).ok()?;
    let body = s.files[i].range(e.line, e.end_line.unwrap_or(e.line));
    Some(blake3::hash(body.as_bytes()))
}

fn obligation(
    c: &crate::model::Connection,
    after: &Report,
    base: &Snapshot,
    proposal: &Snapshot,
) -> Obligation {
    let why = &c.foundations.reasoning;
    let mut changed = Vec::new();
    let linked = after
        .findings
        .iter()
        .flat_map(|h| &h.connections)
        .find(|n| n.record_id == c.record_id);
    if let Some(next) = linked {
        for (a, b) in why
            .alternative_evidence
            .iter()
            .zip(&next.foundations.reasoning.alternative_evidence)
        {
            if a.path != b.path
                || a.symbol != b.symbol
                || selected_hash(base, a) != selected_hash(proposal, b)
            {
                let mut site = b.clone();
                site.role = "proposed_alternative_change".into();
                changed.push(site);
            }
        }
    }
    Obligation {
        proposed_use: crate::query::reach::proposed_use(base, proposal, &c.foundations),
        record_id: c.record_id.clone(),
        must_hold: c.foundations.intent.must_hold.clone(),
        check: c.check.clone(),
        blocker: why.blocker.clone(),
        alternative: why.alternative.clone(),
        caveat: why.caveat.clone(),
        revisit: why.revisit.clone(),
        changed,
    }
}

// Keep the two original consumers in view if the same reuse question
// survived an edit inside the helper. These sites refer to the proposal.
fn shared_change(
    base: &Snapshot,
    proposal: &Snapshot,
    original: &crate::model::Finding,
    after: &Report,
) -> Option<Vec<crate::model::Evidence>> {
    let roles = [
        ("candidate_definition", "changed_helper"),
        ("call", "proposed_caller"),
        ("peer_call", "other_caller"),
    ];
    after
        .findings
        .iter()
        .filter(|f| f.kind == "reuse")
        .find_map(|f| {
            let mut sites = Vec::new();
            for (role, label) in roles {
                let old = original.evidence.iter().find(|e| e.role == role)?;
                let mut next = f
                    .evidence
                    .iter()
                    .find(|e| e.role == role && e.symbol == old.symbol && e.path == old.path)?
                    .clone();
                if role == "candidate_definition"
                    && (old.digest == next.digest
                        || same_body(enclosing_body(base, old)?, enclosing_body(proposal, &next)?))
                {
                    return None;
                }
                next.role = label.into();
                sites.push(next);
            }
            Some(sites)
        })
}

// Compare the actual producer and its readers, even when the same
// positions are still tested. An edit to a different declaration in the
// file changes every digest. Keep that separate from a changed decision.
// None leaves missing, redirected and ambiguous evidence to normal review.
fn result_changes(
    base: &Snapshot,
    proposal: &Snapshot,
    original: &crate::model::Finding,
    after: &Report,
) -> Option<Vec<crate::model::Evidence>> {
    let mut matches = after.findings.iter().filter(|f| {
        f.kind == original.kind
            && f.evidence.len() == original.evidence.len()
            && original
                .evidence
                .iter()
                .zip(&f.evidence)
                .all(|(a, b)| a.path == b.path && a.symbol == b.symbol && a.role == b.role)
    });
    let proposed = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    let mut changed = Vec::new();
    for (old, new) in original.evidence.iter().zip(&proposed.evidence) {
        let role = match old.role.as_str() {
            "producer_origin" => "changed_producer",
            "unpack_test" => "changed_reader",
            _ => continue,
        };
        if old.digest != new.digest
            && !same_body(enclosing_body(base, old)?, enclosing_body(proposal, new)?)
        {
            let mut site = new.clone();
            site.role = role.into();
            changed.push(site);
        }
    }
    if changed.is_empty() {
        // Even identical findings can hide a change in the first operation
        // applied to a value. Bind the same use on each snapshot separately.
        let previous = crate::query::result_branches::recipients(base, original);
        let current = crate::query::result_branches::recipients(proposal, proposed);
        for (i, old) in previous {
            let Some((_, new)) = current.iter().find(|(j, _)| *j == i) else {
                let mut at = proposed.evidence.get(i)?.clone();
                at.role = "unresolved_consumer".into();
                return Some(vec![at]);
            };
            if (old.path != new.path
                || old.symbol != new.symbol
                || old.digest != new.digest
                    && !same_body(enclosing_body(base, &old)?, enclosing_body(proposal, new)?))
                && !changed.contains(new)
            {
                changed.push(new.clone());
            }
        }
    }
    Some(changed)
}

// A changed digest withdraws an evidence set even after a harmless edit.
// Keep the original separating test accessible when the ranking, binding
// or available syntax changes. Compare only the two supplied snapshots.
fn challenges(
    before: &Report,
    after: &Report,
    base: &Snapshot,
    proposal: &Snapshot,
) -> Vec<Challenge> {
    if before.investigation.is_none() || before.snapshot == after.snapshot {
        return vec![];
    }
    let reduced = match (&before.coverage.scope, &after.coverage.scope) {
        (Some(a), Some(b)) => {
            b.entry != a.entry
                || b.incomplete > a.incomplete
                || b.skipped_functions > a.skipped_functions
                || b.unparsed > a.unparsed
                || b.stops.iter().any(|stop| {
                    !a.stops.iter().any(|old| {
                        old.at.path == stop.at.path
                            && old.at.symbol == stop.at.symbol
                            && old.reason == stop.reason
                    })
                })
        }
        _ => false,
    } || after
        .coverage
        .reasons
        .iter()
        .any(|r| !before.coverage.reasons.contains(r));
    let mut out = Vec::new();
    for f in &before.findings {
        let obligations: Vec<_> = f
            .connections
            .iter()
            .map(|c| obligation(c, after, base, proposal))
            .collect();
        let adopted = obligations.iter().any(|o| o.proposed_use.is_some());
        let reconsider = obligations.iter().any(|o| !o.changed.is_empty());
        let stages = match f.kind.as_str() {
            "result_branch" => match result_changes(base, proposal, f, after) {
                Some(changed) if changed.is_empty() && obligations.is_empty() && !reduced => {
                    continue;
                }
                changed => changed.unwrap_or_default(),
            },
            "reuse" => shared_change(base, proposal, f, after).unwrap_or_default(),
            "ranked_prefix" => crate::query::prefix::remaining(base, proposal, f),
            "parallel_result" => crate::query::paired::remaining(base, proposal, f),
            "typed_recipients" => crate::query::dispatch::changed(base, proposal, f),
            "repeated_order" => {
                crate::query::demand::changed(base, proposal, f).unwrap_or_default()
            }
            _ => crate::query::outputs::change(base, proposal, f),
        };
        if !adopted
            && stages.is_empty()
            && !reconsider
            && (after.findings.iter().any(|h| h.id == f.id)
                || obligations.is_empty()
                    && (f.check.is_empty()
                        || matches!(
                            f.kind.as_str(),
                            "lookup" | "file" | "record" | "reopen" | "shared"
                        )))
        {
            continue;
        }
        let Some(at) = f.evidence.first() else {
            continue;
        };
        let similar = after.findings.iter().any(|h| {
            h.kind == f.kind
                && h.evidence.first().is_some_and(|e| {
                    e.path == at.path && e.role == at.role && e.symbol == at.symbol
                })
        });
        let branch = crate::query::reach::branch_change(base, proposal, f);
        let first = stages.first().map(|e| e.role.as_str());
        let (reason, next) = match (f.kind.as_str(), first) {
            ("result_branch", Some("unresolved_consumer")) => (
                "result_consumer_unresolved",
                "The operation receiving this output no longer resolves. Check the coverage gap, binding and arguments before relying on the earlier result.",
            ),
            _ if reduced => (
                "coverage_changed",
                "The selected entry or its coverage changed. Resolve any new gap and trace the original path before judging the result.",
            ),
            ("result_branch", Some("changed_consumer")) => (
                "result_consumer_changed",
                "An operation receiving the unpacked values changed. Replay both outcomes and check what each reader gets, even if the calls and tests stayed the same.",
            ),
            ("result_branch", Some(_)) => (
                "result_path_changed",
                "A producer or reader changed. Replay both outcomes of the original test. Check each reader separately even if the final result still agrees.",
            ),
            ("reuse", Some(_)) => (
                "shared_path_changed",
                "The shared helper changed. Check both callers separately and together. Which effects or failures must still occur, and which caller now pays for the work?",
            ),
            ("ranked_prefix", Some(_)) => (
                "producer_remains",
                "The edited entry still calls an unchanged producer that appends items. Confirm which branch runs. Count items built per returned result and compare grouping before construction against limiting only the final ranking. Include unique inputs and tied scores.",
            ),
            ("parallel_result", Some(_)) => (
                "other_result",
                "Another file still has the original call. Compare the two results on the same boundary input and control. Verify receiver identity, errors and effect order before sharing a rule.",
            ),
            (_, Some("changed_recipient")) => (
                "other_recipient",
                "The proposal changes one receiver while the other implementation remains intact. Count work reaching both before and after the edit. Confirm both see the same item before moving the decision upstream.",
            ),
            (_, Some("proposed_first_call")) => (
                "order_routes",
                "The proposal retains both a direct call and a call inside the helper. A new argument or guard can make the second call a fallback. Count actual builds on a range action with and without a supplied order, and on a no-op. A cheaper algorithm alone can still run twice.",
            ),
            _ if crate::query::platform::changed(f, proposal) => (
                "declarations_changed",
                "The proposal adds type coverage while the API call is unchanged. Verify which compiler options actually apply. Run the same input with and without the method before relying on the oldest supported runtime.",
            ),
            (_, Some("original_first")) => (
                "effect_order_changed",
                "Two standalone calls trade places. Fail each call in turn and compare the visible prefix before retry. Check which state a concurrent reader or callback can observe between them.",
            ),
            (_, Some("removed_call")) => (
                "effect_removed",
                "A standalone call disappears while the rest of the operation stays in place. Verify who now owns its effects. Compare failures, cleanup, retries and observations by other readers.",
            ),
            (_, Some(_)) => (
                "consumption_changed",
                "The proposal removes a wrapper around the same producer expression. Test whether the original took a snapshot or forced work before returning. Inject a failure after one item, mutate the source between reads and check ordering, identity, repeated access and peak memory.",
            ),
            _ if branch.is_some() => (
                "branch_removed",
                "The proposal returns one earlier implementation without the original guard. Replay a case from each arm, especially the displaced one. Compare values, failures and ordered effects before removing the distinction.",
            ),
            _ if adopted => (
                "prior_option_selected",
                "The proposal returns a call to a previously reported option. Reproduce the original blocker first. Compare the proposed result with the original guarantee and test the retry condition separately.",
            ),
            _ if reconsider => (
                "alternative_changed",
                "The proposal changes a previously reported option or dependency. Replay the original failure against both implementations. Check each guarantee before redirecting callers.",
            ),
            _ if similar => (
                "same_question",
                "A similar question remains at this operation. Check what actually changed in the work or behavior.",
            ),
            _ => (
                "not_listed",
                "The earlier question is no longer listed. Check whether the path changed or fell outside the returned results. Replay the original case.",
            ),
        };
        out.push(Challenge {
            stages,
            branch,
            previous: f.id.clone(),
            at: at.clone(),
            reason,
            next,
            check: f.check.clone(),
            obligations,
        });
    }
    out
}

fn read_design(path: &Path, focus: Option<String>) -> Result<design::Input> {
    const LIMIT: usize = 64 << 10;
    let bytes = if path == Path::new("-") {
        ensure!(!io::stdin().is_terminal(), "pipe a design to stdin");
        let mut bytes = Vec::new();
        io::stdin().take(LIMIT as u64 + 1).read_to_end(&mut bytes)?;
        ensure!(bytes.len() <= LIMIT, "design exceeds 64 KiB");
        bytes
    } else {
        workspace::read_bounded(path, LIMIT)?
    };
    design::Input::parse(&bytes, focus)
}

/// Project names in a design are data, never directory names. Additional
/// roots come only from the invocation, each with its own admission policy.
fn projects(
    root: &Path,
    input: &design::Input,
    args: &[String],
) -> Result<BTreeMap<String, PathBuf>> {
    let mut paths = BTreeMap::new();
    let names = input.projects();
    ensure!(
        names.len() == args.len(),
        "supply each named project with --also NAME=DIR"
    );
    for arg in args {
        let (name, dir) = arg.split_once('=').context("expected --also NAME=DIR")?;
        ensure!(
            names.contains(name) && !paths.contains_key(name) && !dir.is_empty(),
            "unknown or repeated project name"
        );
        let path = workspace::root(&root.join(dir))?;
        ensure!(
            path != root && !paths.values().any(|p| p == &path),
            "use distinct project roots"
        );
        paths.insert(name.to_owned(), path);
    }
    for name in std::iter::once("main").chain(names) {
        ensure!(
            input.paths(name).all(workspace::allowed_path),
            "design references must be eligible project-relative paths"
        );
    }
    Ok(paths)
}

pub fn compare(root: &Path, request: Request) -> Result<Comparison> {
    let scan = request.scan || request.design.is_some();
    let no_edits = request.replace.is_empty();
    let stdin = Some(Path::new("-"));
    ensure!(
        request.design.as_deref() != stdin
            || (!request.selection.observe
                && request.from.as_deref() != stdin
                && (no_edits || !request.with.is_empty())),
        "reserve stdin for the design or supply a design file"
    );
    let plan = request
        .design
        .as_deref()
        .map(|p| read_design(p, request.focus))
        .transpose()?;
    let roots = plan
        .as_ref()
        .map(|input| projects(root, input, &request.also))
        .transpose()?
        .unwrap_or_default();
    ensure!(
        !request.selection.observe || (scan && (no_edits || !request.with.is_empty())),
        "use --scan and --with FILE for an observation"
    );
    let sample = request
        .selection
        .observation(request.from.as_deref(), roots.len())?;
    ensure!(
        request.from.as_deref() != Some(Path::new("-")) || no_edits || !request.with.is_empty(),
        "supply --with FILE when the map is on stdin"
    );
    ensure!(
        scan || (request.selection.paths.is_empty() && request.selection.metric.is_none()),
        "use --scan for a structured comparison"
    );
    ensure!(
        (scan || !request.task.trim().is_empty() || request.anchor.is_some())
            && request.task.len() <= 16384,
        "provide a task of at most 16384 bytes or an explicit --anchor"
    );
    ensure!(
        request
            .anchor
            .as_ref()
            .is_none_or(|s| !s.trim().is_empty() && s.len() <= 512),
        "invalid anchor"
    );
    let paths: Vec<_> = request
        .replace
        .iter()
        .map(|v| v.replace('\\', "/"))
        .collect();
    let mut edits = replacements(root, &roots, &paths, &request.with)?;
    let main = edits.remove("main").unwrap_or_default();
    let project = if request.stateless {
        None
    } else {
        Project::open(root)?
    };
    let (cache, records, mode) = if let Some(p) = &project {
        (p.load()?, records::storage::read(p)?, "project")
    } else {
        (Cache::new(), Vec::new(), "stateless")
    };
    let task = if scan {
        Task::structured(
            request
                .anchor
                .as_deref()
                .or_else(|| sample.as_ref().map(crate::query::observed::Sample::entry))
                .or_else(|| {
                    plan.as_ref()
                        .and_then(design::Input::focus)
                        .filter(|_| request.selection.paths.is_empty())
                }),
            request.selection.scope()?,
        )
    } else {
        Task::new(&request.task, request.anchor.as_deref())
    };
    let mut priority = crate::investigation_paths(&task, sample.as_ref());
    append_paths(
        &mut priority,
        main.paths
            .iter()
            .map(String::as_str)
            .chain(plan.iter().flat_map(|p| p.paths("main"))),
    );
    let mut supplied = if let Some(file) = request.from.as_deref() {
        let mut input = crate::initialization::catalog::supplied(file)?;
        input.transient = true;
        Ok(Some(input))
    } else {
        project
            .as_ref()
            .map(crate::initialization::catalog::load)
            .transpose()
    };
    if let Ok(Some(map)) = &supplied {
        crate::map_paths(root, map, &task, &mut priority);
    }
    let max_files = request
        .selection
        .max_files
        .map_or(workspace::DEFAULT_FILES, |n| n as usize);
    let max_bytes = request.selection.bytes();
    let (base, scan) = workspace::budgeted(root, max_files, max_bytes, cache, &priority);
    let mut proposed = compose(&base, scan, &main.paths, main.values)?;
    let timing = sample.as_ref().and_then(|v| v.timing(&task));
    let bound = timing
        .map(|(target, t)| records::timed_source(&base, &target, t))
        .transpose()?;
    if let Ok(Some(map)) = &mut supplied
        && map.transient
    {
        map.captured = crate::query::atlas::contracts::capture(&base, map);
    }
    let mut others = BTreeMap::new();
    // Bound the retained selections instead of refusing another small
    // project. Every root has its own exclusions and independent read
    // budget. The order of the names cannot starve a later dependency.
    let count = roots.len().max(1);
    let other_files = request
        .selection
        .max_files
        .map_or(256.min(12_000 / count), |n| {
            (n as usize).min(150_000.max(4 * n as usize) / count)
        });
    // A wider primary checkout must not multiply the linked-project allowance.
    let linked_budget = request
        .selection
        .max_mib
        .map_or(256 << 20, |_| (4 * max_bytes).max(256 << 20));
    let per_root = request.selection.max_mib.map_or(128 << 20, |_| max_bytes);
    let other_bytes = per_root.min(linked_budget / count);
    let design = if let Some(input) = plan {
        for (name, dir) in &roots {
            let edit = edits.remove(name).unwrap_or_default();
            let mut refs = edit.paths.clone();
            let mut cited = input.paths(name).peekable();
            ensure!(
                cited.peek().is_some(),
                "cite at least one location per additional root"
            );
            append_paths(&mut refs, cited);
            let (s, scan) = workspace::budgeted(dir, other_files, other_bytes, Cache::new(), &refs);
            let next = match compose(&s, scan, &edit.paths, edit.values)? {
                Cow::Borrowed(_) => None,
                Cow::Owned(value) => Some(value),
            };
            others.insert(name.clone(), (s, next));
        }
        // A regular subdirectory can be in both selections. Do not
        // attribute two independent states to the same edited file.
        let selected = std::iter::once((root, &base))
            .chain(
                others
                    .iter()
                    .map(|(name, (s, _))| (roots[name].as_path(), s)),
            )
            .collect::<Vec<_>>();
        for key in &paths {
            let file = key
                .split_once(':')
                .map_or_else(|| root.join(key), |(id, p)| roots[id].join(p));
            let owners = selected
                .iter()
                .filter(|(dir, s)| {
                    let Ok(relative) = file.strip_prefix(dir) else {
                        return false;
                    };
                    let path = relative.to_string_lossy().replace('\\', "/");
                    s.files.binary_search_by(|d| d.path.cmp(&path)).is_ok()
                })
                .count();
            ensure!(
                owners == 1,
                "edited file is admitted under overlapping project roots. Select a single owner"
            );
        }
        Some(input.review(
            &base,
            &proposed,
            &others,
            &records,
            supplied.as_ref().ok().and_then(Option::as_ref),
        )?)
    } else {
        None
    };
    let observed = sample
        .map(|v| v.join_design(&base, &task, design.as_ref()))
        .transpose()?;
    let linked_change = others.values().any(|(_, next)| next.is_some());
    if linked_change && matches!(proposed, Cow::Borrowed(_)) {
        // The caller is unchanged, but the program being tested is not.
        proposed = Cow::Owned(base.clone());
    }
    let ask = |s: &Snapshot, mode: &str| {
        let mut coverage = s.coverage.clone();
        if design.is_some() && task.anchor.is_none() && request.selection.paths.is_empty() {
            return Report::new(mode, &s.id, coverage, Vec::new());
        }
        let mut hits =
            crate::investigate_snapshot(s, &task, request.limit as usize, &records, &mut coverage);
        if mode != "hypothetical" {
            if let Some(observation) = &bound {
                crate::lead_with_bound(&mut hits, observation.clone(), request.limit);
            }
        } else {
            // Even an unchanged function can run under different conditions
            // in a proposal. Preserve the record and its selective standing,
            // but display elapsed bounds only alongside the baseline.
            for h in &mut hits {
                h.time_bound = None;
                for link in &mut h.connections {
                    link.time_bound = None;
                }
                // A receipt may still describe matching anchors while an
                // unrecorded input or a different checkout has changed.
                // Keep its identity and check separate from a new trial.
                if h.kind == "record" && h.recheck.as_ref().is_some_and(|r| r.state == "current") {
                    h.summary =
                        "The cited check is an earlier report. Replay it on the proposal.".into();
                }
                for r in h
                    .recheck
                    .iter_mut()
                    .chain(h.connections.iter_mut().filter_map(|c| c.recheck.as_mut()))
                {
                    if r.state == "current" {
                        r.state = if r.snapshot == base.id {
                            "baseline"
                        } else {
                            "prior"
                        }
                        .into();
                    }
                }
            }
        }
        let unavailable = supplied.is_err();
        if unavailable {
            coverage.note("architecture map unavailable");
        }
        let fallback = crate::query::atlas::catalog::Catalog::default();
        let catalog = supplied
            .as_ref()
            .ok()
            .and_then(|v| v.as_ref())
            .unwrap_or(&fallback);
        let mut context = crate::query::atlas::context::project(
            s,
            &task,
            &hits,
            &records,
            catalog,
            &mut coverage,
        );
        if mode == "hypothetical"
            && let Some(ctx) = &mut context
        {
            for goal in ctx.routes.iter_mut().flat_map(|r| &mut r.goals) {
                if let Some(check) = records
                    .iter()
                    .find(|r| r.id == goal.record_id)
                    .and_then(|r| r.resolve(s).recheck)
                    .filter(|r| r.state == "current")
                {
                    let source = if check.snapshot == base.id {
                        "baseline"
                    } else {
                        "prior"
                    };
                    goal.latest_result = Some(format!("{} ({source})", check.result));
                    if goal.state == "rechecked" {
                        goal.state = source.into();
                    }
                }
            }
        }
        let mut report =
            crate::query::trail::attach(Report::new(mode, &s.id, coverage, hits), s, &task);
        report.context = context;
        if mode != "hypothetical"
            && let Some((counts, question)) = &observed
        {
            report.reported = Some(counts.clone());
            report.investigation = Some(question.clone());
        } else if let Some((counts, question)) = &observed
            && counts.calls > 0
            && let Some(probe) = crate::query::observed::proposal(&base, s, &task, question)
        {
            report.investigation = Some(probe);
        } else if let Some(q) = crate::query::remaining::timed(s, &task, &report) {
            report.investigation = Some(q);
        }
        crate::query::probe::missing(report, &task)
    };
    let mut result = checked_comparison(root, paths.join(", "), &base, proposed, mode, ask)?;
    for (name, (s, _)) in &others {
        ensure!(
            workspace::consistent(&roots[name], other_files, s),
            "named project changed during comparison"
        );
    }
    if linked_change && result.replay_experiment.is_none() {
        result.replay_experiment = Some(ExperimentReplay {
            reason: "dependency_changed",
            next: "A separate project changed. Replay the caller with old and new dependencies, including mixed versions and rollback. Measure the complete combination again.",
        });
    }
    result.design = design;
    if no_edits {
        result.after.mode = "unwritten".into();
    }
    if paths.len() > 1 {
        result.paths = paths;
    }
    Ok(result)
}

fn checked_comparison(
    root: &Path,
    path: String,
    base: &Snapshot,
    proposed: Cow<'_, Snapshot>,
    mode: &str,
    mut ask: impl FnMut(&Snapshot, &str) -> Report,
) -> Result<Comparison> {
    let before = ask(base, mode);
    let after = match &proposed {
        Cow::Borrowed(_) => Report {
            mode: "hypothetical".into(),
            ..before.clone()
        },
        Cow::Owned(snapshot) => ask(snapshot, "hypothetical"),
    };
    ensure!(
        workspace::consistent(
            root,
            base.file_limit.unwrap_or(workspace::DEFAULT_FILES),
            base
        ),
        "sources changed during comparison"
    );
    Ok(Comparison {
        schema: SCHEMA,
        path,
        paths: vec![],
        design: None,
        withdrawn: delta(&before, &after),
        added: delta(&after, &before),
        challenges: challenges(&before, &after, base, &proposed),
        replay_experiment: replay_experiment(&before, &after, base, &proposed),
        before,
        after,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::{self, Input, Inputs};
    #[test]
    fn overlays_change_only_the_requested_input() {
        let inputs = Inputs {
            files: vec![
                Input::new("entry.whim", "a".into()),
                Input::new("test.py", "def foo(): pass".into()),
            ],
            ..Default::default()
        };
        let live = snapshot::build(inputs.clone(), Cache::new());
        let changed = overlay(&live, inputs.clone(), "entry.whim", "b".into()).unwrap();
        assert_ne!(changed.id, live.id);
        assert_eq!(changed.reused, 1);
        assert_eq!(live.files[0].text, "a");
        assert_eq!(
            overlay(&live, inputs, "entry.whim", "a".into()).unwrap().id,
            live.id
        );
    }

    #[test]
    fn unchanged_proposal_borrows_the_baseline_and_changed_sources_still_pass_admission() {
        let live = snapshot::fixture(&[("entry.whim", "a"), ("test.py", "def foo(): pass")]);
        let changed = overlay(&live, Coverage::default(), "entry.whim", "b".into()).unwrap();
        assert_eq!(changed.files[0].text, "b");
        assert!(std::sync::Arc::ptr_eq(&live.files[1], &changed.files[1]));
        let same = overlay(&live, Coverage::default(), "entry.whim", "a".into()).unwrap();
        assert_eq!(same.id, live.id);
        assert!(matches!(same, Cow::Borrowed(_)));
        assert!(
            overlay(
                &live,
                Coverage::default(),
                "entry.whim",
                "token=private\n".into()
            )
            .is_err()
        );
    }

    #[test]
    fn comparison_rejects_an_unrelated_edit_and_never_publishes() {
        use std::fs;
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path();
        let path = "entry.py";
        let text = "def save(): return 0\n";
        fs::write(root.join(path), text).unwrap();
        let peer = root.join("other.py");
        fs::write(&peer, "def other(): return 1\n").unwrap();
        crate::prepare(root).unwrap();
        let project = crate::prepared(root).unwrap();
        let base = workspace::analyze(root, workspace::DEFAULT_FILES, project.load().unwrap());
        let note = records::capture(
            &base,
            "review save",
            "verify",
            "retry",
            &["entry.py:save".into()],
            &[],
        )
        .unwrap();
        records::storage::change(&project, Some(note), None).unwrap();
        let records = records::storage::read(&project).unwrap();
        let image =
            || ["graph.v1", "records.v1.json"].map(|p| fs::read(project.dir.join(p)).unwrap());
        let saved = image();
        let task = Task::new("review save", None);
        for (replacement, expected) in [(text.to_owned(), 1), (text.replace('0', "1"), 2)] {
            fs::write(&peer, "def other(): return 1\n").unwrap();
            let proposed = overlay(&base, Coverage::default(), path, replacement).unwrap();
            let mut calls = 0;
            let result = checked_comparison(
                root,
                path.into(),
                &base,
                proposed,
                "project",
                |snap, mode| {
                    let mut coverage = snap.coverage.clone();
                    let findings =
                        crate::investigate_snapshot(snap, &task, 2, &records, &mut coverage);
                    assert_eq!(
                        findings[0].kind,
                        if calls == 0 { "record" } else { "reopen" }
                    );
                    calls += 1;
                    if calls == 1 {
                        fs::write(&peer, "def other(): return 2\n").unwrap();
                    }
                    Report::new(mode, &snap.id, coverage, findings)
                },
            );
            assert_eq!(calls, expected);
            assert_eq!(
                result.err().unwrap().to_string(),
                "sources changed during comparison"
            );
            assert_eq!(image(), saved);
            assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
        }
    }

    #[test]
    fn retry_after_peer_edit_matches_a_clean_rebuild_and_keeps_check_history() {
        use std::fs;
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let path = "line.py";
        let text = "def amount(x): return x\n";
        let peer = root.join("policy.py");
        fs::write(root.join(path), text).unwrap();
        fs::write(&peer, "def minimum(): return 1\n").unwrap();
        fs::write(root.join("case.txt"), "one item\n").unwrap();
        crate::prepare(root).unwrap();
        let project = crate::prepared(root).unwrap();
        let initial = crate::current(root, &project).unwrap();
        let note = records::capture(
            &initial,
            "item count",
            "policy can vary",
            "check one item",
            &["line.py:amount".into()],
            &["case.txt:1".into()],
        )
        .unwrap();
        let id = note.id.clone();
        records::storage::change(&project, Some(note), None).unwrap();
        records::rechecks::record(
            &project,
            root,
            &initial,
            records::rechecks::Request {
                record_id: &id,
                expected: &initial.id,
                passed: true,
                observation: "one item passed",
                sources: &["policy.py:minimum".into()],
                tests: &[],
                replace_support: false,
            },
        )
        .unwrap();
        let image = || {
            ["graph.v1", "records.v1.json", "rechecks.v1.json"]
                .map(|p| fs::read(project.dir.join(p)).unwrap())
        };
        let saved = image();
        let task = Task::structured(
            None,
            crate::terms::Scope {
                paths: vec![],
                metric: None,
            },
        );
        let evaluate = |cache: Cache, interrupt: bool| {
            let inputs = workspace::read_tree(root, workspace::DEFAULT_FILES, Some(&cache));
            let scan = inputs.coverage.clone();
            let base = snapshot::build(inputs, cache);
            let notes = records::storage::read(&project).unwrap();
            let proposed =
                overlay(&base, scan, path, text.replace("return x", "return x + 1")).unwrap();
            checked_comparison(
                root,
                path.into(),
                &base,
                proposed,
                "project",
                |snap, mode| {
                    let mut coverage = snap.coverage.clone();
                    let hits = crate::investigate_snapshot(snap, &task, 2, &notes, &mut coverage);
                    if interrupt && mode == "project" {
                        assert!(hits.is_empty());
                        fs::write(&peer, "def minimum(): return 2\n").unwrap();
                    }
                    Report::new(mode, &snap.id, coverage, hits)
                },
            )
        };
        let drift = evaluate(project.load().unwrap(), true);
        assert_eq!(
            drift.err().unwrap().to_string(),
            "sources changed during comparison"
        );
        assert_eq!(image(), saved);
        let retry = evaluate(project.load().unwrap(), false).unwrap();
        assert_eq!(retry.before.findings[0].standing, "recheck");
        assert_eq!(retry.before.findings[0].record_id.as_ref(), Some(&id));
        let clean = evaluate(Cache::new(), false).unwrap();
        assert_eq!(
            serde_json::to_value(retry).unwrap(),
            serde_json::to_value(clean).unwrap()
        );
        assert_eq!(image(), saved);
        assert_eq!(fs::read_to_string(root.join(path)).unwrap(), text);
        assert_eq!(
            fs::read_to_string(&peer).unwrap(),
            "def minimum(): return 2\n"
        );
    }
}
