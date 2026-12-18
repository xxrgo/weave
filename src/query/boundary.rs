//! A boundary matters when two inputs can become indistinguishable.
//! The caller decides whether that distinction is part of the contract.
use super::{Edge, Finding, Graph, Site, reuse, through};
use crate::facts::{DefaultRule, ValueFlow};

pub(super) fn decision(g: &Graph<'_>, site: Site) -> Option<Finding> {
    let f = g.function(site);
    let ValueFlow::Default { line, input, rule } = f.flow.as_deref()? else {
        return None;
    };
    // This observation is confined to this exact declaration. Its callers
    // must independently resolve to it, even if another file reuses the name.
    if !super::routes::eligible(g, site) {
        return None;
    }
    let (behavior, cases, alternative) = match rule {
        DefaultRule::Truthy => (
            format!("takes the fallback when {input} is zero, false or an empty string"),
            "missing, zero, false and empty input",
            "If absence alone needs a default, preserve explicit values until the caller chooses a policy.",
        ),
        DefaultRule::Nullish => (
            format!("uses one fallback when {input} is null or undefined"),
            "null, undefined and an explicit default",
            "Keep absence distinct from an explicit default until the caller can choose.",
        ),
        DefaultRule::Unwrap => (
            format!("calls a defaulting unwrap method on {input}"),
            "a missing or failed value and a successful default",
            "Keep the original variant until the caller decides how to handle it.",
        ),
    };
    Some(
        Finding {
            kind: "boundary".into(),
            standing: "question".into(),
            summary: format!("{} {behavior}.", f.name),
            alternative: alternative.into(),
            objection:
                "Confirm which values can reach this code and which callers rely on the default."
                    .into(),
            check: format!(
                "Compare {cases} before and after {}. Which distinctions must survive?",
                f.name
            ),
            evidence: vec![
                g.cite(site, f.start, "target"),
                g.cite(site, *line, "decision"),
            ],
            ..Default::default()
        }
        .finish(),
    )
}

fn local(g: &Graph<'_>, site: Site, name: &str) -> Option<(Edge, Site)> {
    let mut edges = g
        .function(site)
        .calls
        .iter()
        .enumerate()
        .filter(|(_, c)| c.name == name);
    let (index, c) = edges.next()?;
    if edges.next().is_some() || c.receiver.is_some() || reuse::common_name(name) {
        return None;
    }
    let edge = Edge { owner: site, index };
    let dest = g.single_target(site, name)?;
    (dest != site
        && through::eligible(g, dest)
        && through::bound(g, edge, dest)
        && !through::cyclic(g, dest, &[edge]))
    .then_some((edge, dest))
}

pub(super) fn find(g: &Graph<'_>, site: Site) -> Option<Finding> {
    let f = g.function(site);
    let flow = f.flow.as_deref()?;
    if !through::eligible(g, site) {
        return None;
    }
    match flow {
        ValueFlow::Default { .. } => decision(g, site),
        ValueFlow::Compose { source, adapter } => {
            let (a, producer) = local(g, site, source)?;
            let (b, consumer) = local(g, site, adapter)?;
            let mut hit = decision(g, consumer)?;
            hit.summary = format!(
                "{} sends the result of {source} to {adapter}. {}",
                f.name, hit.summary
            );
            hit.alternative = format!(
                "For a different policy, reuse {source} before {adapter}. Keep the existing path for callers that need its defaults."
            );
            hit.check = format!(
                "Verify the bindings. Capture the value leaving {source}. {}",
                hit.check
            );
            hit.evidence = vec![
                g.cite(site, f.start, "target"),
                g.cite(site, g.call(a).line, "producer_call"),
                g.cite(producer, g.function(producer).start, "producer"),
                g.cite(site, g.call(b).line, "consumer_call"),
                g.cite(consumer, g.function(consumer).start, "consumer"),
                hit.evidence.pop()?,
            ];
            Some(hit.finish())
        }
        ValueFlow::Forward { target } => {
            let (edge, dest) = local(g, site, target)?;
            let Some(mut hit) = decision(g, dest) else {
                return bypass(g, site, edge, dest);
            };
            hit.summary = format!(
                "{} forwards its input directly to {target}. {}",
                f.name, hit.summary
            );
            hit.alternative = format!(
                "Check whether {} needs its own public contract. Keep default handling at the boundary that knows what absence means.",
                f.name
            );
            hit.evidence
                .insert(0, g.cite(site, g.call(edge).line, "entry_call"));
            Some(hit.finish())
        }
    }
}

// A forwarding body alone says little. Require both a client and another
// production path that already calls the same operation directly.
fn bypass(g: &Graph<'_>, site: Site, forward: Edge, dest: Site) -> Option<Finding> {
    let layer = g.function(site);
    if layer.owner.is_some()
        || layer.calls.len() != 1
        || g.doc(site)
            .line(layer.start.saturating_sub(1).max(1))
            .starts_with("#[")
    {
        return None;
    }
    let client = super::reach::callers(g, site)
        .into_iter()
        .find(|e| e.owner != dest)?;
    let direct = super::reach::callers(g, dest).into_iter().find(|e| {
        e.owner != site
            && e.owner != client.owner
            && matches!(
                g.function(e.owner).flow.as_deref(),
                Some(ValueFlow::Forward { .. })
            )
    })?;
    let name = &layer.name;
    let target = &g.function(dest).name;
    let caller = &g.function(client.owner).name;
    let peer = &g.function(direct.owner).name;
    Some(Finding{
        kind:"bypass".into(), standing:"question".into(),
        summary:format!("{caller} uses {name}, which forwards its only input to {target}. {peer} already calls {target} directly."),
        alternative:format!("Try routing {caller} straight to {target}. What responsibility would remain in {name}?"),
        objection:"The layer may preserve a public API, instrumentation, type conversions or a replacement point. Check external callers.".into(),
        check:format!("Verify both bindings. Compare {caller} with and without {name} on success and failure. Preserve output, effect order and compatibility."),
        evidence:vec![g.cite(client.owner,g.call(client).line,"caller"),g.cite(site,layer.start,"target"),g.cite(site,g.call(forward).line,"forward"),g.cite(direct.owner,g.call(direct).line,"direct_call"),g.cite(dest,g.function(dest).start,"candidate_definition")],..Default::default()
    }.finish())
}
