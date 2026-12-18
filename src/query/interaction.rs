//! A pair of independent guards and concrete opposing test inputs can
//! motivate one additional case. No inference about coverage or correctness.
use super::{Finding, Graph, Site, compact, entry, through};

#[derive(Clone, Copy)]
struct Flag<'a> {
    index: usize,
    name: &'a str,
    active: bool,
    line: u32,
}

impl Flag<'_> {
    fn matches(self, arg: &str) -> Option<bool> {
        match arg {
            "True" | "true" => Some(self.active),
            "False" | "false" => Some(!self.active),
            _ => None,
        }
    }
    fn role(self) -> &'static str {
        if self.active {
            "when_true"
        } else {
            "when_false"
        }
    }
}

/// Deliberately narrow. Two adjacent top-level flag decisions, no compound
/// predicates, mutually exclusive arms, reassignment, or intervening exit.
fn pair<'a>(g: &Graph<'a>, site: Site) -> Option<[Flag<'a>; 2]> {
    let f = g.function(site);
    let doc = g.doc(site);
    let params = through::parameters(g, site)?;
    if params.split(',').count() > 7 || f.guards.len() > 32 {
        return None;
    }
    let mut conditions = f.guards.iter().copied().filter(|&at| g.condition(site, at));
    let (first, last) = (conditions.next()?, conditions.next()?);
    if conditions.next().is_some()
        || f.exits.iter().any(|&at| at >= first && at < last)
        || f.loops.iter().any(|&at| at <= last)
        || last <= first
    {
        return None;
    }
    let leading = |at| {
        let line = doc.range(at, at);
        line.len() - line.trim_start().len()
    };
    if leading(first) != leading(last) {
        return None;
    }
    let flag = |line| {
        let raw = doc.line(line).strip_prefix("if")?;
        if !raw.starts_with([' ', '(']) {
            return None;
        }
        let flag = raw
            .trim()
            .trim_end_matches([':', '{'])
            .trim()
            .trim_matches(['(', ')'])
            .trim();
        let negative = flag.strip_prefix("not ").or_else(|| flag.strip_prefix('!'));
        let name = negative.unwrap_or(flag).trim();
        if name.is_empty()
            || !name.chars().all(|c| c == '_' || c.is_alphanumeric())
            || f.writes.iter().any(|(_, n)| n == name)
        {
            return None;
        }
        let index = params
            .split(',')
            .position(|p| p.split(':').next().is_some_and(|n| n.trim() == name))?;
        Some(Flag {
            line,
            index,
            name,
            active: negative.is_none(),
        })
    };
    let flags = [flag(first)?, flag(last)?];
    (flags[0].index != flags[1].index).then_some(flags)
}

pub(super) fn find(g: &Graph<'_>, site: Site) -> Option<Finding> {
    let f = g.function(site);
    if g.test_only(site)
        || g.doc(site).entry.syntax.incomplete
        || f.guards.len() < 2
        || !(2..=64).contains(&super::reach::caller_count(g, &f.name))
    {
        return None;
    }
    let ambiguous = g.single_target(site, &f.name) != Some(site);
    if ambiguous && !super::routes::eligible(g, site) {
        return None;
    }
    let flags = pair(g, site)?;
    let mut examples = [None, None];
    for edge in g.nearby_callers(site) {
        if !g.test_only(edge.owner) {
            continue;
        }
        let test = g.function(edge.owner);
        if !test.is_test
            || g.doc(edge.owner).entry.syntax.incomplete
            || if ambiguous || g.call(edge).name != f.name {
                super::routes::resolve(g, edge) != Ok(site)
            } else {
                !entry::plausible(g, edge, site)
            }
        {
            return None;
        }
        let c = g.call(edge);
        let left = flags[0].matches(c.args.get(flags[0].index)?)?;
        let right = flags[1].matches(c.args.get(flags[1].index)?)?;
        if left && right {
            return None;
        }
        if left != right
            && !c.deferred
            && g.doc(edge.owner)
                .entry
                .syntax
                .test_inputs
                .contains(&(edge.owner.function, edge.index))
        {
            examples[usize::from(right)].get_or_insert(edge);
        }
    }
    let [Some(left), Some(right)] = examples else {
        return None;
    };
    let mut evidence = vec![g.cite(site, f.start, "target")];
    for (i, edge) in [left, right].iter().copied().enumerate() {
        let flag = flags[i];
        evidence.push(g.doc(site).cite(flag.line, flag.name, flag.role()));
        evidence.push(g.doc(edge.owner).cite(
            g.call(edge).line,
            &f.name,
            if i == 0 {
                "first_example"
            } else {
                "second_example"
            },
        ));
    }
    let name = compact(&f.name, 54);
    let assignment = |flag: Flag<'_>| format!("{}={}", compact(flag.name, 48), flag.active);
    Some(Finding{
        kind:"interaction".into(),standing:"question".into(),
        summary:format!("Separate assertions exercise the two flag inputs to {name}. What happens together?"),
        alternative:"Reuse the two existing cases to check the combined state before changing either path.".into(),
        objection:"The combination may be unreachable. An indirect or parameterized test may already cover it.".into(),
        check:format!("Confirm both flags can coexist. Exercise {name} with {} and {}. Compare the result and effect order against both individual cases.",assignment(flags[0]),assignment(flags[1])),
        evidence,..Finding::default()
    }.finish())
}
