//! An explicit private copy for agents without a PATH entry. Never run a
//! project file, overwrite an existing binary or change the host's trust.
use crate::{store::Project, workspace};
use anyhow::{Result, ensure};
use std::{
    env, fs,
    io::{self, ErrorKind, Read},
    path::Path,
};

fn filename() -> String {
    format!("weave{}", env::consts::EXE_SUFFIX)
}

fn digest(path: &Path, size: u64) -> Result<blake3::Hash> {
    let mut hash = blake3::Hasher::new();
    hash.update_reader(fs::File::open(path)?.take(size + 1))?;
    Ok(hash.finalize())
}

fn installed(project: &Project) -> Result<bool> {
    let dest = project.dir.join(filename());
    let meta = match dest.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(false),
        other => other?,
    };
    let source = env::current_exe()?;
    let size = source.metadata()?.len();
    ensure!(
        meta.is_file()
            && !workspace::link(&meta)
            && meta.len() == size
            && digest(&dest, size)? == digest(&source, size)?,
        "private CLI differs or is not a regular file. Review the existing copy before installing"
    );
    Ok(true)
}

pub(crate) fn preflight(root: &Path) -> Result<()> {
    if let Some(p) = Project::open(root)? {
        installed(&p)?;
    }
    Ok(())
}

pub(crate) fn install(root: &Path) -> Result<String> {
    let project = Project::open(root)?.ok_or_else(|| anyhow::anyhow!("missing project index"))?;
    let _lock = project.writer()?;
    if !installed(&project)? {
        let mut source = fs::File::open(env::current_exe()?)?;
        let mut temp = tempfile::NamedTempFile::new_in(&project.dir)?;
        let written = io::copy(&mut source, &mut temp)?;
        ensure!(
            written == source.metadata()?.len(),
            "CLI changed during setup"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temp.as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))?;
        }
        temp.as_file().sync_all()?;
        temp.persist_noclobber(project.dir.join(filename()))
            .map_err(|e| e.error)?;
    }
    Ok(format!(".weave/{}", filename()))
}
