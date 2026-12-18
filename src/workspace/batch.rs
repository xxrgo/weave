//! Scan order fixes both membership and result order before any parallel work.
//! The second pass reads exact bytes with no speculative parsing or index writes.
use super::read_into;
use crate::{
    snapshot::{Cache, Input, Snapshot},
    text,
};
use std::{path::PathBuf, thread};

pub(super) struct Candidate {
    pub path: PathBuf,
    pub relative: String,
    pub size: usize,
    #[cfg(test)]
    pub meter: super::counts::Meter,
}

impl Candidate {
    fn bytes(&self, buffer: &mut Vec<u8>) -> Result<(), &'static str> {
        read_into(&self.path, self.size, buffer).map_err(|_| "unreadable or changed source")?;
        #[cfg(test)]
        self.meter.read(buffer.len());
        if buffer.len() != self.size {
            return Err("source size changed");
        }
        Ok(())
    }
}

type Loaded = Result<Input, &'static str>;

fn read(file: &Candidate, prior: Option<&Cache>) -> Loaded {
    let mut bytes = Vec::new();
    file.bytes(&mut bytes)?;
    let mut input = admit(file, bytes)?;
    if let Some(cache) = prior {
        input.prepare(cache)
    }
    Ok(input)
}

fn admit(file: &Candidate, bytes: Vec<u8>) -> Loaded {
    let source = String::from_utf8(bytes).map_err(|_| "non-UTF-8 source")?;
    #[cfg(test)]
    file.meter.classified(source.len());
    text::classify(&source)?;
    let input = Input::new(&file.relative, source);
    #[cfg(test)]
    file.meter.digested(input.text.len());
    Ok(input)
}

pub(super) fn load(files: &[Candidate], prior: Option<&Cache>) -> Vec<Loaded> {
    parallel(files, |block| {
        block
            .iter()
            .map(|file| read(file, prior))
            .collect::<Vec<_>>()
    })
}

/// Exact equality with admitted bytes also proves UTF-8, eligibility and
/// digest equality. Only keep differences when another evaluation is possible.
pub(super) fn check(
    files: &[Candidate],
    snapshot: &Snapshot,
    retry: bool,
) -> Option<Vec<(usize, Input)>> {
    let pairs: Vec<_> = files.iter().zip(&snapshot.files).enumerate().collect();
    if pairs
        .iter()
        .any(|(_, (f, doc))| f.relative != doc.path || (!retry && f.size != doc.text.len()))
    {
        return None;
    }
    parallel(&pairs, |block| {
        let mut bytes = Vec::new();
        let mut edits = Vec::new();
        for &(i, (file, doc)) in block {
            if file.bytes(&mut bytes).is_err() {
                return vec![None];
            }
            #[cfg(test)]
            file.meter.compared(bytes.len());
            if bytes != doc.text.as_bytes() {
                if !retry {
                    return vec![None];
                }
                let Ok(input) = admit(file, std::mem::take(&mut bytes)) else {
                    return vec![None];
                };
                edits.push(Some((i, input)));
            }
        }
        edits
    })
    .into_iter()
    .collect()
}

fn parallel<T: Sync, R: Send>(files: &[T], read_block: impl Fn(&[T]) -> Vec<R> + Sync) -> Vec<R> {
    if files.len() < 12 {
        return read_block(files);
    }
    let threads = thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(6);
    if threads == 1 {
        return read_block(files);
    }
    thread::scope(|scope| {
        let read_block = &read_block;
        let mut chunks = files.chunks(files.len().div_ceil(threads));
        let first = chunks.next().unwrap();
        let handles = chunks
            .map(|chunk| {
                let task = thread::Builder::new().spawn_scoped(scope, move || read_block(chunk));
                (chunk, task)
            })
            .collect::<Vec<_>>();
        let mut out = read_block(first);
        for (chunk, handle) in handles {
            match handle {
                Ok(handle) => out.extend(handle.join().expect("source reader panicked")),
                Err(_) => out.extend(read_block(chunk)),
            }
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        snapshot::{self, Inputs},
        workspace,
    };
    use std::fs;
    #[test]
    fn concurrent_reads_equal_the_direct_fixture_in_sorted_order() {
        let t = tempfile::tempdir().unwrap();
        let mut inputs = Inputs::default();
        for i in (0..32).rev() {
            let name = format!("file_{i:02}.py");
            let content = format!("def transform_{i}(x): return str(x)\n");
            fs::write(t.path().join(&name), &content).unwrap();
            inputs.files.push(Input::new(&name, content));
        }
        let expected = snapshot::build(inputs, Cache::new());
        let actual = workspace::analyze(t.path(), 64, Cache::new());
        assert_eq!(expected.id, actual.id);
        assert_eq!(actual.reused, 0);
        for (doc, other) in actual.files.iter().zip(&expected.files) {
            assert_eq!(doc.path, other.path);
            assert_eq!(doc.entry.syntax, other.entry.syntax);
        }
        let cache = actual
            .files
            .iter()
            .map(|d| (d.path.clone(), d.entry.clone()))
            .collect();
        fs::write(t.path().join("file_23.py"), "def changed(x): return x\n").unwrap();
        let changed = workspace::analyze(t.path(), 64, cache);
        assert_eq!(changed.reused, 31);
        assert_eq!(changed.files[23].entry.syntax.functions[0].name, "changed");
        let limited = workspace::analyze(t.path(), 18, Cache::new());
        assert_eq!(limited.files.last().unwrap().path, "file_17.py");
        assert!(limited.coverage.reasons.iter().any(|s| s == "file limit"));
    }
}
