//! Resolve supplied selectors against the admitted snapshot only. No filesystem globbing.
use super::catalog::{Catalog, Component};
use crate::model::AreaLabel;
use anyhow::{Context, Result, ensure};
use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug)]
pub(crate) struct Patterns {
    index: GlobSet,
    rules: Vec<(String, String, (usize, u8))>,
}

pub(crate) fn compile(data: &Catalog) -> Result<Option<Patterns>> {
    let mut builder = GlobSetBuilder::new();
    let mut rules = vec![];
    for c in &data.components {
        for selector in &c.owns {
            let base = selector.strip_suffix("/**").unwrap_or(selector);
            if !base.contains(['*', '?']) {
                continue;
            }
            ensure!(rules.len() < 1024, "too many wildcard selectors");
            let fixed = selector
                .split('/')
                .take_while(|s| !s.contains(['*', '?']))
                .count();
            let priority = if selector.contains("**") { 1 } else { 2 };
            let glob = GlobBuilder::new(selector)
                .literal_separator(true)
                .backslash_escape(false)
                .build()
                .context("invalid ownership pattern")?;
            builder.add(glob);
            rules.push((c.id.clone(), selector.clone(), (fixed, priority)));
        }
    }
    if rules.is_empty() {
        return Ok(None);
    }
    Ok(Some(Patterns {
        index: builder
            .build()
            .context("ownership patterns exceed limits")?,
        rules,
    }))
}

impl Patterns {
    /// Return the most specific owner, or withhold ownership at a tie.
    pub(super) fn best<'a>(
        &'a self,
        path: &str,
        mut winner: Option<&'a str>,
        mut priority: (usize, u8),
        matched: &mut BTreeSet<&'a str>,
    ) -> (Option<&'a str>, bool) {
        let mut conflict = false;
        for idx in self.index.matches(path) {
            let (owner, selector, score) = &self.rules[idx];
            matched.insert(selector.as_str());
            if *score > priority {
                priority = *score;
                winner = Some(owner);
                conflict = false;
            } else if *score == priority && winner != Some(owner.as_str()) {
                conflict = true;
            }
        }
        if conflict {
            (None, true)
        } else {
            (winner, false)
        }
    }
    pub(super) fn len(&self) -> usize {
        self.rules.len()
    }
}

pub(crate) fn validate_tree(components: &[Component]) -> Result<()> {
    let parents = components
        .iter()
        .map(|c| (c.id.as_str(), c.parent.as_deref()))
        .collect::<BTreeMap<_, _>>();
    for c in components {
        let mut node = c.parent.as_deref();
        let mut depth = 0;
        while let Some(name) = node {
            depth += 1;
            ensure!(
                name != c.id && depth <= 64,
                "component parent cycle or depth limit"
            );
            node = *parents.get(name).context("unknown component parent")?;
        }
    }
    Ok(())
}

/// The nearest declaration supplies the displayed reason. Rules on
/// individual operations are never widened to their component tree.
pub(super) fn inherit(labels: &mut BTreeMap<String, AreaLabel>) {
    let parents = labels
        .iter()
        .filter_map(|(name, label)| Some((name.clone(), label.parent.clone()?)))
        .collect::<BTreeMap<_, _>>();
    for (name, parent) in &parents {
        let mut inherited = Vec::new();
        let mut node = Some(parent);
        while let Some(id) = node {
            let a = &labels[id];
            for banned in &a.forbids {
                if !a.inherited.contains_key(banned) {
                    inherited.push((banned.clone(), id.clone(), a.reasons.get(banned).cloned()));
                }
            }
            node = parents.get(id);
        }
        let target = labels.get_mut(name).unwrap();
        let mut used = target.forbids.iter().cloned().collect::<BTreeSet<_>>();
        for (ban, owner, why) in inherited {
            if used.insert(ban.clone()) {
                if let Some(why) = why {
                    target.reasons.insert(ban.clone(), why);
                }
                target.inherited.insert(ban, owner);
            }
        }
        target.forbids = used.into_iter().collect();
    }
}
