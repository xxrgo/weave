//! Simple method candidates only. Namespace and owner are lexical facts,
//! never evidence that two assemblies can see one another.
use crate::{
    facts::{Call, Pack, Site},
    graph::Graph,
    query::routes::{self, Stop},
};

impl Graph<'_> {
    pub(crate) fn csharp_target(&self, caller: Site, call: &Call) -> Result<Site, Stop> {
        let f = self.function(caller);
        let owner = f.owner.as_deref().ok_or(Stop::Receiver)?;
        let signature = f.signature.as_ref().ok_or(Stop::Signature)?;
        let syntax = &self.doc(caller).entry.syntax;
        let shadow = |name: &str| {
            signature.parameters.iter().any(|n| n == name)
                || f.writes.iter().any(|(_, n)| n == name)
                || syntax.masked.contains(name)
        };
        if call.deferred || syntax.incomplete || syntax.masked.contains("*") {
            return Err(Stop::Incomplete);
        }
        let (expected, instance) = match call.receiver.as_deref() {
            None if !shadow(&call.name) => (owner.into(), None),
            None => return Err(Stop::Shadow),
            Some("this") if signature.instance => (owner.into(), Some(true)),
            Some(name)
                if !shadow(name) && name.chars().all(|c| c == '_' || c.is_alphanumeric()) =>
            {
                let target = match owner.rsplit_once("::") {
                    None => name.to_owned(),
                    Some((namespace, _)) => format!("{namespace}::{name}"),
                };
                (target, Some(false))
            }
            _ => return Err(Stop::Receiver),
        };
        let sites = self.definitions.get(&call.name).ok_or(Stop::Missing)?;
        if sites.len() > 64 {
            return Err(Stop::Limit);
        }
        let mut matches = sites.iter().copied().filter(|&s| {
            self.pack(s) == Pack::CSharp && self.function(s).owner.as_ref() == Some(&expected)
        });
        let dest = matches.next().ok_or(Stop::Receiver)?;
        if matches.next().is_some() || dest == caller {
            return Err(Stop::Multiple);
        }
        let sig = self
            .function(dest)
            .signature
            .as_ref()
            .ok_or(Stop::Signature)?;
        if !routes::eligible(self, dest)
            || expected == owner && dest.file != caller.file
            || expected != owner && !sig.exported
            || instance.is_some_and(|v| v != sig.instance)
            || instance.is_none() && sig.instance && !signature.instance
            || call.omitted(sig) != Some(0)
        {
            return Err(Stop::Signature);
        }
        Ok(dest)
    }
}
