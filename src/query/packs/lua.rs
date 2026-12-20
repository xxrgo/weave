//! Resolve an admitted Lua module before looking for its exported name.
//! These are static call candidates, independent of the runtime's searchers.
use crate::{
    facts::{Call, Import, Site},
    graph::Graph,
    model::Evidence,
    query::routes::{self, Stop},
    snapshot::Snapshot,
};

fn module(s: &Snapshot, binding: &Import) -> Result<usize, Stop> {
    let name = binding
        .origin
        .as_ref()
        .ok_or(Stop::Shadow)?
        .replace('.', "/");
    let mut found = None;
    for root in ["", "src/", "lua/"] {
        for suffix in [".lua", "/init.lua"] {
            let path = format!("{root}{name}{suffix}");
            if let Ok(file) = s.files.binary_search_by(|d| d.path.cmp(&path))
                && found.replace(file).is_some()
            {
                return Err(Stop::Multiple);
            }
        }
    }
    found.ok_or(Stop::Missing)
}

fn imported<'a>(
    s: &'a Snapshot,
    caller: Site,
    call: &Call,
) -> Result<Option<(&'a Import, bool)>, Stop> {
    let local = call.receiver.as_ref().unwrap_or(&call.name);
    let sy = &s.files[caller.file].entry.syntax;
    let scoped = sy
        .lua
        .as_ref()
        .and_then(|lua| lua.scoped.get(&caller.function));
    let mut imports = sy
        .imports
        .iter()
        .map(|i| (i, false))
        .chain(scoped.into_iter().flatten().map(|i| (i, true)))
        .filter(|(i, _)| &i.local == local);
    let first = imports.next();
    if imports.next().is_some() {
        return Err(Stop::Multiple);
    }
    Ok(first)
}

struct Export<'a> {
    file: usize,
    owner: Option<&'a str>,
    name: &'a str,
    line: u32,
}

fn exported<'a>(s: &'a Snapshot, binding: &'a Import, call: &'a Call) -> Result<Export<'a>, Stop> {
    let file = module(s, binding)?;
    let sy = &s.files[file].entry.syntax;
    if sy.incomplete {
        return Err(Stop::Incomplete);
    }
    let lua = sy.lua.as_ref().ok_or(Stop::Origin)?;
    if lua
        .returned_table
        .as_ref()
        .is_some_and(|(n, _)| sy.masked.contains(n))
    {
        return Err(Stop::Shadow);
    }
    let key = match (call.receiver.as_ref(), binding.remote.as_ref()) {
        (Some(_), Some(_)) => return Err(Stop::Receiver),
        (Some(_), None) => call.name.as_str(),
        (None, Some(field)) => field.as_str(),
        (None, None) => "",
    };
    if lua
        .returned_table
        .as_ref()
        .is_some_and(|(table, _)| sy.masked.contains(&format!("{table}.{key}")))
    {
        return Err(Stop::Shadow);
    }
    if let Some((name, line)) = lua.exports.get(key) {
        if let Some((table, _)) = &lua.returned_table
            && !name.contains("::")
            && sy
                .functions
                .iter()
                .any(|f| f.name == key && f.owner.as_ref() == Some(table))
        {
            return Err(Stop::Multiple);
        }
        let (owner, name) = name
            .rsplit_once("::")
            .map_or((None, name.as_str()), |(o, n)| (Some(o), n));
        return Ok(Export {
            file,
            owner,
            name,
            line: *line,
        });
    }
    let (owner, line) = lua.returned_table.as_ref().ok_or(Stop::Origin)?;
    if key.is_empty() || sy.masked.contains(owner) {
        return Err(Stop::Origin);
    }
    Ok(Export {
        file,
        owner: Some(owner),
        name: key,
        line: *line,
    })
}

impl Graph<'_> {
    /// A scoped require can explain a stopped route even when there is no
    /// definition to index. Do not reveal paths outside the admitted inputs.
    pub(in crate::query) fn lua_import(&self, caller: Site, call: &Call) -> bool {
        !matches!(imported(self.snapshot, caller, call), Ok(None))
    }

    /// Only schedules incoming calls under the remote spelling. Each use
    /// still has to pass the complete binding and argument checks below.
    pub(crate) fn lua_remote<'a>(s: &'a Snapshot, caller: Site, call: &'a Call) -> Option<&'a str> {
        let (binding, _) = imported(s, caller, call).ok()??;
        let name = exported(s, binding, call).ok()?.name;
        (name != call.name).then_some(name)
    }

    pub(crate) fn lua_target(
        &self,
        caller: Site,
        call: &Call,
        proof: Option<&mut Vec<Evidence>>,
    ) -> Result<Site, Stop> {
        let from = self.doc(caller);
        let f = self.function(caller);
        let sig = f.signature.as_ref().ok_or(Stop::Signature)?;
        let sy = &from.entry.syntax;
        let lua = sy.lua.as_ref().ok_or(Stop::Origin)?;
        if call.deferred || sy.incomplete {
            return Err(Stop::Incomplete);
        }
        let local = call.receiver.as_ref().unwrap_or(&call.name);
        if sig.parameters.contains(local)
            || lua.hidden.contains(&(caller.function, local.clone()))
            || f.writes.iter().any(|(_, n)| n == local)
            || sy.masked.contains(local)
            || call
                .receiver
                .as_ref()
                .is_some_and(|r| sy.masked.contains(&format!("{r}.{}", call.name)))
            || sy.masked.contains("_ENV")
        {
            return Err(Stop::Shadow);
        }
        let import = imported(self.snapshot, caller, call)?;
        let (file, owner, name, export) = if let Some((binding, scoped)) = import {
            let use_line = if scoped || lua.script == Some(caller.function) {
                call.line
            } else {
                f.start
            };
            if binding.line > use_line || proof.is_none() {
                return Err(Stop::Origin);
            }
            if scoped
                && (sig.parameters.iter().any(|n| n == "require")
                    || f.writes.iter().any(|(_, n)| n == "require"))
            {
                return Err(Stop::Shadow);
            }
            let value = exported(self.snapshot, binding, call)?;
            if value.file == caller.file {
                return Err(Stop::Origin);
            }
            (
                value.file,
                value.owner,
                value.name,
                Some((binding, value.line)),
            )
        } else {
            let owner = match call.receiver.as_deref() {
                Some("self") if sig.instance => Some(f.owner.as_deref().ok_or(Stop::Receiver)?),
                Some(n) if lua.tables.get(n).is_some_and(|line| *line <= f.start) => Some(n),
                Some(_) => return Err(Stop::Receiver),
                None => None,
            };
            (caller.file, owner, call.name.as_str(), None)
        };
        let target = &self.snapshot.files[file];
        let facts = &target.entry.syntax;
        let module = facts.lua.as_ref().ok_or(Stop::Origin)?;
        if facts.masked.contains(owner.unwrap_or(name))
            || facts.masked.contains("_ENV")
            || owner.is_some() && facts.masked.contains(&format!("self.{name}"))
            || owner.is_some_and(|o| facts.masked.contains(&format!("{o}.{name}")))
        {
            return Err(Stop::Shadow);
        }
        let sites = self.definitions.get(name).ok_or(Stop::Missing)?;
        let sites = routes::local_sites(sites, file);
        if sites.len() > 64 {
            return Err(Stop::Limit);
        }
        let mut matches = sites
            .iter()
            .copied()
            .filter(|s| self.function(*s).owner.as_deref() == owner);
        let dest = matches.next().ok_or(Stop::Origin)?;
        if Some(dest.function) == module.script {
            return Err(Stop::Origin);
        }
        if matches.next().is_some() || caller == dest {
            return Err(Stop::Multiple);
        }
        let function = self.function(dest);
        if !routes::eligible(self, dest) {
            return Err(Stop::Signature);
        }
        let params = function.signature.as_ref().ok_or(Stop::Signature)?;
        // Lua binds the function independently of missing trailing arguments.
        // Keep only written arguments for data flow. A final call can supply
        // multiple values, so padding the evidence with nil would be unsound.
        if call.implicit_self != params.instance
            || call.named.is_some()
            || call.args.len() > params.parameters.len()
            || call.args.iter().any(|a| a.is_empty() || a == "...")
        {
            return Err(Stop::Signature);
        }
        if owner.is_none()
            && module.locals.contains(name)
            && function.start > export.map_or(f.start, |(_, line)| line)
        {
            return Err(Stop::Origin);
        }
        if let Some(table) = owner
            && table != "return"
            && module.tables.get(table).is_none_or(|l| *l > function.start)
        {
            return Err(Stop::Receiver);
        }
        if let Some((binding, line)) = export
            && let Some(proof) = proof
        {
            proof.push(from.cite(binding.line, &binding.local, "import"));
            if let Some((table, returned)) = &module.returned_table
                && *returned != line
            {
                proof.push(target.cite(*returned, table, "module_return"));
            }
            proof.push(target.cite(line, name, "export"));
        }
        Ok(dest)
    }
}
