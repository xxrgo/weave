//! Explicit architecture input. Never read or run another tool on the caller's behalf.
use crate::{
    model::compact,
    query::atlas::catalog::Catalog,
    snapshot::Snapshot,
    store::{self, Project},
    text, workspace,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{self, ErrorKind, IsTerminal, Read},
    path::Path,
};

const NAME: &str = "architecture.v1.json";
const LIMIT: usize = 2 << 20;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Saved {
    version: u8,
    snapshot: String,
    revision: String,
    captured: BTreeMap<String, String>,
    data: Catalog,
}

fn key(id: &str) -> bool {
    (1..=96).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b))
}
fn prose(line: &str) -> bool {
    !line.trim().is_empty() && compact(line, 500) == line && text::classify(line).is_ok()
}
/// A full behavior description can exceed the short statement limit.
/// Retain and check the entire clause, including any exception at the end.
fn description(line: &str) -> bool {
    !line.trim().is_empty()
        && line.chars().count() <= 4096
        && compact(line, 4096) == line
        && text::declaration_prose(line)
}
fn entity(id: &str) -> bool {
    id.len() <= 180 && id.split("::").all(key)
}
fn terms(when: &[crate::model::Condition], bounds: &[crate::model::RuleBound]) -> bool {
    when.len() <= 16
        && when.iter().all(|g| {
            entity(&g.config)
                && (1..=64).contains(&g.any_of.len())
                && g.any_of.iter().all(|v| prose(v) && v.len() <= 96)
        })
        && bounds.len() <= 16
        && bounds.iter().all(|b| {
            entity(&b.measure)
                && prose(&b.unit)
                && b.unit.len() <= 80
                && matches!(b.op.as_str(), "<=" | "<" | ">=" | ">" | "=" | "==" | "!=")
        })
}
pub(super) fn selector(item: &str) -> bool {
    if item.len() > 420
        || item.contains(['#', '[', ']', '{', '}'])
        || !item
            .split('/')
            .all(|v| workspace::safe_part(v) && (!v.contains("**") || v == "**"))
    {
        return false;
    }
    let sanitized = item.replace(['?', '*'], "x");
    workspace::allowed_path(&sanitized)
}
pub(super) fn reference(target: &str) -> bool {
    let (file, symbol) = target
        .split_once(['#', ':'])
        .map_or((target, None), |(p, v)| (p, Some(v)));
    workspace::allowed_path(file)
        && !file.contains(['?', '*', '#'])
        && symbol.is_none_or(|v| {
            !v.is_empty()
                && compact(v, 160) == v
                && v.chars()
                    .all(|c| c.is_alphanumeric() || "_.:-$".contains(c))
        })
}
fn validate(data: &mut Catalog) -> Result<()> {
    ensure!(
        data.components.len() <= 512
            && data.rules().count() <= 1024
            && data.omitted_bindings <= 65536,
        "architecture input too large"
    );
    let mut ids = BTreeSet::new();
    let mut selectors = BTreeSet::new();
    data.components.sort_by(|a, b| a.id.cmp(&b.id));
    for c in &mut data.components {
        ensure!(
            key(&c.id) && ids.insert(c.id.clone()) && prose(&c.statement),
            "expected a unique component ID and a short, safe statement"
        );
        ensure!(
            c.forbids.len() <= 64 && c.uses.len() <= 128,
            "provide at most 64 restrictions and 128 dependencies per component"
        );
        c.owns.sort();
        c.uses.sort();
        c.uses.dedup();
        c.forbids.sort();
        c.forbids.dedup();
        for item in &c.owns {
            ensure!(
                selector(item) && selectors.insert(item.clone()),
                "use distinct eligible relative paths or directory/** selectors"
            );
        }
    }
    ensure!(selectors.len() <= 4096, "too many ownership selectors");
    crate::query::atlas::ownership::validate_tree(&data.components)?;
    data.patterns = crate::query::atlas::ownership::compile(data)?;
    for c in &data.components {
        ensure!(
            c.forbids
                .iter()
                .chain(&c.uses)
                .all(|id| id != &c.id && ids.contains(id))
                && c.reasons
                    .iter()
                    .all(|(k, v)| c.forbids.contains(k) && prose(v)),
            "invalid component restriction"
        );
    }
    ensure!(
        data.contracts.len() <= 2048,
        "too many architecture contracts"
    );
    data.contracts.sort_by(|a, b| a.id.cmp(&b.id));
    let mut contracts = BTreeSet::new();
    let mut budget = 8192usize;
    for item in &mut data.contracts {
        ensure!(
            entity(&item.id)
                && contracts.insert(item.id.clone())
                && key(&item.kind)
                && prose(&item.statement)
                && item.because.as_deref().is_none_or(prose)
                && item.alternatives.iter().chain(&item.gaps).all(|v| prose(v)),
            "invalid contract ID, statement or rationale"
        );
        ensure!(
            item.scope.len() <= 64
                && item.scope.iter().all(|id| ids.contains(id))
                && item.relations.len() <= 128
                && item.relations.iter().all(|r| key(&r.kind) && entity(&r.to))
                && item.alternatives.len() <= 16
                && item.gaps.len() <= 32,
            "invalid or excessive contract scope, links, gaps or alternatives"
        );
        ensure!(
            terms(&item.when, &item.bounds)
                && item.description.as_deref().is_none_or(description)
                && item.pre.len() + item.post.len() + item.errors.len() <= 128
                && item.pre.iter().chain(&item.post).all(|v| prose(v))
                && item.errors.iter().all(|(k, v)| prose(k) && prose(v))
                && item
                    .purposes
                    .iter()
                    .all(|(k, v)| (item.at.contains(k) || item.tests.contains(k)) && prose(v))
                && item.omitted_code <= 65536
                && item.omitted_tests <= 65536,
            "invalid condition, bound, purpose or behavior clause"
        );
        for keys in [&mut item.at, &mut item.tests] {
            keys.sort();
            keys.dedup();
            ensure!(
                keys.len() <= 128 && keys.len() <= budget,
                "too many contract references"
            );
            budget -= keys.len();
            for target in keys {
                ensure!(
                    reference(target),
                    "supply an eligible file, file#symbol or file:line range"
                );
            }
        }
    }
    let mut entities = BTreeSet::new();
    let mut count = 0usize;
    for list in [&mut data.constraints, &mut data.invariants] {
        list.sort_by(|a, b| a.entity.cmp(&b.entity));
        for rule in list {
            ensure!(
                key(&rule.entity)
                    && entities.insert(rule.entity.clone())
                    && prose(&rule.statement)
                    && rule.description.as_deref().is_none_or(description)
                    && terms(&rule.when, &rule.bounds)
                    && rule.category.as_deref().is_none_or(key)
                    && !rule.scope.is_empty(),
                "invalid architecture rule"
            );
            rule.scope.sort();
            rule.scope.dedup();
            count += rule.scope.len();
            ensure!(
                count <= 4096
                    && rule.scope.iter().all(|id| ids.contains(id)
                        || (id.len() <= 160
                            && id.contains("::")
                            && id
                                .bytes()
                                .all(|b| b.is_ascii_alphanumeric() || b"._-:".contains(&b)))),
                "invalid or unknown architecture scope"
            );
        }
    }
    Ok(())
}

fn terms_lost(c: &crate::model::Contract) -> bool {
    c.relations.iter().any(|link| match link.kind.as_str() {
        "when" => !c.when.iter().any(|gate| gate.config == link.to),
        "bounds" => !c.bounds.iter().any(|limit| limit.measure == link.to),
        _ => false,
    })
}
fn complete(mut data: Catalog) -> Result<Catalog> {
    validate(&mut data)?;
    ensure!(
        !data.contracts.iter().any(terms_lost),
        "missing configuration or measure details. Supply a fresh full export"
    );
    for rule in data.rules() {
        if let Ok(index) = data
            .contracts
            .binary_search_by_key(&rule.entity.as_str(), |c| c.id.as_str())
        {
            let c = &data.contracts[index];
            ensure!(
                c.when == rule.when && c.bounds == rule.bounds,
                "inconsistent contract and rule conditions"
            );
        }
    }
    Ok(data)
}
pub(crate) fn supplied(input: &Path) -> Result<Catalog> {
    let bytes = if input == Path::new("-") {
        ensure!(!io::stdin().is_terminal(), "pipe a map to standard input");
        let mut buf = Vec::new();
        io::stdin().take(LIMIT as u64 + 1).read_to_end(&mut buf)?;
        ensure!(buf.len() <= LIMIT, "architecture input exceeds limit");
        buf
    } else {
        workspace::read_bounded(input, LIMIT)?
    };
    // Accept the component projection of a larger exporter (including AEL).
    // Irrelevant metadata is neither interpreted nor retained.
    let value: serde_json::Value =
        serde_json::from_slice(bytes.strip_prefix(&[239, 187, 191]).unwrap_or(&bytes))
            .context("expected a UTF-8 architecture map")?;
    if value.get("view").is_some_and(|v| v == "query") {
        return complete(super::import::declarations(value)?);
    }
    if value.get("system").is_some()
        || value.get("corpus_status").is_some()
        || value.get("forbidden_effects").is_some()
    {
        ensure!(
            value
                .get("corpus_status")
                .is_none_or(|status| status == "complete"),
            "incomplete architecture export"
        );
        ensure!(
            value.get("contracts").is_none(),
            "use one architecture format at a time"
        );
        return complete(super::import::compact::load(value)?);
    }
    let data:Catalog=serde_json::from_value(value).map_err(|_|anyhow::anyhow!("expected components with id, owns, statement and optional forbids, constraints and invariants"))?;
    complete(data)
}

fn read(project: &Project) -> Result<Option<Saved>> {
    let file = project.dir.join(NAME);
    match file.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
        Ok(_) => {}
    }
    let bytes = workspace::read_bounded(&file, LIMIT)?;
    let mut saved: Saved =
        serde_json::from_slice(&bytes).context("invalid architecture map, original preserved")?;
    ensure!(
        matches!(saved.version, 1 | 2)
            && saved.snapshot.len() == 64
            && saved.snapshot.bytes().all(|b| b.is_ascii_hexdigit()),
        "incompatible architecture map"
    );
    if saved.version == 1 {
        validate(&mut saved.data)?;
    } else {
        saved.data = complete(saved.data)?;
    }
    saved.data.captured = std::mem::take(&mut saved.captured);
    ensure!(
        saved.data.revision().as_deref().unwrap_or("empty") == saved.revision,
        "invalid architecture revision, original preserved"
    );
    Ok(Some(saved))
}

pub(crate) fn load(project: &Project) -> Result<Catalog> {
    let Some(saved) = read(project)? else {
        return Ok(Catalog::default());
    };
    let mut data = saved.data;
    if saved.version == 1 {
        // Keep the original revision available for explicit guarded replacement.
        // A previously discarded gate value cannot be reconstructed from its name.
        data.legacy_revision = Some(saved.revision);
        let unsafe_ids = data
            .contracts
            .iter()
            .filter(|c| terms_lost(c))
            .map(|c| c.id.clone())
            .collect::<BTreeSet<_>>();
        data.contracts.retain(|c| !unsafe_ids.contains(&c.id));
        data.constraints.retain(|r| !unsafe_ids.contains(&r.entity));
        data.invariants.retain(|r| !unsafe_ids.contains(&r.entity));
    }
    Ok(data)
}
pub(crate) fn save<T>(
    project: &Project,
    root: &Path,
    s: &Snapshot,
    mut data: Catalog,
    expected: &str,
    replace: Option<&str>,
    render: impl FnOnce(&Catalog) -> Result<T>,
) -> Result<T> {
    ensure!(
        s.id == expected,
        "snapshot changed. Inspect the current map first"
    );
    let _guard = project.writer()?;
    let previous = read(project)?;
    if let Some(old) = &previous
        && replace.is_none()
        && serde_json::to_vec(&old.data)? == serde_json::to_vec(&data)?
    {
        data.captured = old.data.captured.clone();
    } else {
        data.captured = crate::query::atlas::contracts::capture(s, &data);
    }
    let id = data.revision().unwrap_or_else(|| "empty".into());
    let prior = previous
        .as_ref()
        .map(|p| p.revision.as_str())
        .filter(|id| *id != "empty");
    ensure!(
        prior == Some(&id) || prior == replace,
        "architecture changed. Review weave map before supplying --replace REVISION"
    );
    // A failed projection or a concurrent edit must leave the old map intact.
    let result = render(&data)?;
    ensure!(
        workspace::consistent(root, workspace::DEFAULT_FILES, s),
        "inputs changed during map save"
    );
    if previous
        .as_ref()
        .is_some_and(|r| r.version == 2 && r.revision == id)
    {
        return Ok(result);
    }
    let next = Saved {
        version: 2,
        revision: id,
        snapshot: s.id.clone(),
        captured: data.captured.clone(),
        data,
    };
    let bytes = serde_json::to_vec(&next)?;
    ensure!(
        bytes.len() <= LIMIT,
        "architecture input exceeds storage limit"
    );
    store::atomic(&project.dir, NAME, &bytes)?;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::query::atlas::catalog::Component;
    use std::fs;

    #[test]
    fn a_source_edit_while_projecting_the_map_prevents_publication() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let file = root.join("ship.rs");
        fs::write(&file, "fn start(){}\n").unwrap();
        let project = Project::setup(root).unwrap();
        let snapshot = workspace::analyze(root, workspace::DEFAULT_FILES, project.load().unwrap());
        let data = Catalog {
            components: vec![Component {
                id: "shipping".into(),
                parent: None,
                owns: vec!["ship.rs".into()],
                statement: "Ship orders".into(),
                uses: vec![],
                forbids: vec![],
                reasons: BTreeMap::new(),
            }],
            ..Catalog::default()
        };
        let result = save(&project, root, &snapshot, data, &snapshot.id, None, |_| {
            fs::write(&file, "fn start(){ send(); }\n").unwrap();
            Ok(())
        });
        assert!(result.unwrap_err().to_string().contains("inputs changed"));
        assert!(!project.dir.join(NAME).exists());
    }
}
