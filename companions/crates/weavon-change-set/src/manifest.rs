use crate::{
    D, Error, R, Revision, Source, Stage, V,
    snapshot::{Row, write_revisions, write_stages},
    text::{fold, hash, holds, item, managed, own, text},
};
use alloc::{string::String, vec::Vec};
use core::fmt::Write as _;
use weavon_base::{
    Fuel,
    json::{JsonKind, JsonRef, JsonValue},
};

/// The most files and absent names in one project.
pub(crate) const FILES: usize = 4096;

/// The content of one entry in `heads/`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Pointer {
    pub generation: u64,
    pub manifest: D,
    pub revision: String,
    /// Separates two candidates with equal manifests.
    pub slot: u64,
}

/// The plan and the tree that a published attempt was bound to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Origin {
    pub plan: D,
    pub tree: D,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Manifest {
    pub project: String,
    pub revision: String,
    pub generation: u64,
    pub names: Vec<String>,
    pub rows: V<Row>,
    pub origin: Option<Origin>,
    pub stages: V<Stage>,
    folded: Vec<String>,
}

pub(crate) fn string<'a>(at: JsonRef<'a>, key: &str) -> R<&'a str> {
    match at.get(key).map(JsonRef::kind) {
        Some(JsonKind::String(s)) => Ok(s),
        _ => Err(Error::Invalid),
    }
}
fn digest(at: JsonRef<'_>, key: &str) -> R<D> {
    D::from_hex(string(at, key)?).map_err(|_| Error::Invalid)
}
fn number(at: JsonRef<'_>, key: &str) -> R<u64> {
    match at.get(key).map(JsonRef::kind) {
        Some(JsonKind::Number(n)) => n.parse().map_err(|_| Error::Invalid),
        _ => Err(Error::Invalid),
    }
}
/// The rows of a list that has at most one row for each file.
pub(crate) fn elements<'a>(
    at: JsonRef<'a>,
    key: &str,
) -> R<impl ExactSizeIterator<Item = R<JsonRef<'a>>>> {
    let list = at.get(key).ok_or(Error::Invalid)?;
    match list.kind() {
        JsonKind::Array(count) if count <= FILES => {
            Ok((0..count).map(move |i| list.element(i).ok_or(Error::Invalid)))
        }
        _ => Err(Error::Invalid),
    }
}
/// Decode a `Revision` object of RFC 11.
pub(crate) fn revision<'a>(at: JsonRef<'a>) -> R<Revision<'a>> {
    let analysis = at.get("analysis").ok_or(Error::Invalid)?;
    let fingerprint = match analysis.get("fingerprint") {
        Some(_) => Some(digest(analysis, "fingerprint")?),
        None => None,
    };
    Ok(Revision {
        source_id: string(at, "source_id")?,
        digest: digest(at, "digest")?,
        segmentation_version: string(analysis, "segmentation_version")?,
        fingerprint,
    })
}

impl Pointer {
    pub fn encode(&self, f: &mut Fuel) -> R<String> {
        let Self {
            generation,
            manifest,
            revision,
            slot,
        } = self;
        text(f, |w| {
            write!(
                w,
                r#"{{"generation":{generation},"manifest_sha256":"{manifest}","revision_id":"{revision}","slot":{slot},"version":1}}"#
            )
        })
    }
    pub fn decode(bytes: &[u8], f: &mut Fuel) -> R<Self> {
        let doc = JsonValue::parse_bytes(bytes, f)?;
        let at = doc.root();
        let pointer = Self {
            generation: number(at, "generation")?,
            manifest: digest(at, "manifest_sha256")?,
            revision: own(string(at, "revision_id")?, f)?,
            slot: number(at, "slot")?,
        };
        if pointer.encode(f)?.as_bytes() != bytes {
            return Err(Error::Invalid);
        }
        Ok(pointer)
    }
    pub fn dir(&self, f: &mut Fuel) -> R<String> {
        let Self {
            generation,
            manifest,
            slot,
            ..
        } = self;
        text(f, |w| {
            write!(w, "generations/{generation:020}/{manifest}.{slot}")
        })
    }
}

impl Manifest {
    fn new(
        [project, revision]: [&str; 2],
        generation: u64,
        entries: V<(String, Row)>,
        origin: Option<Origin>,
        stages: V<Stage>,
        f: &mut Fuel,
    ) -> R<Self> {
        if !(1..=FILES).contains(&entries.len()) || !item(project) || !item(revision) {
            return Err(Error::Invalid);
        }
        let mut names = V::new();
        let mut rows = V::new();
        names.try_reserve_exact(entries.len(), f)?;
        rows.try_reserve_exact(entries.len(), f)?;
        for (name, row) in entries.into_vec() {
            if !managed(&name) {
                return Err(Error::Unmanaged);
            }
            if !item(&row.version) {
                return Err(Error::Invalid);
            }
            names.push(name, f)?;
            rows.push(row, f)?;
        }
        let folded = fold(names.iter().map(String::as_str), f)?;
        if !names.is_sorted() {
            return Err(Error::Invalid);
        }
        Ok(Self {
            project: own(project, f)?,
            revision: own(revision, f)?,
            generation,
            names: names.into_vec(),
            rows,
            origin,
            stages,
            folded,
        })
    }

    /// A generation that the host supplies. `files` must be in name order.
    pub fn import(ids: [&str; 2], generation: u64, files: &[&Source<'_>], f: &mut Fuel) -> R<Self> {
        let mut entries = V::new();
        for file in files {
            let row = Row {
                digest: hash(file.bytes, f)?,
                version: own(file.segmentation_version, f)?,
                fingerprint: file.fingerprint,
            };
            entries.push((own(file.source_id, f)?, row), f)?;
        }
        Self::new(ids, generation, entries, None, V::new(), f)
    }

    /// The generation after `self` with the staged files replaced.
    pub fn successor(&self, binding: D, origin: Origin, stages: V<Stage>, f: &mut Fuel) -> R<Self> {
        let mut entries = V::new();
        let mut staged = stages.iter().peekable();
        for (name, old) in self.names.iter().zip(self.rows.iter()) {
            let new = staged.next_if(|s| s.source_id == *name);
            let row = Row {
                digest: new.map_or(old.digest, |s| s.after),
                version: own(&old.version, f)?,
                fingerprint: old.fingerprint,
            };
            entries.push((own(name, f)?, row), f)?;
        }
        let revision = revision_of(binding, f)?;
        let next = self.generation.checked_add(1).ok_or(Error::Invalid)?;
        let ids = [&*self.project, &*revision];
        Self::new(ids, next, entries, Some(origin), stages, f)
    }

    pub fn position(&self, name: &str) -> Option<usize> {
        self.names.binary_search_by(|x| x.as_str().cmp(name)).ok()
    }
    /// Whether this project holds the name in any ASCII case.
    pub fn holds(&self, name: &str, f: &mut Fuel) -> R<bool> {
        holds(&self.folded, name, f)
    }
    /// Why a name does not lead to a file of this project under that name.
    pub fn stranger(&self, name: &str, f: &mut Fuel) -> R<Error> {
        let alias = self.position(name).is_none() && self.holds(name, f)?;
        Ok(if alias {
            Error::Alias
        } else {
            Error::Unmanaged
        })
    }

    pub fn encode(&self, f: &mut Fuel) -> R<String> {
        text(f, |w| {
            match self.origin {
                None => w.write_str(r#"{"attempt":null,"files":"#)?,
                Some(Origin { plan, tree }) => write!(
                    w,
                    r#"{{"attempt":{{"plan_sha256":"{plan}","tree_sha256":"{tree}"}},"files":"#
                )?,
            }
            write_revisions(w, self)?;
            let Self {
                project,
                revision,
                generation,
                ..
            } = self;
            write!(
                w,
                r#","generation":{generation},"project_id":"{project}","revision_id":"{revision}","stages":"#
            )?;
            write_stages(w, &self.stages)?;
            w.write_char('}')
        })
    }

    pub fn digest(&self, f: &mut Fuel) -> R<D> {
        let encoded = self.encode(f)?;
        hash(encoded.as_bytes(), f)
    }

    pub fn decode(bytes: &[u8], f: &mut Fuel) -> R<Self> {
        let doc = JsonValue::parse_bytes(bytes, f)?;
        let at = doc.root();
        let mut entries = V::new();
        for file in elements(at, "files")? {
            let file = revision(file?)?;
            let row = Row {
                digest: file.digest,
                version: own(file.segmentation_version, f)?,
                fingerprint: file.fingerprint,
            };
            entries.push((own(file.source_id, f)?, row), f)?;
        }
        let mut stages = V::new();
        for stage in elements(at, "stages")? {
            let stage = stage?;
            let stage = Stage {
                source_id: own(string(stage, "source_id")?, f)?,
                before: digest(stage, "before_sha256")?,
                after: digest(stage, "after_sha256")?,
                receipt: digest(stage, "receipt_sha256")?,
            };
            stages.push(stage, f)?;
        }
        let attempt = at.get("attempt").ok_or(Error::Invalid)?;
        let origin = match attempt.kind() {
            JsonKind::Null => None,
            _ => Some(Origin {
                plan: digest(attempt, "plan_sha256")?,
                tree: digest(attempt, "tree_sha256")?,
            }),
        };
        let ids = [string(at, "project_id")?, string(at, "revision_id")?];
        Self::new(ids, number(at, "generation")?, entries, origin, stages, f)
    }
}

pub(crate) fn revision_of(binding: D, f: &mut Fuel) -> R<String> {
    text(f, |w| write!(w, "rev_{binding}"))
}
