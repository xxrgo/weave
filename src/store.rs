//! Checkout-local derived data. A cache miss never substitutes for a source read.
use crate::{
    snapshot::{Cache, EXTRACTOR, Entry, Snapshot},
    workspace,
};
use anyhow::{Context, Result, ensure};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, BufReader, BufWriter, ErrorKind, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

pub const MAX_INDEX: usize = 512 << 20;
const HEADER: usize = 36; // extractor generation followed by the payload checksum
const BUFFER: usize = 128 << 10;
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
    image: Option<fs::File>,
}

impl Generation {
    pub fn key(&self) -> Option<blake3::Hash> {
        self.key
    }

    pub fn entries(self) -> Cache {
        match (self.image, self.key) {
            (Some(file), Some(key)) => entries(file, key),
            _ => Cache::new(),
        }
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
        Ok(self.generation()?.entries())
    }

    pub fn generation(&self) -> Result<Generation> {
        let path = self.dir.join(INDEX);
        match path.symlink_metadata() {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Generation::default()),
            Err(e) => return Err(e.into()),
            Ok(m) => ensure!(!workspace::link(&m) && m.is_file(), "unsafe index file"),
        }
        // Keep the same open generation through verification and decoding,
        // even if a writer replaces the path. A resident hit needs no decode.
        let mut file = fs::File::open(path)?;
        ensure!(
            file.metadata()?.len() <= MAX_INDEX as u64,
            "graph exceeds 512 MiB"
        );
        let key = verify(&mut file)?;
        Ok(Generation {
            key,
            image: Some(file),
        })
    }

    pub fn publish(&self, snapshot: &Snapshot) -> Result<()> {
        self.publish_generation(snapshot).map(drop)
    }

    pub fn publish_generation(&self, snapshot: &Snapshot) -> Result<blake3::Hash> {
        let mut temp = tempfile::NamedTempFile::new_in(&self.dir)?;
        let key = write_image(temp.as_file_mut(), snapshot, MAX_INDEX)?;
        temp.as_file().sync_all()?;
        let _lock = self.writer()?;
        temp.persist(self.dir.join(INDEX)).map_err(|e| e.error)?;
        Ok(key)
    }
}

struct Payload<'a, W> {
    output: &'a mut W,
    hash: blake3::Hasher,
    left: usize,
}

impl<W: Write> Write for Payload<'_, W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > self.left {
            return Err(io::Error::other(
                "derived graph exceeds 512 MiB. Prior index preserved. Use a smaller root or weave map --stateless",
            ));
        }
        let n = self.output.write(bytes)?;
        self.hash.update(&bytes[..n]);
        self.left -= n;
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

// Serialize once, in bounded chunks, into a private temporary file. Keep the
// byte format of earlier indexes so every existing checksum still works.
fn write_image(
    mut output: impl Write + Seek,
    snapshot: &Snapshot,
    limit: usize,
) -> Result<blake3::Hash> {
    let entries: BTreeMap<&str, &Entry> = snapshot
        .files
        .iter()
        .map(|d| (d.path.as_str(), &d.entry))
        .collect();
    ensure!(limit >= HEADER, "graph header exceeds local cache budget");
    output.write_all(&EXTRACTOR.to_le_bytes())?;
    output.write_all(&[0; 32])?;
    let mut payload = Payload {
        output: &mut output,
        left: limit - HEADER,
        hash: blake3::Hasher::new(),
    };
    {
        let mut buffer = BufWriter::with_capacity(BUFFER, &mut payload);
        serde_json::to_writer(&mut buffer, &entries)?;
        buffer.flush()?;
    }
    let sum = payload.hash.finalize();
    output.seek(SeekFrom::Start(4))?;
    output.write_all(sum.as_bytes())?;
    Ok(sum)
}

#[cfg(test)]
fn encode(snapshot: &Snapshot) -> Result<Vec<u8>> {
    let mut bytes = io::Cursor::new(Vec::new());
    write_image(&mut bytes, snapshot, MAX_INDEX)?;
    Ok(bytes.into_inner())
}

#[cfg(test)]
fn decode(bytes: &[u8]) -> Result<Cache> {
    let mut input = io::Cursor::new(bytes);
    Ok(verify(&mut input)?.map_or_else(Cache::new, |key| entries(input, key)))
}

fn verify(input: &mut (impl Read + Seek)) -> Result<Option<blake3::Hash>> {
    let mut header = [0; HEADER];
    if let Err(e) = input.read_exact(&mut header) {
        if e.kind() == ErrorKind::UnexpectedEof {
            return Ok(None);
        }
        return Err(e.into());
    }
    let version = u32::from_le_bytes(header[..4].try_into().unwrap());
    ensure!(version <= EXTRACTOR, "newer graph format");
    if version != EXTRACTOR {
        return Ok(None);
    }
    let mut hash = blake3::Hasher::new();
    let max = (MAX_INDEX - HEADER) as u64;
    let n = io::copy(&mut input.take(max + 1), &mut hash)?;
    ensure!(n <= max, "graph grew beyond 512 MiB");
    let hash = hash.finalize();
    input.seek(SeekFrom::Start(HEADER as u64))?;
    Ok((hash.as_bytes() == &header[4..]).then_some(hash))
}

// An in-place edit during the second pass must not supply facts under a
// previously verified key. Hash the exact chunks fed to the JSON reader.
struct Checked<R>(R, blake3::Hasher);
impl<R: Read> Read for Checked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.0.read(buf)?;
        self.1.update(&buf[..n]);
        Ok(n)
    }
}

fn entries(input: impl Read, key: blake3::Hash) -> Cache {
    #[cfg(test)]
    DECODES.with(|n| n.set(n.get() + 1));
    let mut checked = Checked(
        input.take((MAX_INDEX - HEADER + 1) as u64),
        blake3::Hasher::new(),
    );
    let decoded = serde_json::from_reader(BufReader::with_capacity(BUFFER, &mut checked));
    match decoded {
        Ok(cache) if checked.1.finalize() == key => cache,
        _ => Cache::new(),
    }
}

#[cfg(test)]
thread_local! { pub(crate) static DECODES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot;
    use tempfile::tempdir;

    #[test]
    fn graph_budget_includes_header_and_failure_never_writes_past_it() {
        let snapshot = snapshot::fixture(&[("a.py", "def run(): pass")]);
        let valid = encode(&snapshot).unwrap();
        let mut output = io::Cursor::new(Vec::new());
        write_image(&mut output, &snapshot, valid.len()).unwrap();
        assert_eq!(output.into_inner(), valid);
        let mut short = io::Cursor::new(Vec::new());
        assert!(write_image(&mut short, &snapshot, valid.len() - 1).is_err());
        assert!(short.into_inner().len() < valid.len());
        let other = encode(&snapshot::fixture(&[("b.py", "def run(): pass")])).unwrap();
        let key = verify(&mut io::Cursor::new(valid)).unwrap().unwrap();
        assert!(entries(&other[HEADER..], key).is_empty());
    }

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
