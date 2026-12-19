//! Checkout-local derived data. A cache miss never substitutes for a source read.
use crate::{
    snapshot::{Cache, EXTRACTOR, Entry, Snapshot},
    workspace,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::{ErrorKind, Write},
    path::{Path, PathBuf},
};

const MAX_INDEX: usize = 128 << 20;
#[cfg(not(test))]
const MARKER: &str = "weave-project 1";
// Simulated owner decisions never apply to a production notebook or vice versa.
#[cfg(test)]
const MARKER: &str = "weave-disposable-test-project 1";
const INDEX: &str = "graph.v1";

pub struct Project {
    pub dir: PathBuf,
}

/// A checksum is a key for reusing an already decoded image in this process.
/// It says nothing about the current checkout.
#[derive(Default)]
pub struct Generation {
    key: Option<blake3::Hash>,
    bytes: Vec<u8>,
}

impl Generation {
    pub fn key(&self) -> Option<blake3::Hash> {
        self.key
    }

    pub fn entries(self) -> Cache {
        entries(&self.bytes, self.key)
    }
}

fn marker(root: &Path) -> String {
    let id = blake3::hash(root.as_os_str().as_encoded_bytes());
    format!("{MARKER}\n{id}\n")
}

pub fn atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<()> {
    let mut temp = tempfile::NamedTempFile::new_in(dir)?;
    temp.write_all(bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(dir.join(name)).map_err(|e| e.error)?;
    Ok(())
}

impl Project {
    pub fn open(root: &Path) -> Result<Option<Self>> {
        let dir = root.join(".weave");
        let meta = match dir.symlink_metadata() {
            Ok(m) => m,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        ensure!(
            meta.is_dir() && !workspace::link(&meta),
            "refusing a linked or non-directory .weave"
        );
        ensure!(
            workspace::read_bounded(&dir.join("project"), 1024)
                .ok()
                .as_deref()
                == Some(marker(root).as_bytes()),
            "unrecognized .weave format or different checkout, original left untouched"
        );
        ensure!(
            workspace::read_bounded(&dir.join(".gitignore"), 128)?.as_slice() == b"*\n",
            "private index needs an intact .weave/.gitignore"
        );
        Ok(Some(Self { dir }))
    }

    pub fn setup(root: &Path) -> Result<Self> {
        if let Some(p) = Self::open(root)? {
            return Ok(p);
        }
        let new = tempfile::Builder::new()
            .prefix(".weave-init-")
            .tempdir_in(root)?;
        fs::write(new.path().join(".gitignore"), "*\n")?;
        fs::write(new.path().join("project"), marker(root))?;
        fs::write(new.path().join("writer.lock"), "")?;
        let dir = root.join(".weave");
        fs::rename(new.path(), &dir).context("creating private project index")?;
        Ok(Self { dir })
    }

    /// The lock protects only writers. Readers open one atomically replaced generation.
    pub fn writer(&self) -> Result<fs::File> {
        let path = self.dir.join("writer.lock");
        let meta = path.symlink_metadata()?;
        ensure!(
            meta.is_file() && !workspace::link(&meta),
            "unsafe project lock"
        );
        let lock = fs::OpenOptions::new().read(true).write(true).open(path)?;
        lock.try_lock().context("another Weave writer is active")?;
        Ok(lock)
    }

    pub fn load(&self) -> Result<Cache> {
        decode(&self.read()?)
    }

    pub fn generation(&self) -> Result<Generation> {
        let bytes = self.read()?;
        Ok(Generation {
            key: verify(&bytes)?,
            bytes,
        })
    }

    fn read(&self) -> Result<Vec<u8>> {
        let path = self.dir.join(INDEX);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e.into()),
            Ok(m) => ensure!(!workspace::link(&m) && m.is_file(), "unsafe index file"),
        }
        workspace::read_bounded(&path, MAX_INDEX)
    }

    pub fn publish(&self, snapshot: &Snapshot) -> Result<()> {
        self.publish_generation(snapshot).map(drop)
    }

    pub fn publish_generation(&self, snapshot: &Snapshot) -> Result<blake3::Hash> {
        let bytes = encode(snapshot)?;
        let _lock = self.writer()?;
        atomic(&self.dir, INDEX, &bytes)?;
        Ok(blake3::Hash::from_bytes(bytes[4..36].try_into().unwrap()))
    }
}

fn encode(snapshot: &Snapshot) -> Result<Vec<u8>> {
    let entries: BTreeMap<&str, &Entry> = snapshot
        .files
        .iter()
        .map(|d| (d.path.as_str(), &d.entry))
        .collect();
    let mut bytes = vec![0; 36];
    bytes[..4].copy_from_slice(&EXTRACTOR.to_le_bytes());
    serde_json::to_writer(&mut bytes, &entries)?;
    ensure!(
        bytes.len() <= MAX_INDEX,
        "derived graph exceeds local cache budget"
    );
    let sum = blake3::hash(&bytes[36..]);
    bytes[4..36].copy_from_slice(sum.as_bytes());
    Ok(bytes)
}

fn decode(bytes: &[u8]) -> Result<Cache> {
    Ok(entries(bytes, verify(bytes)?))
}

fn verify(bytes: &[u8]) -> Result<Option<blake3::Hash>> {
    if bytes.len() < 36 {
        return Ok(None);
    }
    let version = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    ensure!(version <= EXTRACTOR, "newer graph format");
    if version != EXTRACTOR {
        return Ok(None);
    }
    let hash = blake3::hash(&bytes[36..]);
    Ok((hash.as_bytes() == &bytes[4..36]).then_some(hash))
}

fn entries(bytes: &[u8], verified: Option<blake3::Hash>) -> Cache {
    if verified.is_none() {
        return Cache::new();
    }
    #[cfg(test)]
    DECODES.with(|n| n.set(n.get() + 1));
    serde_json::from_slice(&bytes[36..]).unwrap_or_default()
}

#[cfg(test)]
thread_local! { pub(crate) static DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot;
    use tempfile::tempdir;

    #[test]
    fn cache_roundtrip_and_torn_write_recovery() {
        let prior = snapshot::fixture(&[("main.py", "def calc(): return 91\n")]);
        let mut bytes = encode(&prior).unwrap();
        let cache = decode(&bytes).unwrap();
        assert_eq!(cache["main.py"].syntax, prior.files[0].entry.syntax);
        bytes.pop();
        assert!(decode(&bytes).unwrap().is_empty());
        bytes[..4].copy_from_slice(&(EXTRACTOR + 1).to_le_bytes());
        assert!(decode(&bytes).is_err());
    }

    #[test]
    fn writers_are_serialized_and_readers_see_last_complete_image() {
        let temp = tempdir().unwrap();
        let p = Project::setup(temp.path()).unwrap();
        let a = snapshot::fixture(&[("a.py", "def store(): pass")]);
        p.publish(&a).unwrap();
        let lock = p.writer().unwrap();
        let b = snapshot::fixture(&[("b.py", "def load(): pass")]);
        assert!(p.publish(&b).is_err());
        assert!(p.load().unwrap().contains_key("a.py"));
        drop(lock);
        p.publish(&b).unwrap();
        assert!(p.load().unwrap().contains_key("b.py"));
        assert!(!p.load().unwrap().contains_key("a.py"));
    }

    #[test]
    fn foreign_store_is_preserved() {
        let temp = tempdir().unwrap();
        let dir = temp.path().join(".weave");
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("project"), "unknown future version").unwrap();
        assert!(Project::setup(temp.path()).is_err());
        assert_eq!(
            fs::read_to_string(dir.join("project")).unwrap(),
            "unknown future version"
        );
    }
}
