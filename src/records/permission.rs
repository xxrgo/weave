//! Authority belongs to the owner outside the checkout. Setup never grants it.
use super::Record;
use crate::store::Project;
use anyhow::{Context, Result, ensure};
use clap::{Subcommand, ValueEnum};
use std::fmt;

#[cfg(not(test))]
mod host;

#[derive(Debug)]
pub(crate) struct Denied(String);
impl fmt::Display for Denied {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "memory/approval: {}. See weave memory status", self.0)
    }
}
impl std::error::Error for Denied {}
fn denied(reason: impl Into<String>) -> anyhow::Error {
    Denied(reason.into()).into()
}

#[derive(Clone, Copy, Debug, ValueEnum, PartialEq, Eq)]
pub(crate) enum Scope {
    /// Only blocked alternatives with a retry condition and a concrete check.
    Alternatives,
    /// All supported report kinds, including measurements.
    Reports,
}
impl Scope {
    fn name(self) -> &'static str {
        match self {
            Self::Alternatives => "alternatives",
            Self::Reports => "reports",
        }
    }
}

#[derive(Clone, Copy, Debug, ValueEnum)]
pub(crate) enum Action {
    Forget,
    Export,
}
impl Action {
    fn name(self) -> &'static str {
        match self {
            Self::Forget => "forget",
            Self::Export => "export",
        }
    }
}

#[derive(Subcommand)]
pub(crate) enum Memory {
    /// Inspect the effective machine policy without reading notebook contents.
    Status,
    /// Owner console only. Enable or change the scope for this checkout.
    Allow { scope: Scope },
    /// Owner console only. Disable access, preserving reports.
    Revoke,
    /// Owner console only. Confirm a waiting single-use request.
    Confirm {
        action: Action,
        id: String,
        token: String,
    },
    /// Request a reviewed copy of one original report on stdout. No network delivery.
    Export { id: String },
}

// Scope is both checkout and notebook specific. Recreating the directory
// at the same path must not carry a previous owner's grant forward.
fn identity(p: &Project) -> Result<String> {
    let mut hash = blake3::Hasher::new();
    hash.update(b"weave-memory-v1\0");
    hash.update(p.dir.as_os_str().as_encoded_bytes());
    let meta = p.dir.symlink_metadata()?;
    ensure!(
        meta.is_dir() && !crate::workspace::link(&meta),
        "unsafe notebook"
    );
    #[cfg(windows)]
    {
        use std::os::windows::{
            fs::{MetadataExt, OpenOptionsExt},
            io::AsRawHandle,
        };
        use windows_sys::Win32::Storage::FileSystem::*;
        let dir = std::fs::OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&p.dir)?;
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: a live directory handle and storage for one result.
        if unsafe { GetFileInformationByHandle(dir.as_raw_handle(), &mut info) } == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(
            info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0,
            "unsafe notebook"
        );
        hash.update(&info.dwVolumeSerialNumber.to_le_bytes());
        hash.update(&info.nFileIndexHigh.to_le_bytes());
        hash.update(&info.nFileIndexLow.to_le_bytes());
        hash.update(&meta.creation_time().to_le_bytes());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        hash.update(&meta.dev().to_le_bytes());
        hash.update(&meta.ino().to_le_bytes());
    }
    Ok(hash.finalize().to_hex().to_string())
}

fn policy(key: &str) -> Result<Option<Scope>> {
    let value = host::read(key).map_err(|e| denied(format!("cannot read owner policy ({e:#})")))?;
    match value.as_deref() {
        None | Some(b"off") => Ok(None),
        Some(b"alternatives") => Ok(Some(Scope::Alternatives)),
        Some(b"reports") => Ok(Some(Scope::Reports)),
        _ => Err(denied("invalid owner policy")),
    }
}
pub(crate) fn status(p: &Project) -> Result<&'static str> {
    Ok(policy(&identity(p)?)?.map_or("off", Scope::name))
}
pub(crate) fn enabled(p: &Project) -> Result<bool> {
    Ok(policy(&identity(p)?)?.is_some())
}
pub(crate) fn require(p: &Project) -> Result<Scope> {
    policy(&identity(p)?)?.ok_or_else(|| denied("project memory is off"))
}
pub(super) fn retain(p: &Project, r: &Record) -> Result<()> {
    if require(p)? == Scope::Alternatives
        && !(r.alternative.is_some()
            && r.revisit.is_some()
            && !r.blocker.is_empty()
            && !r.check.is_empty()
            && r.anchors.iter().any(|a| a.check)
            && (r.alternative_index().is_some() || r.premise().is_some())
            && r.declaration.as_ref().is_none_or(|d| d.serial.is_none()))
    {
        return Err(denied(
            "only grounded alternatives with a blocker, retry condition, test and check are authorized",
        ));
    }
    Ok(())
}

pub(super) fn screen(value: &serde_json::Value) -> Result<()> {
    match value {
        serde_json::Value::String(s) => crate::text::classify(s).map_err(anyhow::Error::msg),
        serde_json::Value::Array(a) => a.iter().try_for_each(screen),
        serde_json::Value::Object(o) => o.values().try_for_each(screen),
        _ => Ok(()),
    }
}

fn proof(key: &str, action: Action, id: &str, token: &str) -> Result<blake3::Hash> {
    ensure!(
        id.len() == 16
            && token.len() == 32
            && id
                .bytes()
                .chain(token.bytes())
                .all(|b| b.is_ascii_hexdigit()),
        "invalid approval reference"
    );
    Ok(blake3::hash(
        format!("{key}/{}/{id}/{token}", action.name()).as_bytes(),
    ))
}

// Only the waiting process accepts the proof. No caller-supplied nonce
// on the destructive side, and no general deletion or export grant.
pub(super) fn once(p: &Project, action: Action, id: &str) -> Result<()> {
    let key = identity(p)?;
    let mut bytes = [0; 16];
    getrandom::fill(&mut bytes).map_err(|_| denied("cannot create approval challenge"))?;
    let token = bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let digest = proof(&key, action, id, &token)?;
    host::wait(
        action.name(),
        id,
        &token,
        &format!("{key}-once"),
        digest.as_bytes(),
    )
    .map_err(|e| denied(format!("{e:#}")))?;
    ensure!(identity(p)? == key, "notebook changed during approval");
    require(p)?;
    Ok(())
}

pub(crate) fn manage(
    p: &Project,
    cmd: Memory,
    json: bool,
    out: &mut impl std::io::Write,
) -> Result<()> {
    let key = identity(p)?;
    let location = p.dir.parent().context("missing project root")?;
    if let Memory::Export { id } = cmd {
        require(p)?;
        let _guard = p.writer()?;
        let record = super::storage::read(p)?
            .into_iter()
            .find(|n| n.id == id)
            .context("unknown report ID")?;
        once(p, Action::Export, &id)?;
        serde_json::to_writer(&mut *out, &record)?;
        writeln!(out)?;
        return Ok(());
    }
    let request = match cmd {
        Memory::Status => None,
        Memory::Allow { scope } => Some((
            key.clone(),
            scope.name().as_bytes().to_vec(),
            format!(
                "Allow local notebook reads and {} with rechecks",
                scope.name()
            ),
        )),
        Memory::Revoke => Some((
            key.clone(),
            b"off".to_vec(),
            "Disable notebook access and preserve history".to_owned(),
        )),
        Memory::Confirm { action, id, token } => {
            require(p)?;
            let digest = proof(&key, action, &id, &token)?;
            Some((
                format!("{key}-once"),
                digest.as_bytes().to_vec(),
                format!("One {} of report {id}, request {token}", action.name()),
            ))
        }
        Memory::Export { .. } => unreachable!(),
    };
    if let Some((target, value, description)) = request {
        let previous = status(p).unwrap_or("unavailable");
        host::confirm(
            &format!("Project {location:?}\nCurrent scope {previous}\n{description}"),
            &key,
        )
        .map_err(|e| denied(format!("{e:#}")))?;
        ensure!(identity(p)? == key, "notebook changed during review");
        host::write(&target, &value)
            .map_err(|e| denied(format!("administrator approval failed ({e:#})")))?;
    }
    let scope = policy(&key)?.map_or("off", Scope::name);
    if json {
        serde_json::to_writer(
            &mut *out,
            &serde_json::json!({"schema":1,"project":location,"identity":key,"scope":scope,
            "prepared":true,"read":scope!="off","recheck":scope!="off","forget":"each","export":"each"}),
        )?;
        writeln!(out)?;
    } else {
        writeln!(
            out,
            "Project {location:?}\nMemory {scope} · {key}\nForget and export require separate one-time approval."
        )?;
    }
    Ok(())
}

// Unit tests use ephemeral projects. The standalone integration test driver
// can additionally simulate changes to external policy across CLI processes.
#[cfg(test)]
mod host {
    use anyhow::{Result, ensure};
    fn dir() -> Option<std::path::PathBuf> {
        std::env::var_os("WEAVE_TEST_MACHINE").map(Into::into)
    }
    pub(super) fn read(key: &str) -> Result<Option<Vec<u8>>> {
        let Some(d) = dir() else {
            return Ok(Some(b"reports".to_vec()));
        };
        match std::fs::read(d.join(key)) {
            Ok(v) => Ok(Some(v)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }
    pub(super) fn write(key: &str, value: &[u8]) -> Result<()> {
        std::fs::write(dir().unwrap().join(key), value)?;
        Ok(())
    }
    pub(super) fn confirm(_: &str, _: &str) -> Result<()> {
        ensure!(dir().is_some(), "owner absent");
        Ok(())
    }
    pub(super) fn wait(action: &str, id: &str, token: &str, key: &str, proof: &[u8]) -> Result<()> {
        if dir().is_some() {
            eprintln!("{action} {id} {token}");
            for _ in 0..200 {
                if read(key)?.as_deref() == Some(proof) {
                    return Ok(());
                }
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            anyhow::bail!("owner absent")
        }
        Ok(())
    }
}
