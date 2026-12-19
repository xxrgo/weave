//! Resolve a relative module before consulting any declaration names. Only
//! admitted paths participate. No package execution or filesystem fallback.
use crate::{
    facts::{Call, Import, Pack, Site},
    graph::Graph,
    model::Evidence,
    query::routes::{self, Stop},
    snapshot::{Document, Snapshot},
};

const MAX_MODULES: usize = 4;

fn relative(from: &str, specifier: &str) -> Option<String> {
    if !(specifier.starts_with("./") || specifier.starts_with("../")) {
        return None;
    }
    let mut parts = from.split('/').collect::<Vec<_>>();
    parts.pop()?;
    for segment in specifier.split('/') {
        match segment {
            "." => (),
            "" => return None,
            ".." => {
                parts.pop()?;
            }
            name => parts.push(name),
        }
    }
    Some(parts.join("/"))
}

fn module(snapshot: &Snapshot, from: &Document, import: &Import) -> Result<usize, Stop> {
    let base =
        relative(&from.path, import.origin.as_deref().ok_or(Stop::Origin)?).ok_or(Stop::Origin)?;
    let files = &snapshot.files;
    let find = |path: &str| files.binary_search_by(|d| d.path.as_str().cmp(path)).ok();
    if let Some(i) = find(&base) {
        return (files[i].pack == Pack::JavaScript)
            .then_some(i)
            .ok_or(Stop::Origin);
    }
    // An explicit extension cannot silently turn into another implementation.
    if base
        .rsplit('/')
        .next()
        .is_none_or(|stem| stem.contains('.'))
    {
        return Err(Stop::Missing);
    }
    // Node's extensionless require does not probe .cjs or .mjs. Project
    // specific loaders and package entry points require other evidence.
    let suffixes: &[&str] = if import.require {
        &["js"]
    } else {
        &["js", "jsx", "ts", "tsx"]
    };
    let mut found = None;
    for stem in [&base, &format!("{base}/index")] {
        for ext in suffixes {
            if let Some(i) = find(&format!("{stem}.{ext}"))
                && found.replace(i).is_some()
            {
                return Err(Stop::Multiple);
            }
        }
        if import.require && found.is_some() {
            break;
        }
        if stem == &base
            && (find(&format!("{base}/package.json")).is_some()
                || import.require && find(&format!("{base}.json")).is_some())
        {
            return Err(Stop::Origin);
        }
    }
    found.ok_or(Stop::Missing)
}

fn binding<'a>(bindings: &'a [Import], name: &str) -> Result<Option<&'a Import>, Stop> {
    let mut matching = bindings.iter().filter(|b| b.local == name);
    let one = matching.next();
    if matching.next().is_some() {
        return Err(Stop::Multiple);
    }
    Ok(one)
}

fn spelling(b: &Import) -> &String {
    b.remote.as_ref().unwrap_or(&b.local)
}

/// The name index uses this result only to schedule candidate callers. The
/// declaration, shadowing, signature and test checks still run on every use.
struct Export<'a> {
    file: usize,
    name: &'a String,
    local: bool,
    steps: Vec<(usize, &'a Import, &'static str)>,
}

fn export_path<'a>(
    snapshot: &'a Snapshot,
    from: usize,
    import: &'a Import,
) -> Result<Export<'a>, Stop> {
    let source = &snapshot.files[from];
    let mut file = module(snapshot, source, import)?;
    let mut name = spelling(import);
    let mut visited = [from; MAX_MODULES];
    let mut steps = Vec::new();
    for depth in 0..MAX_MODULES {
        if file == from || visited[..depth].contains(&file) {
            return Err(Stop::Origin);
        }
        visited[depth] = file;
        let doc = &snapshot.files[file];
        let syntax = &doc.entry.syntax;
        if doc.declarations_only {
            return Err(Stop::Origin);
        }
        if syntax.incomplete {
            return Err(Stop::Incomplete);
        }
        if !import.require
            && let Some(forward) = binding(&syntax.reexports, name)?
        {
            if syntax.functions.iter().any(|f| {
                f.owner.is_none()
                    && f.name == *name
                    && f.signature.as_ref().is_some_and(|sig| sig.exported)
            }) {
                return Err(Stop::Multiple);
            }
            if steps.is_empty() {
                steps.push((from, import, "import"));
            }
            name = spelling(forward);
            if forward.origin.is_some() {
                steps.push((file, forward, "reexport"));
                file = module(snapshot, doc, forward)?;
                continue;
            }
            if let Some(inner) = binding(&syntax.imports, name)? {
                if inner.require
                    || syntax.masked.contains(name)
                    || syntax
                        .functions
                        .iter()
                        .any(|f| f.owner.is_none() && f.name == *name)
                {
                    return Err(Stop::Shadow);
                }
                steps.push((file, forward, "reexport"));
                steps.push((file, inner, "import"));
                name = spelling(inner);
                file = module(snapshot, doc, inner)?;
                continue;
            }
            steps.push((file, forward, "export"));
            return Ok(Export {
                file,
                name,
                local: true,
                steps,
            });
        }
        return Ok(Export {
            file,
            name,
            local: false,
            steps,
        });
    }
    Err(Stop::Limit)
}

impl Graph<'_> {
    pub(crate) fn js_remote<'a>(
        s: &'a Snapshot,
        file: usize,
        import: &'a Import,
    ) -> Option<&'a String> {
        Some(export_path(s, file, import).ok()?.name)
    }

    /// Secondary consumers that can't display intermediate bindings can
    /// request a direct edge only. Never discard an import to fit a limit.
    pub(crate) fn js_target(
        &self,
        from: usize,
        import: &Import,
        call: &Call,
        proof: Option<&mut Vec<Evidence>>,
    ) -> Result<Site, Stop> {
        let source = &self.snapshot.files[from];
        if call.deferred
            || call.receiver.is_some()
            || source.entry.syntax.masked.contains(&import.local)
        {
            return Err(Stop::Shadow);
        }
        let Export {
            file,
            name,
            local,
            steps,
        } = export_path(self.snapshot, from, import)?;
        if proof.is_none() && !steps.is_empty() {
            return Err(Stop::Origin);
        }
        let syntax = &self.snapshot.files[file].entry.syntax;
        if syntax.masked.contains(name) {
            return Err(Stop::Shadow);
        }
        let sites = self.definitions.get(name).ok_or(Stop::Missing)?;
        let start = sites.partition_point(|s| s.file < file);
        let mut candidates = sites[start..]
            .iter()
            .take_while(|s| s.file == file)
            .filter(|s| self.function(**s).owner.is_none());
        let site = *candidates.next().ok_or(Stop::Origin)?;
        if candidates.next().is_some() {
            return Err(Stop::Multiple);
        }
        let function = self.function(site);
        let sig = function.signature.as_ref().ok_or(Stop::Signature)?;
        let exported = if import.require {
            syntax
                .commonjs
                .as_ref()
                .is_some_and(|v| v.iter().filter(|s| *s == name).count() == 1)
        } else {
            sig.exported || local
        };
        if !exported || !routes::eligible(self, site) {
            return Err(Stop::Origin);
        }
        if call.omitted(sig) != Some(0) || call.args.iter().any(|s| s.starts_with("...")) {
            return Err(Stop::Signature);
        }
        if let Some(via) = proof {
            via.extend(
                steps
                    .into_iter()
                    .map(|(i, b, role)| self.snapshot.files[i].cite(b.line, &b.local, role)),
            );
        }
        Ok(site)
    }
}
