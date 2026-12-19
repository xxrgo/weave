//! Compare independent views of one result or the setup that supplies them.
//! Each observation must fit with all its supporting source locations.
use super::{
    Edge, Graph, Site, Task,
    experiment::{bind_call, fits, label},
    routes,
};
use crate::facts::Pack;
use crate::{
    facts::{GuardedCall, MemberCall, RELATION_BUDGET, Relation, ResultParts},
    model::{Evidence, Observation},
};

fn declared(g: &Graph<'_>, file: usize, function: usize) -> Option<Site> {
    let site = Site { file, function };
    let f = g
        .snapshot
        .files
        .get(file)?
        .entry
        .syntax
        .functions
        .get(function)?;
    (routes::declared(g, site) && label(&f.name) && f.owner.as_deref().is_some_and(label))
        .then_some(site)
}
fn occurrence(g: &Graph<'_>, owner: Site, call: &MemberCall, role: &str) -> Evidence {
    let mut evidence = g.doc(owner).cite(call.line, &call.name, role);
    evidence.column = Some(call.column);
    evidence
}

fn bound(g: &Graph<'_>, file: usize, entry: &GuardedCall) -> Option<(Edge, Site)> {
    bind_call(
        g,
        declared(g, file, entry.function)?,
        &entry.call.name,
        entry.call.line,
        None,
        true,
    )
}
fn pair(g: &Graph<'_>, file: usize, readers: &[GuardedCall; 2]) -> Option<([Edge; 2], Site)> {
    let (a, target) = bound(g, file, &readers[0])?;
    let (b, other) = bound(g, file, &readers[1])?;
    (target == other && a.owner != b.owner).then_some(([a, b], target))
}

// Measured and unmeasured comparisons must resolve exactly the same
// method and both uses. A matching method name alone is insufficient.
fn part_sites(
    g: &Graph<'_>,
    file: usize,
    path: &ResultParts,
    selected: Option<Site>,
    proof: &mut Vec<Evidence>,
) -> Option<[Site; 3]> {
    if selected.is_some_and(|s| s.file != file || !path.involves(s.function)) {
        return None;
    }
    let producer = declared(g, file, path.producer)?;
    let reader = declared(g, file, path.reader.function)?;
    let writer = declared(g, file, path.writer.function)?;
    let doc = g.doc(producer);
    let syntax = &doc.entry.syntax;
    let source = g.function(producer);
    let owner = source.owner.as_deref()?;
    if syntax.masked.contains(owner)
        || !(2..=4).contains(&path.writes.len())
        || path.slot >= path.writes.len()
    {
        return None;
    }
    proof.push(g.cite(producer, source.start, "shared_result"));
    for (site, unpack, role) in [
        (reader, &path.reader, "reader_call"),
        (writer, &path.writer, "writer_call"),
    ] {
        if syntax.replaced(owner, &g.function(site).name)
            || bind_call(g, site, &source.name, unpack.line, None, true)?.1 != producer
        {
            return None;
        }
        let mut span = doc.cite(unpack.line, &source.name, role);
        span.column = Some(unpack.column);
        span.end_line = (unpack.end > unpack.line).then_some(unpack.end);
        proof.push(span);
    }
    proof.push(g.cite(reader, path.returned, "returned_part"));
    for (slot, (field, line)) in path.writes.iter().enumerate() {
        if !label(field) {
            return None;
        }
        let role = if slot == path.slot {
            "matching_write"
        } else {
            "other_write"
        };
        proof.push(doc.cite(*line, field, role));
    }
    Some([producer, reader, writer])
}

fn parts(
    g: &Graph<'_>,
    file: usize,
    path: &ResultParts,
    selected: Option<Site>,
    proof: &mut Vec<Evidence>,
) -> Option<(u8, String, String)> {
    let [producer, reader, writer] = part_sites(g, file, path, selected, proof)?;
    let source = g.function(producer);
    let (same, _) = &path.writes[path.slot];
    let (other, _) = &path.writes[usize::from(path.slot == 0)];
    let (read, write, make) = (
        &g.function(reader).name,
        &g.function(writer).name,
        &source.name,
    );
    let check = format!(
        "{read} returns part {} after unpacking {make}'s result. {write} stores it in .{same} and another part in .{other}. Could you use the full result before those writes?",
        path.slot + 1
    );
    let probe = format!(
        "Match inputs and dispatch. Hold the return fixed and vary the part for .{other}. Call {make} alone, then unpack. Does either step change state or notify observers? Undo may leave notifications. Test both caller orders, misses and failures."
    );
    // The literal is extra corroboration. Reserve space for the measured
    // call or metric before adding it. Never trim either consumer.
    if let Some((line, end)) = path.value
        && line != source.start
    {
        let mut value = g.cite(producer, line, "result_value");
        value.end_line = (end > line).then_some(end);
        proof.push(value);
        if !fits(&check, &probe, proof, 160) {
            proof.pop();
        }
    }
    Some((4, check, probe))
}

fn shared(
    g: &Graph<'_>,
    file: usize,
    readers: &[GuardedCall; 2],
    selected: Option<Site>,
    proof: &mut Vec<Evidence>,
) -> Option<(u8, String, String)> {
    let (calls, target) = pair(g, file, readers)?;
    let name = &g.function(target).name;
    proof.push(g.cite(target, g.function(target).start, "shared_setup"));
    let mut extra = None;
    for (e, reader) in calls.iter().zip(readers) {
        proof.push(g.cite(e.owner, reader.guard, "setup_guard"));
        proof.push(occurrence(g, e.owner, &reader.call, "setup_call"));
        for site in g.nearby_callers(e.owner).take(routes::BREADTH) {
            if !routes::eligible(g, site.owner) || calls.iter().any(|k| k.owner == site.owner) {
                continue;
            }
            let c = g.call(site);
            if (extra.is_none() || selected == Some(site.owner))
                && bind_call(g, site.owner, &c.name, c.line, None, true) == Some((site, e.owner))
            {
                extra = Some(site)
            }
        }
    }
    let mut exercise = String::from(
        "Try each reader first, then both orders on one object. Measure setup, retained bytes and when errors surface on retry.",
    );
    if let Some(e) = extra {
        proof.push(
            g.doc(e.owner)
                .cite(g.call(e).line, &g.call(e).name, "setup_entry"),
        );
        exercise.push_str(&format!(
            " Can {} pay that cost too?",
            g.function(e.owner).name
        ));
    }
    Some((
        3,
        format!(
            "{} and {} guard the same call to {name}. Which work belongs to first use, and which could wait for one reader?",
            g.function(calls[0].owner).name,
            g.function(calls[1].owner).name
        ),
        exercise,
    ))
}

fn compare(
    g: &Graph<'_>,
    file: usize,
    relation: &Relation,
    selected: Option<Site>,
    proof: &mut Vec<Evidence>,
) -> Option<(u8, String, String)> {
    let site = |i| declared(g, file, i);
    match *relation {
        Relation::InputOrder { .. } | Relation::Composed { .. } => None,
        Relation::ResultParts(ref path) => parts(g, file, path, selected, proof),
        Relation::Effects {
            first,
            second,
            reader,
        } => super::effects::compare(g, file, [first, second, reader], selected, proof),
        Relation::StateChoice(ref choice) => {
            let (alt, main, guard) = (&choice.alternate, &choice.result, &choice.guard);
            let reader = site(main.reader)?;
            let supplier = site(main.writer)?;
            let other = site(alt.writer)?;
            let dependent = site(guard.reader)?;
            let group = [reader, supplier, other, dependent];
            if selected.is_some_and(|s| !group.contains(&s))
                || group
                    .iter()
                    .any(|&s| g.function(s).owner != g.function(reader).owner)
            {
                return None;
            }
            let doc = g.doc(reader);
            for (path, write, read) in [
                (alt, "alternate_write", "alternate_read"),
                (main, "state_write", "state_read"),
                (guard, "guard_write", "guard_read"),
            ] {
                if !label(&path.name) {
                    return None;
                }
                proof.push(doc.cite(path.write, &path.name, write));
                proof.push(doc.cite(path.read, &path.name, read));
            }
            let get = &g.function(reader).name;
            let build = &g.function(supplier).name;
            let prepare = &g.function(other).name;
            let check = &g.function(dependent).name;
            Some((
                3,
                format!(
                    "{get} reads .{} assigned by {prepare} or .{} assigned by {build}. Could {get} use {prepare}'s result before {build} runs?",
                    alt.name, main.name
                ),
                format!(
                    "{check} tests .{}, also assigned by {build}. Verify the same receiver and order. Keep {get}'s output fixed and change the input to {check}. Compare both paths alone and together after an edit. Who still needs {build}, and when?",
                    guard.name
                ),
            ))
        }
        Relation::SavedRange(ref range) => {
            let writer = site(range.writer)?;
            let read = site(range.read.function)?;
            let take = site(range.take.function)?;
            let doc = g.doc(writer);
            if !label(&range.positions) || !label(&range.storage) {
                return None;
            }
            for (marker, add) in &range.saves {
                proof.push(occurrence(g, writer, marker, "saved_offset"));
                proof.push(occurrence(g, writer, add, "payload_append"));
            }
            for (method, access, role) in [
                (read, &range.read, "suffix_read"),
                (take, &range.take, "suffix_take"),
            ] {
                proof.push(occurrence(g, method, &access.pop, "offset_pop"));
                proof.push(doc.cite(access.use_at, &range.storage, role));
            }
            Some((5,format!("Could {} keep input ranges instead of appending to {}? {} slices it and {} splits off the tail using offsets from {}.",
                    g.function(writer).name,range.storage,g.function(read).name,g.function(take).name,range.positions),
                    "Test both consumers on nested inputs. Switch checks after storing a value. Try a reused input buffer, a mismatch and recovery. Count copies, retained bytes and the cost of returning owned data.".into()))
        }
        Relation::StateInstall {
            installer,
            line,
            caller,
            index,
        } => {
            let replacement = site(installer)?;
            let from = site(caller)?;
            let call = g.function(from).calls.get(index)?;
            if !label(&call.name) {
                return None;
            }
            proof.push(g.cite(replacement, line, "state_install"));
            proof.push(g.doc(from).cite(call.line, &call.name, "dispatch_check"));
            Some((1,format!("After {} replaces the instance dictionary, does {} still reach the same {} implementation?",
                g.function(replacement).name,g.function(from).name,call.name),
                "Compare a fresh object with a restored one. Trace the actual receiver and count each implementation separately. Check effects, errors and the next operation before removing a call with an unused return.".into()))
        }
        Relation::Rebuild {
            method,
            create,
            visit,
            ref insert,
            destination,
            replace,
            copy,
            ref cloned,
        } => {
            let a = site(method)?;
            let b = site(copy)?;
            let actor = &g.function(a).name;
            let other = &g.function(b).name;
            let write = site(destination)?;
            proof.push(g.cite(a, create, "fresh_storage"));
            proof.push(g.cite(a, visit, "source_loop"));
            proof.push(occurrence(g, a, insert, "output_write"));
            proof.push(g.cite(write, g.function(write).start, "mutable_receiver"));
            proof.push(g.cite(a, replace, "receiver_replace"));
            proof.push(g.cite(b, g.function(b).start, "copy_method"));
            proof.extend(cloned.iter().take(2).map(|l| g.cite(b, *l, "member_copy")));
            Some((
                5,
                format!("Can {actor} reuse storage without making {other} copy more?"),
                "Check which fields are copied. Compare rebuilding and reusing after one large item followed by many small ones. Test with and without copies. Check overlap, positions, errors, retained memory and bytes copied.".into(),
            ))
        }
        Relation::SharedStart { ref readers } => shared(g, file, readers, selected, proof),
        Relation::Policy {
            ref readers,
            ref check,
        } => {
            let mut target = None;
            for row in readers {
                let owner = site(row.function)?;
                let (_, method) = bind_call(g, owner, check, row.call, None, true)?;
                if target
                    .replace(method)
                    .is_some_and(|earlier| earlier != method)
                    || !label(&row.input)
                {
                    return None;
                }
                proof.push(g.cite(owner, row.collection, "policy_loop"));
                if let Some(line) = row.fallback {
                    proof.push(g.doc(owner).cite(line, &row.input, "policy_default"));
                }
                proof.push(g.doc(owner).cite(row.read, &row.input, "policy_input"));
                proof.push(g.doc(owner).cite(row.call, check, "policy_call"));
            }
            let target = target?;
            proof.push(g.cite(target, g.function(target).start, "shared_policy"));
            let [a, b] = readers;
            let left = &g.function(site(a.function)?).name;
            let right = &g.function(site(b.function)?).name;
            let fallback = match (a.fallback, b.fallback) {
                (None, None) => "",
                (Some(_), Some(_)) => return None,
                _ => " Compare supplied and default inputs.",
            };
            Some((
                4,
                format!(
                    "{left} and {right} apply {check} to values from {} and {}. Can the check run before building the other representation?",
                    a.input, b.input
                ),
                format!(
                    "Compare the same key at both calls.{fallback} Try a missing value and a value split or normalized during construction. Which decisions need later data? Keep the full path for those cases."
                ),
            ))
        }
        Relation::Selection {
            selector,
            visit,
            choose,
            caller,
            call,
            read,
            other,
            collection,
            traverse,
            ref member,
        } => {
            let first = site(selector)?;
            let user = site(caller)?;
            let all = site(other)?;
            let select = &g.function(first).name;
            if bind_call(g, user, select, call, None, true)?.1 != first || !label(member) {
                return None;
            }
            proof.push(g.doc(user).cite(call, select, "selector_call"));
            proof.push(g.cite(first, visit, "selection_loop"));
            proof.push(g.cite(first, choose, "selected_item"));
            proof.push(g.doc(user).cite(read, member, "selected_field"));
            proof.push(g.cite(all, collection, "other_loop"));
            proof.push(g.doc(all).cite(traverse, member, "traversed_field"));
            let single = &g.function(user).name;
            let multiple = &g.function(all).name;
            Some((
                4,
                format!("{single} reads .{member} on one item returned by {select}. {multiple} can visit .{member} across items. Can they use the same result?"),
                "Make two matches disagree and reverse their order. Test an empty first match and no match. Compare setup, later failures and retained data before sharing a lookup.".into(),
            ))
        }
        Relation::Conversion {
            entry,
            create,
            factory,
            convert,
            converter,
            ref setup,
            transfer,
            readers,
        } => {
            let adapter = site(entry)?;
            let build = site(factory)?;
            let change = site(converter)?;
            let left = site(readers[0])?;
            let right = site(readers[1])?;
            let (from, to) = (
                g.function(left).owner.as_ref()?,
                g.function(right).owner.as_ref()?,
            );
            let recipe = &g.function(build).name;
            let switch = &g.function(change).name;
            let read = &g.function(left).name;
            let (_, helper) = bind_call(g, change, &setup.name, setup.line, None, true)?;
            proof.push(g.doc(adapter).cite(create, recipe, "factory_call"));
            proof.push(g.cite(build, g.function(build).start, "factory"));
            proof.push(g.doc(adapter).cite(convert, switch, "conversion_call"));
            let mut conversion = g.cite(change, g.function(change).start, "conversion");
            conversion.end_line = Some(transfer);
            proof.push(conversion);
            proof.push(occurrence(g, change, setup, "preparation"));
            proof.push(g.cite(helper, g.function(helper).start, "preparation_definition"));
            proof.push(g.cite(left, g.function(left).start, "earlier_reader"));
            proof.push(g.cite(right, g.function(right).start, "later_reader"));
            Some((
                4,
                format!(
                    "Both {from} and {to} expose {read}. Can you read the result of {from}::{recipe} before {switch}?"
                ),
                format!(
                    "Check whether {} changes the value or performs required work. Compare reading alone, then using the second representation too. Try deferring conversion, count repeated setup and keep validation and failures intact.",
                    setup.name
                ),
            ))
        }
    }
}

pub(super) fn observation(
    g: &Graph<'_>,
    task: &Task,
    selected: Option<Site>,
    comparison: Option<(Site, Site)>,
) -> Option<Observation> {
    let scope = task.scope.as_ref()?;
    let metric = scope.metric.unwrap_or("outcome");
    let mut best = None;
    let mut score = 0;
    let mut remaining = RELATION_BUDGET;
    let files = selected.map_or(0..g.snapshot.files.len(), |s| s.file..s.file + 1);
    for file in files {
        let doc = &g.snapshot.files[file];
        if doc.entry.syntax.relations.is_empty()
            || doc.entry.syntax.incomplete
            || !scope.includes(&doc.path)
            || selected.is_none() && task.anchor.is_some() && task.raw != doc.path
        {
            continue;
        }
        for relation in &doc.entry.syntax.relations {
            if remaining == 0 {
                return best;
            }
            remaining -= 1;
            // An explicitly supplied pair must name these exact methods.
            // Owners on one physical line can have identical source spans.
            if let Some((at, other)) = comparison {
                let matches = at.file == file
                    && other.file == file
                    && match relation {
                        Relation::StateChoice(s) => {
                            s.result.writer == at.function && s.alternate.writer == other.function
                        }
                        Relation::ResultParts(s) => {
                            s.involves(at.function) && s.involves(other.function)
                        }
                        _ => false,
                    };
                if !matches {
                    continue;
                }
            }
            let mut evidence = Vec::new();
            let Some((rank, check, mut follow_up)) =
                compare(g, file, relation, selected, &mut evidence)
            else {
                continue;
            };
            if rank <= score {
                continue;
            }
            if let Some(s) = selected {
                let (lo, hi) = super::experiment::selection(g, s, task);
                if !evidence
                    .iter()
                    .any(|e| e.line <= hi && e.end_line.unwrap_or(e.line) >= lo)
                {
                    continue;
                }
            }
            follow_up.push_str(match metric {
                "elapsed_time" => " Time the whole path.",
                "peak_bytes" => " Measure peak live storage.",
                "throughput" => " Compare completed units per second.",
                _ => "",
            });
            if fits(&check, &follow_up, &evidence, 64) {
                best = Some(Observation {
                    metric: metric.into(),
                    check,
                    follow_up,
                    evidence,
                });
                score = rank;
            }
        }
    }
    best
}

// A complete factory -> local -> conversion is more specific than a name
// match on a line with an outer result constructor. Do not generalize the
// local's type to other call sites or add a global graph edge.
pub(super) fn adapter(
    g: &Graph<'_>,
    owner: Site,
    target: Site,
    line: u32,
    proof: &mut Vec<Evidence>,
) -> Option<Edge> {
    if owner.file != target.file || g.pack(owner) != Pack::Rust {
        return None;
    }
    for relation in g
        .doc(owner)
        .entry
        .syntax
        .relations
        .iter()
        .take(RELATION_BUDGET)
    {
        let Relation::Conversion {
            entry,
            create,
            factory,
            convert,
            converter,
            ..
        } = *relation
        else {
            continue;
        };
        if entry != owner.function {
            continue;
        }
        let indirect = target.function == converter && line == convert;
        if !indirect && (target.function != factory || line != create) {
            continue;
        }
        let name = &g.function(target).name;
        let mut matches = g
            .function(owner)
            .calls
            .iter()
            .enumerate()
            .filter(|(_, c)| c.name == *name && c.line == line);
        let (index, call) = matches.next()?;
        if matches.next().is_some() || call.deferred || call.region != 0 {
            return None;
        }
        if indirect {
            let maker = declared(g, owner.file, factory)?;
            proof.push(
                g.doc(owner)
                    .cite(create, &g.function(maker).name, "factory_call"),
            );
            proof.push(g.cite(maker, g.function(maker).start, "factory"));
        }
        return Some(Edge { owner, index });
    }
    None
}

// Only the reported call is measured. Keep the caller's work or branch
// check intact when adding a second, independently resolved consumer.
pub(super) fn contrast(g: &Graph<'_>, edge: Edge, target: Site, q: &mut Observation) {
    let file = edge.owner.file;
    for relation in g
        .doc(edge.owner)
        .entry
        .syntax
        .relations
        .iter()
        .take(RELATION_BUDGET)
    {
        if let Relation::ResultParts(path) = relation {
            let c = g.call(edge);
            if target.file != file
                || target.function != path.producer
                || q.evidence.iter().any(|e| e.role == "suggested_alternative")
                || c.name != g.function(target).name
                || ![path.reader, path.writer]
                    .iter()
                    .any(|u| u.function == edge.owner.function && u.line == c.line)
            {
                continue;
            }
            let mut proof = Vec::new();
            if let Some([_, reader, writer]) =
                part_sites(g, file, path, Some(edge.owner), &mut proof)
            {
                proof.retain(|e| {
                    !q.evidence.iter().any(|a| {
                        a.path == e.path
                            && a.line == e.line
                            && a.symbol == e.symbol
                            && matches!(a.role.as_str(), "reported_call" | "reported_target")
                    })
                });
                let note = format!(
                    "Hold {}'s return fixed and vary another part stored by {}. Could {} supply both without changing state or notifying observers?",
                    g.function(reader).name,
                    g.function(writer).name,
                    c.name
                );
                super::consumers::extend(q, &note, &proof);
                return;
            }
        }
        let Relation::SharedStart { readers } = relation else {
            continue;
        };
        if let Some((calls, stage)) = pair(g, file, readers)
            && target == stage
            && calls.contains(&edge)
        {
            let idx = usize::from(calls[0] == edge);
            let other = calls[idx];
            let note = format!(
                "{} has the same guarded setup. Test each first and both orders, counting them separately.",
                g.function(other.owner).name
            );
            super::consumers::extend(
                q,
                &note,
                &[occurrence(g, other.owner, &readers[idx].call, "setup_call")],
            );
            return;
        }
    }
}
