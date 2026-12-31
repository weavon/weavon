use crate::{
    Bytes, D, Error, FileId, R, Stage, V,
    manifest::{Manifest, Pointer},
    text::Text,
};
use alloc::{string::String, sync::Arc, vec::Vec};
use core::fmt::{self, Write as _};

/// One file that the host places in the project.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub source_id: &'a str,
    pub bytes: &'a [u8],
    pub segmentation_version: &'a str,
    pub fingerprint: Option<D>,
}

/// The byte digest and the analysis identity of one pinned file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Revision<'a> {
    pub source_id: &'a str,
    pub digest: D,
    pub segmentation_version: &'a str,
    pub fingerprint: Option<D>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Row {
    pub digest: D,
    pub version: String,
    pub fingerprint: Option<D>,
}

/// A pointer record and the file that holds it.
#[derive(PartialEq, Eq)]
pub(crate) struct Head {
    pub pointer: Pointer,
    pub id: FileId,
}

#[derive(PartialEq, Eq)]
pub(crate) struct GenerationLease {
    pub head: Head,
    pub manifest: Manifest,
    pub files: V<Bytes>,
    pub absent: Vec<String>,
}

/// One immutable generation. A clone shares the same bytes, and later
/// generations do not change them.
#[derive(Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub(crate) inner: Arc<GenerationLease>,
}

impl fmt::Debug for Snapshot {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Snapshot")
            .field("project_id", &self.project_id())
            .field("revision_id", &self.revision_id())
            .field("generation", &self.generation())
            .field("present", &self.present())
            .field("absent", &self.absent())
            .finish_non_exhaustive()
    }
}

impl Snapshot {
    pub fn project_id(&self) -> &str {
        &self.inner.manifest.project
    }
    pub fn revision_id(&self) -> &str {
        &self.inner.manifest.revision
    }
    pub fn generation(&self) -> u64 {
        self.inner.manifest.generation
    }
    /// Each file name in ascending order.
    pub fn present(&self) -> &[String] {
        &self.inner.manifest.names
    }
    /// The names that [`crate::Store::pin`] found absent, in ascending order.
    pub fn absent(&self) -> &[String] {
        &self.inner.absent
    }
    pub fn revision(&self, id: &str) -> R<Revision<'_>> {
        let m = &self.inner.manifest;
        let at = m.position(id).ok_or(Error::Unmanaged)?;
        let row = &m.rows[at];
        Ok(Revision {
            source_id: &m.names[at],
            digest: row.digest,
            segmentation_version: &row.version,
            fingerprint: row.fingerprint,
        })
    }
    pub fn bytes(&self, id: &str) -> R<&[u8]> {
        let at = self.inner.manifest.position(id).ok_or(Error::Unmanaged)?;
        Ok(&self.inner.files[at])
    }
}

fn write_list<T>(
    w: &mut Text<'_>,
    items: impl Iterator<Item = T>,
    mut each: impl FnMut(&mut Text<'_>, T) -> fmt::Result,
) -> fmt::Result {
    w.write_char('[')?;
    for (i, item) in items.enumerate() {
        if i > 0 {
            w.write_char(',')?;
        }
        each(w, item)?;
    }
    w.write_char(']')
}

pub(crate) fn write_revisions(w: &mut Text<'_>, m: &Manifest) -> fmt::Result {
    write_list(w, m.names.iter().zip(m.rows.iter()), |w, (name, row)| {
        w.write_str(r#"{"analysis":{"#)?;
        if let Some(d) = row.fingerprint {
            write!(w, r#""fingerprint":"{d}","#)?;
        }
        let Row {
            digest, version, ..
        } = row;
        write!(
            w,
            r#""segmentation_version":"{version}"}},"digest":"{digest}","source_id":"{name}"}}"#
        )
    })
}

pub(crate) fn write_names<'a>(
    w: &mut Text<'_>,
    names: impl Iterator<Item = &'a String>,
) -> fmt::Result {
    write_list(w, names, |w, name| write!(w, r#""{name}""#))
}

pub(crate) fn write_stages(w: &mut Text<'_>, stages: &[Stage]) -> fmt::Result {
    write_list(w, stages.iter(), |w, s| {
        let Stage {
            source_id,
            before,
            after,
            receipt,
        } = s;
        write!(
            w,
            r#"{{"after_sha256":"{after}","before_sha256":"{before}","receipt_sha256":"{receipt}","source_id":"{source_id}"}}"#
        )
    })
}
