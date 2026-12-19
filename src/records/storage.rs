//! Original reports remain separate from explicit recheck results.
use super::Record;
use crate::{
    store::{Project, atomic},
    workspace,
};
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::io::ErrorKind;

const NAME: &str = "records.v1.json";
const MAX_RECORDS: usize = 128;
const MAX_BYTES: usize = 2 << 20;

#[derive(Serialize, Deserialize)]
struct Book {
    version: u32,
    records: Vec<Record>,
}

fn decode(bytes: &[u8]) -> Result<Vec<Record>> {
    let book: Book = serde_json::from_slice(bytes)?;
    ensure!(
        book.version == 1
            && book.records.len() <= MAX_RECORDS
            && book.records.iter().all(Record::valid),
        "invalid or newer record format, original preserved"
    );
    Ok(book.records)
}

pub(super) fn originals(project: &Project) -> Result<Vec<Record>> {
    let path = project.dir.join(NAME);
    match path.symlink_metadata() {
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(e.into()),
        Ok(_) => decode(&workspace::read_bounded(&path, MAX_BYTES)?),
    }
}

pub fn read(project: &Project) -> Result<Vec<Record>> {
    if !super::permission::enabled(project)? {
        return Ok(Vec::new());
    }
    let mut records = originals(project)?;
    super::rechecks::attach(project, &mut records);
    Ok(records)
}

pub fn change(project: &Project, add: Option<Record>, remove: Option<&str>) -> Result<()> {
    let _guard = project.writer()?;
    super::permission::require(project)?;
    let mut records = originals(project)?;
    match (add, remove) {
        (Some(record), None) => {
            super::permission::retain(project, &record)?;
            // Apply the same source safety screen as the recheck path to
            // every supplied report field, including optional declarations.
            super::permission::screen(&serde_json::to_value(&record)?)?;
            ensure!(
                records.iter().all(|r| r.same_identity(&record)),
                "the premise ID already refers to a different source or selector"
            );
            if records.iter().any(|r| r.id == record.id) {
                return Ok(());
            }
            ensure!(
                records.len() < MAX_RECORDS,
                "record limit reached. Review weave memories before adding another"
            );
            records.push(record);
        }
        (None, Some(id)) => {
            ensure!(
                records.iter().filter(|r| r.id == id).count() == 1,
                "provide one exact existing record ID"
            );
            super::permission::once(project, super::permission::Action::Forget, id)?;
            super::rechecks::forget(project, id, &records)?;
            records.retain(|r| r.id != id);
        }
        _ => anyhow::bail!("expected one record operation"),
    }
    let bytes = serde_json::to_vec(&Book {
        version: 1,
        records,
    })?;
    ensure!(bytes.len() <= MAX_BYTES, "record file would exceed limit");
    atomic(&project.dir, NAME, &bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pre_foundation_record_keeps_its_identity_without_acquiring_a_premise() {
        // Captured from the preceding binary's isolated delivery fixture.
        let bytes=br#"{"version":1,"records":[{"id":"9d4a50655f590f27","goal":"Preserve pending deliveries across a new login","blocker":"The saved order uses session-scoped sequence numbers","check":"Interrupt after one acknowledgment and resume with reversed input order. Count each delivery exactly once.","snapshot":"910a3041372893bbf2ea62c25b7b3dcf14fc0f42b1302a54be4b50c7adf47e82","alternative":"Compare a durable queue key plus a per-delivery receipt before adding another queue","caveat":"Replaying may duplicate notifications even with stable keys","revisit":"the sender exposes durable delivery identities","anchors":[{"path":"src/dispatch.lumen","selector":"6-9","check":false,"digest":"49699c8f4fa6da0358885fd1cba99f6faeb48325558bbdd6fb2309e5917a400c"},{"path":"test/session_cut.lumen","selector":"@NO_DUPLICATE_DELIVERY","check":true,"digest":"4f0cb6ce93d75b06c2792269c7dac436c096be5598a4c100a3867a1f4b997636"}]}]}"#;
        let records = decode(bytes).unwrap();
        assert_eq!(records[0].id, "9d4a50655f590f27");
        assert!(records[0].premise().is_none());
        assert_eq!(
            serde_json::to_vec(&Book {
                version: 1,
                records
            })
            .unwrap(),
            bytes
        );
    }
    #[test]
    fn invalid_or_newer_records_cannot_be_replaced_on_parse_error() {
        assert!(decode(br#"{"version":2,"records":[]}"#).is_err());
        assert!(decode(b"bad").is_err());
    }
}
