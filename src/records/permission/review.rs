//! A trusted host asks the human. No transcript, prose, project setting or hook
//! is treated as consent. An account process can relay a decision, so this
//! protects against stale or misdirected approvals, not a malicious client.
use super::{Scope, denied, host, identity, machine_policy};
use crate::store::Project;
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::time::{SystemTime, UNIX_EPOCH};

const TTL: u64 = 3600;

fn current(issued: u64, now: u64) -> bool {
    now.checked_sub(issued).is_some_and(|age| age < TTL)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Pending {
    issued: u64,
    digest: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Account {
    schema: u8,
    checkout: String,
    scope: Option<Scope>,
    pending: Option<Pending>,
}

struct Access {
    machine: Option<Scope>,
    account: Account,
}

impl Access {
    fn load(p: &Project, key: &str) -> Result<Self> {
        let machine = machine_policy(key)?;
        let root = p.dir.parent().context("missing project root")?;
        let account = match host::read_account(root, key)
            .map_err(|e| denied(format!("cannot read account policy ({e:#})")))?
        {
            None => Account {
                schema: 1,
                checkout: key.to_owned(),
                scope: None,
                pending: None,
            },
            Some(bytes) => {
                let record: Account =
                    serde_json::from_slice(&bytes).map_err(|_| denied("invalid account policy"))?;
                if record.schema != 1 || record.checkout != key {
                    return Err(denied("incompatible account policy or wrong checkout"));
                }
                record
            }
        };
        Ok(Self { machine, account })
    }

    fn effective(&self) -> Scope {
        match (self.machine, self.account.scope) {
            (Some(limit), Some(choice)) => limit.min(choice),
            (Some(value), None) | (None, Some(value)) => value,
            (None, None) => Scope::Off,
        }
    }

    fn digest(&self, scope: Scope, id: &str, issued: u64) -> Result<String> {
        let input = serde_json::to_vec(&(
            "weave-account-review-v1",
            &self.account.checkout,
            self.machine,
            self.account.scope,
            scope,
            id,
            issued,
        ))?;
        Ok(blake3::hash(&input).to_hex().to_string())
    }
}

pub(super) fn policy(p: &Project) -> Result<Scope> {
    Ok(Access::load(p, &identity(p)?)?.effective())
}

pub(super) fn decide(
    p: &Project,
    key: &str,
    scope: Scope,
    approval: Option<&str>,
    json: bool,
    out: &mut impl std::io::Write,
) -> Result<()> {
    // One state replacement consumes the pending review and updates scope.
    // A second caller cannot reuse it or race a report writer in this checkout.
    let _lock = p.writer()?;
    let mut access = Access::load(p, key)?;
    if access.machine.is_some_and(|limit| scope > limit) {
        return Err(denied(
            "requested access exceeds the administrator's policy",
        ));
    }
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let review = if let Some(id) = approval {
        let pending = access
            .account
            .pending
            .take()
            .ok_or_else(|| denied("no pending account review"))?;
        if id.len() != 32
            || !id.bytes().all(|b| b.is_ascii_hexdigit())
            || !current(pending.issued, now)
            || access.digest(scope, id, pending.issued)? != pending.digest
        {
            return Err(denied(
                "review expired or does not match the checkout, policy and scope",
            ));
        }
        access.account.scope = Some(scope);
        None
    } else {
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).map_err(|_| denied("cannot create account review"))?;
        let id = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        access.account.pending = Some(Pending {
            issued: now,
            digest: access.digest(scope, &id, now)?,
        });
        Some((scope, id, now + TTL))
    };
    ensure!(
        identity(p)? == key,
        "notebook changed during account review"
    );
    if machine_policy(key)? != access.machine {
        return Err(denied("administrator policy changed during review"));
    }
    let bytes = serde_json::to_vec(&access.account)?;
    host::write_account(p.dir.parent().context("missing project root")?, key, &bytes)
        .map_err(|e| denied(format!("cannot save account policy ({e:#})")))?;
    describe(p, key, review, json, out)
}

pub(super) fn describe(
    p: &Project,
    key: &str,
    review: Option<(Scope, String, u64)>,
    json: bool,
    out: &mut impl std::io::Write,
) -> Result<()> {
    ensure!(identity(p)? == key, "notebook changed during approval");
    let root = p.dir.parent().context("missing project root")?;
    let access = Access::load(p, key)?;
    let scope = access.effective();
    if json {
        let mut result = serde_json::json!({
            "schema":1, "project":root, "identity":key, "prepared":true, "scope":scope,
            "account_scope":access.account.scope, "machine_scope":access.machine,
            "read":scope!=Scope::Off, "recheck":scope!=Scope::Off, "forget":"each", "export":"each",
        });
        if let Some((requested, id, expires)) = review {
            result["requested_scope"] = serde_json::json!(requested);
            result["request_id"] = id.into();
            result["expires_at_unix"] = expires.into();
        }
        serde_json::to_writer(&mut *out, &result)?;
        writeln!(out)?;
    } else {
        writeln!(out, "Project {root:?}\nMemory {} · {key}", scope.name())?;
        writeln!(
            out,
            "Account {} · machine {}",
            access.account.scope.map_or("inherit", Scope::name),
            access.machine.map_or("unset", Scope::name)
        )?;
        if let Some((requested, id, _)) = review {
            writeln!(
                out,
                "Requested for this account · {}. Access unchanged. Review expires in one hour.",
                requested.name()
            )?;
            writeln!(
                out,
                "Only after explicit owner approval in this checkout, run weave memory apply {} --approval {id}",
                requested.name()
            )?;
        }
        writeln!(out, "Forget and export require separate one-time approval.")?;
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn review_time_must_be_in_the_original_hour() {
    assert!(current(100, 100));
    assert!(current(100, 3699));
    assert!(!current(100, 3700));
    assert!(!current(100, 99));
}
