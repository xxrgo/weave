//! Join an actual read to a differently named field in a second product.
//! Both definitions must survive resolution, even when the imports are aliases.
use super::{
    Edge, Graph, Site,
    experiment::{bind_call, fits, label},
    routes,
};
use crate::{
    facts::{FieldSource, OutputUse},
    model::{Evidence, Observation},
};

fn sources<'a>(g: &Graph<'a>, s: Site) -> impl Iterator<Item = &'a FieldSource> {
    let fields = &g.doc(s).entry.syntax.field_sources;
    let start = fields.partition_point(|e| e.function < s.function);
    fields[start..]
        .iter()
        .take_while(move |e| e.function == s.function)
}

fn valid(g: &Graph<'_>, site: Site, field: &FieldSource) -> bool {
    let f = g.function(site);
    routes::eligible(g, site)
        && label(&field.field)
        && label(&field.operation)
        && field.local.as_ref().is_none_or(|(name, _)| {
            label(name) && f.writes.iter().filter(|(_, v)| v == name).count() == 1
        })
        && f.signature.as_ref().is_some_and(|s| {
            !s.instance
                && s.parameters.len() == 1
                && !f.writes.iter().any(|(_, v)| v == &s.parameters[0])
        })
}

fn calculation(g: &Graph<'_>, site: Site, field: &FieldSource) -> Option<Site> {
    let (_, dest) = bind_call(g, site, &field.operation, field.line, None, false)?;
    Some(dest)
}

fn reader(g: &Graph<'_>, site: Site, field: &str) -> Option<(Edge, u32)> {
    for e in g.nearby_callers(site).take(routes::BREADTH) {
        let c = g.call(e);
        let Some(h) = &g.function(e.owner).handoff else {
            continue;
        };
        if matches!(&h.output,OutputUse::Member(k) if k==field)
            && c.line == h.producer.1
            && c.name == h.producer.0
            && routes::eligible(g, e.owner)
            && bind_call(g, e.owner, &c.name, c.line, None, false) == Some((e, site))
        {
            return Some((e, h.line));
        }
    }
    None
}

pub(super) struct Peer {
    question: String,
    proof: Vec<Evidence>,
}

impl Peer {
    pub fn add(self, q: &mut Observation, prefix: &str) -> bool {
        let check = format!("{prefix}{}", self.question);
        let follow = format!(
            "Check bindings, input values, units and setup costs. {}",
            q.follow_up
        );
        let mut evidence = q.evidence.clone();
        evidence.extend(self.proof);
        if !fits(&check, &follow, &evidence, 64) {
            return false;
        }
        q.check = check;
        q.follow_up = follow;
        q.evidence = evidence;
        true
    }
}

pub(super) fn peer(g: &Graph<'_>, edge: Edge, source: Site) -> Option<Peer> {
    let h = g.function(edge.owner).handoff.as_ref()?;
    let OutputUse::Member(name) = &h.output else {
        return None;
    };
    let c = g.call(edge);
    if h.producer.0 != c.name || h.producer.1 != c.line {
        return None;
    }
    let ours = sources(g, source).find(|v| v.field == *name)?;
    if !valid(g, source, ours) {
        return None;
    }
    let (key, common) = if ours.receiver_type.is_none() {
        let def = calculation(g, source, ours)?;
        (&g.function(def).name, Some(def))
    } else {
        (&ours.operation, None)
    };
    let candidates = g.field_sources.get(key)?;
    if candidates.len() > routes::BREADTH {
        return None;
    }
    let mut found = None;
    for &(file, index) in candidates {
        let syntax = &g.snapshot.files.get(file)?.entry.syntax;
        let input = syntax.field_sources.get(index)?;
        let site = Site {
            file,
            function: input.function,
        };
        if site.function >= syntax.functions.len()
            || site == source
            || site == edge.owner
            || Some(site) == common
            || input.field == ours.field
            || g.family(site) != g.family(source)
            || input.receiver_type != ours.receiver_type
            || !valid(g, site, input)
            || common.is_some() && calculation(g, site, input) != common
        {
            continue;
        }
        let Some((read, line)) = reader(g, site, &input.field) else {
            continue;
        };
        if found.is_some() {
            return None;
        }
        let span = |mut e: Evidence, v: &FieldSource| {
            if let Some((_, end)) = &v.local
                && *end > e.line
            {
                e.end_line = Some(*end);
            }
            e
        };
        let mut proof = vec![span(
            g.doc(source).cite(ours.line, name, "field_input"),
            ours,
        )];
        let basis = if let Some(s) = common {
            proof.push(g.cite(s, g.function(s).start, "field_calculation"));
            format!("call {key} on their input")
        } else {
            format!("call .{key}() on the same declared input type")
        };
        proof.push(span(g.cite(site, input.line, "peer_input"), input));
        if line != g.call(read).line {
            proof.push(g.cite(read.owner, g.call(read).line, "peer_call"));
        }
        proof.push(g.doc(read.owner).cite(line, &input.field, "peer_field"));
        let other = &g.function(site).name;
        let caller = &g.function(edge.owner).name;
        let question = format!(
            "{} and {other} {basis} for .{name} and .{}. Could {caller} use the result from {other}?",
            g.function(source).name,
            input.field
        );
        found = Some(Peer { question, proof });
    }
    found
}
