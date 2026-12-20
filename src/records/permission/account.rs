//! Unix account grants live outside the checkout, in a user-private directory.
//! Use the actual account home rather than a checkout-controlled environment.
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, OsStr},
    fs,
    io::{ErrorKind, Write},
    os::unix::{
        ffi::OsStrExt,
        fs::{DirBuilderExt, MetadataExt},
    },
    path::{Path, PathBuf},
};

fn account_home() -> Result<(libc::uid_t, PathBuf)> {
    let mut buffer = vec![0u8; 65536];
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // SAFETY: getpwuid_r initializes the output on success and writes the
    // pointed-to strings into the live buffer. Copy the home before returning.
    let (uid, home) = unsafe {
        let uid = libc::geteuid();
        let code = libc::getpwuid_r(
            uid,
            entry.as_mut_ptr(),
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &mut found,
        );
        ensure!(code == 0 && !found.is_null(), "account lookup failed");
        let home = entry.assume_init().pw_dir;
        ensure!(!home.is_null(), "account home unavailable");
        (
            uid,
            PathBuf::from(OsStr::from_bytes(CStr::from_ptr(home).to_bytes())),
        )
    };
    ensure!(home.is_absolute(), "invalid account home");
    Ok((uid, home))
}

fn directory(root: &Path, create: bool) -> Result<Option<(libc::uid_t, PathBuf)>> {
    let (uid, home) = account_home()?;
    let home = match home.canonicalize() {
        Err(e) if !create && e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other.context("account home unavailable")?,
    };
    let dir = home.join(".weave-memory");
    ensure!(
        !dir.starts_with(root) && !root.starts_with(&dir),
        "account store overlaps checkout"
    );
    if create {
        let meta = home.metadata()?;
        ensure!(
            meta.uid() == uid && meta.mode() & 0o022 == 0,
            "unsafe account home"
        );
        if let Err(e) = fs::DirBuilder::new().mode(0o700).create(&dir)
            && e.kind() != ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
    }
    let meta = match dir.symlink_metadata() {
        Err(e) if !create && e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    ensure!(
        meta.is_dir() && meta.uid() == uid && meta.mode() & 0o077 == 0,
        "unsafe account store"
    );
    Ok(Some((uid, dir)))
}

pub(crate) fn read_account(root: &Path, key: &str) -> Result<Option<Vec<u8>>> {
    let Some((uid, dir)) = directory(root, false)? else {
        return Ok(None);
    };
    let path = dir.join(key);
    let meta = match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        other => other?,
    };
    ensure!(
        meta.is_file() && meta.uid() == uid && meta.mode() & 0o077 == 0,
        "unsafe account policy"
    );
    Ok(Some(crate::workspace::read_bounded(&path, 2048)?))
}

pub(crate) fn write_account(root: &Path, key: &str, data: &[u8]) -> Result<()> {
    let (_, dir) = directory(root, true)?.context("account store unavailable")?;
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(data)?;
    file.as_file().sync_all()?;
    file.persist(dir.join(key)).map_err(|e| e.error)?;
    Ok(())
}
