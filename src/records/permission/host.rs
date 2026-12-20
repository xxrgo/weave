//! Only the owner console can change machine policy. Neither checkout data nor
//! user-controlled environment variables select the policy store.
use anyhow::{Result, ensure};
use std::io::{self, IsTerminal, Write};

pub(super) fn confirm(description: &str, project: &str) -> Result<()> {
    ensure!(
        io::stdin().is_terminal() && io::stderr().is_terminal(),
        "approval requires a separate administrator terminal"
    );
    machine::administrator()?;
    let suffix = &project[..10];
    eprint!("{description}\nType APPROVE {suffix} to confirm: ");
    io::stderr().flush()?;
    let mut answer = String::new();
    io::stdin().read_line(&mut answer)?;
    ensure!(
        answer.trim_end() == format!("APPROVE {suffix}"),
        "cancelled"
    );
    Ok(())
}

pub(super) fn wait(action: &str, id: &str, token: &str, key: &str, proof: &[u8]) -> Result<()> {
    use std::time::{Duration, Instant};
    ensure!(
        io::stdin().is_terminal() && io::stderr().is_terminal(),
        "interactive review required"
    );
    eprintln!(
        "In a separate administrator terminal, use a trusted copy with the same --root:\n  weave memory confirm {action} {id} {token}\nWaiting up to two minutes."
    );
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(120) {
        if read(key)?.as_deref() == Some(proof) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(350));
    }
    anyhow::bail!("approval timed out")
}

#[cfg(unix)]
pub(super) use super::account::{read_account, write_account};
pub(super) use machine::{read, write};
#[cfg(windows)]
pub(super) use machine::{read_account, write_account};

#[cfg(windows)]
mod machine {
    use super::*;
    use anyhow::Context;
    use windows_sys::Win32::{Foundation::*, System::Registry::*};

    const POLICY: &str = r"SOFTWARE\Policies\Weave\Memory\v1";
    const ACCOUNT: &str = r"SOFTWARE\Weave\Memory\v1";
    pub(super) fn administrator() -> Result<()> {
        use windows_sys::Win32::{Security::*, System::Threading::*};
        let mut token = std::ptr::null_mut();
        let mut elevated = TOKEN_ELEVATION::default();
        let mut size = 0;
        // SAFETY: the process token lives until CloseHandle and the buffer
        // is exactly the size required for TokenElevation.
        unsafe {
            if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error().into());
            }
            let ok = GetTokenInformation(
                token,
                TokenElevation,
                (&raw mut elevated).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            );
            CloseHandle(token);
            ensure!(
                ok != 0 && elevated.TokenIsElevated != 0,
                "administrator console required"
            );
        }
        Ok(())
    }
    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    fn checked(code: u32) -> Result<()> {
        if code != ERROR_SUCCESS {
            return Err(io::Error::from_raw_os_error(code as i32)).context("memory policy");
        }
        Ok(())
    }
    pub(crate) fn read(key: &str) -> Result<Option<Vec<u8>>> {
        read_value::<64>(HKEY_LOCAL_MACHINE, POLICY, key)
    }
    pub(crate) fn read_account(_: &std::path::Path, key: &str) -> Result<Option<Vec<u8>>> {
        read_value::<2048>(HKEY_CURRENT_USER, ACCOUNT, key)
    }
    fn read_value<const N: usize>(hive: HKEY, path: &str, key: &str) -> Result<Option<Vec<u8>>> {
        let mut data = [0u8; N];
        let mut len = data.len() as u32;
        // SAFETY: both names are terminated UTF-16. len bounds the live output buffer.
        let result = unsafe {
            RegGetValueW(
                hive,
                wide(path).as_ptr(),
                wide(key).as_ptr(),
                RRF_RT_REG_BINARY | RRF_SUBKEY_WOW6464KEY,
                std::ptr::null_mut(),
                data.as_mut_ptr().cast(),
                &mut len,
            )
        };
        if matches!(result, ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND) {
            return Ok(None);
        }
        checked(result)?;
        Ok(Some(data[..len as usize].to_vec()))
    }

    pub(crate) fn write(key: &str, data: &[u8]) -> Result<()> {
        write_value(HKEY_LOCAL_MACHINE, POLICY, key, data)
    }
    pub(crate) fn write_account(_: &std::path::Path, key: &str, data: &[u8]) -> Result<()> {
        write_value(HKEY_CURRENT_USER, ACCOUNT, key, data)
    }
    fn write_value(hive: HKEY, path: &str, key: &str, data: &[u8]) -> Result<()> {
        let mut handle = std::ptr::null_mut();
        // SAFETY: the system opens the chosen fixed key with the caller's token.
        // All buffers live through the calls. Close the owned handle on either result.
        unsafe {
            checked(RegCreateKeyExW(
                hive,
                wide(path).as_ptr(),
                0,
                std::ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE | KEY_WOW64_64KEY,
                std::ptr::null(),
                &mut handle,
                std::ptr::null_mut(),
            ))?;
            let code = RegSetValueExW(
                handle,
                wide(key).as_ptr(),
                0,
                REG_BINARY,
                data.as_ptr(),
                data.len() as u32,
            );
            RegCloseKey(handle);
            checked(code)
        }
    }
}

#[cfg(unix)]
mod machine {
    use super::*;
    use std::{fs, os::unix::fs::MetadataExt, path::Path};

    const DIR: &str = "/etc/weave";
    pub(super) fn administrator() -> Result<()> {
        unsafe extern "C" {
            fn geteuid() -> u32;
        }
        // SAFETY: geteuid takes no arguments.
        ensure!(unsafe { geteuid() } == 0, "root console required");
        Ok(())
    }
    fn protected(path: &Path) -> Result<()> {
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.uid() == 0 && meta.mode() & 0o022 == 0 && !meta.is_symlink(),
            "unsafe owner policy"
        );
        Ok(())
    }
    pub(crate) fn read(key: &str) -> Result<Option<Vec<u8>>> {
        let dir = Path::new(DIR);
        let file = dir.join(key);
        if !file.try_exists()? {
            return Ok(None);
        }
        protected(dir)?;
        protected(&file)?;
        Ok(Some(crate::workspace::read_bounded(&file, 64)?))
    }
    pub(crate) fn write(key: &str, data: &[u8]) -> Result<()> {
        let dir = Path::new(DIR);
        if !dir.try_exists()? {
            fs::create_dir(dir)?
        }
        protected(dir)?;
        let mut file = tempfile::NamedTempFile::new_in(dir)?;
        file.write_all(data)?;
        use std::os::unix::fs::PermissionsExt;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o644))?;
        file.persist(dir.join(key)).map_err(|e| e.error)?;
        Ok(())
    }
}
