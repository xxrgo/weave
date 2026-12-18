//! Explicit file reviews survive unrelated edits. Only live selectors are printed.
use crate::{
    snapshot::Snapshot,
    store::{self, Project},
    workspace,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::ErrorKind};

const NAME: &str = "initialization.v1.json";
const MAX: usize = 8192;
const BYTES: usize = 6 << 20;
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Receipt {
    version: u8,
    snapshot: String,
    paths: Vec<String>,
    #[serde(default)]
    digests: Vec<String>,
}
#[derive(Default)]
pub(crate) struct Reviews {
    pub(crate) snapshot: Option<String>,
    pub(crate) digests: BTreeMap<String, String>,
    pub(crate) unavailable: bool,
}
impl Reviews {
    pub(crate) fn state(&self, path: &str, digest: &str) -> &'static str {
        if self.unavailable {
            return "unavailable";
        }
        match self.digests.get(path) {
            Some(old) if old.is_empty() => "earlier_snapshot",
            Some(old) if old == digest => "current",
            Some(_) => "changed",
            None => "unreviewed",
        }
    }
    pub(crate) fn counts(&self, s: &Snapshot) -> (usize, usize, usize, usize) {
        let (mut reviewed, mut changed, mut unconfirmed) = (0, 0, 0);
        for d in &s.files {
            match self.state(&d.path, &d.entry.digest) {
                "current" => reviewed += 1,
                "changed" => changed += 1,
                "earlier_snapshot" => unconfirmed += 1,
                _ => {}
            }
        }
        (
            reviewed,
            changed,
            self.digests
                .len()
                .saturating_sub(reviewed + changed + unconfirmed),
            unconfirmed,
        )
    }
}

fn read(project: &Project, s: &Snapshot) -> Result<Reviews> {
    let file = project.dir.join(NAME);
    match file.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Reviews::default()),
        Err(e) => return Err(e.into()),
        Ok(_) => (),
    }
    let receipt: Receipt = serde_json::from_slice(&workspace::read_bounded(&file, BYTES)?)?;
    let valid = |v: &str| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit());
    ensure!(
        valid(&receipt.snapshot)
            && !receipt.paths.is_empty()
            && receipt.paths.len() <= MAX
            && ((receipt.version == 1 && receipt.digests.is_empty())
                || (receipt.version == 2
                    && receipt.digests.len() == receipt.paths.len()
                    && receipt.digests.iter().all(|v| v.is_empty() || valid(v)))),
        "incompatible review receipt"
    );
    let mut digests = BTreeMap::new();
    for (i, path) in receipt.paths.into_iter().enumerate() {
        // A legacy receipt only establishes membership on the exact old snapshot.
        let digest = if receipt.version == 2 {
            receipt.digests[i].clone()
        } else if receipt.snapshot == s.id {
            s.files
                .binary_search_by_key(&path.as_str(), |d| d.path.as_str())
                .ok()
                .map(|f| s.files[f].entry.digest.clone())
                .unwrap_or_default()
        } else {
            String::new()
        };
        ensure!(
            workspace::allowed_path(&path) && digests.insert(path, digest).is_none(),
            "invalid reviewed path"
        );
    }
    Ok(Reviews {
        snapshot: Some(receipt.snapshot),
        digests,
        unavailable: false,
    })
}
pub(crate) fn load(project: &Project, s: &Snapshot) -> Reviews {
    read(project, s).unwrap_or_else(|_| Reviews {
        unavailable: true,
        ..Default::default()
    })
}
pub(super) fn save(
    project: &Project,
    s: &Snapshot,
    expected: &str,
    paths: &[String],
) -> Result<()> {
    ensure!(
        expected == s.id,
        "snapshot changed. Inspect current inputs before reporting this investigation"
    );
    ensure!(
        !paths.is_empty() && paths.len() <= workspace::DEFAULT_FILES,
        "supply exact reviewed paths in batches"
    );
    let _guard = project.writer()?;
    let mut prior = read(project, s)?.digests;
    for input in paths {
        let path = input.replace('\\', "/");
        let Ok(index) = s
            .files
            .binary_search_by_key(&path.as_str(), |d| d.path.as_str())
        else {
            anyhow::bail!("reviewed path missing, excluded or outside this checkout");
        };
        prior.insert(path, s.files[index].entry.digest.clone());
    }
    ensure!(
        prior.len() <= MAX,
        "review capacity reached, existing receipt preserved"
    );
    let (paths, digests) = prior.into_iter().unzip();
    let bytes = serde_json::to_vec(&Receipt {
        version: 2,
        snapshot: s.id.clone(),
        paths,
        digests,
    })?;
    ensure!(bytes.len() <= BYTES, "review receipt exceeds size limit");
    ensure!(
        workspace::consistent(project.dir.parent().unwrap(), workspace::DEFAULT_FILES, s),
        "sources changed during review. Inspect affected inputs first"
    );
    store::atomic(&project.dir, NAME, &bytes)
}
