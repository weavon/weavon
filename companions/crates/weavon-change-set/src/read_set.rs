use crate::{
    D, Error, R, Readback, Snapshot,
    manifest::{FILES, elements, revision, string},
    snapshot::{Row, write_names, write_revisions},
    stage::host,
    text::{fold, hash, managed, text},
};
use alloc::string::String;
use core::{fmt::Write as _, iter};
use weavon_base::{
    BoundedVec, Fuel,
    json::{JsonKind, JsonRef, JsonValue},
};

/// Every read of one analysis, checked against the snapshot that it used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReadSet {
    snapshot: Snapshot,
    canonical: String,
    digest: D,
}

impl ReadSet {
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    /// `S = H([revision, generation, read set])`.
    pub fn digest(&self) -> D {
        self.digest
    }
    /// `S` for the generation that replaced the base.
    ///
    /// Equal reads give an equal analysis. For other reads, only the host can
    /// say what the analysis finds.
    pub(crate) fn observe(&self, now: &Snapshot, check: &mut dyn Readback, f: &mut Fuel) -> R<D> {
        let (old, new) = (&self.snapshot.inner, &now.inner);
        let reads = new.manifest.names.len() + new.absent.len();
        f.step(reads.saturating_mul(size_of::<Row>()))?;
        if old.manifest.names == new.manifest.names
            && old.manifest.rows == new.manifest.rows
            && old.absent == new.absent
        {
            return tree(&self.canonical, now, f);
        }
        let reads = check.reanalyze(now, f).map_err(host)?;
        Ok(now.bind(reads.as_bytes(), f).map_err(host)?.digest)
    }
}

fn tree(canonical: &str, s: &Snapshot, f: &mut Fuel) -> R<D> {
    let (revision, generation) = (s.revision_id(), s.generation());
    let row = text(f, |w| {
        write!(w, r#"["{revision}",{generation},{canonical}]"#)
    })?;
    hash(row.as_bytes(), f)
}

/// Whether each number in canonical JSON is an integer in its shortest form.
/// Other spellings of one integer would give one read set several digests.
fn plain_numbers(canonical: &str) -> bool {
    let (mut quoted, mut escaped) = (false, false);
    let ends = |c| {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => quoted = !quoted,
            '[' | ']' | '{' | '}' | ',' | ':' => return !quoted,
            _ => {}
        }
        false
    };
    canonical.split(ends).all(|token| {
        let digits = match token.as_bytes() {
            [b'-', b'1'..=b'9', rest @ ..] | [b'1'..=b'9', rest @ ..] => rest,
            [b'-' | b'0', ..] => return token == "0",
            _ => return true,
        };
        digits.iter().all(u8::is_ascii_digit)
    })
}

/// The `"key":value` members of canonical JSON object text.
fn members(object: &str) -> impl Iterator<Item = &str> {
    let mut rest = object
        .strip_prefix('{')
        .and_then(|s| s.strip_suffix('}'))
        .unwrap_or("");
    iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let (mut depth, mut quoted, mut escaped) = (0, false, false);
        let ends = |b| {
            match b {
                _ if escaped => escaped = false,
                b'\\' => escaped = true,
                b'"' => quoted = !quoted,
                _ if quoted => {}
                b'[' | b'{' => depth += 1,
                b']' | b'}' => depth -= 1,
                b',' => return depth == 0,
                _ => {}
            }
            false
        };
        let end = rest.bytes().position(ends).unwrap_or(rest.len());
        let member = &rest[..end];
        rest = rest.get(end + 1..).unwrap_or("");
        Some(member)
    })
}

/// Write the read set again with the reads of the snapshot in place of its own.
fn repeat(canonical: &str, s: &Snapshot, f: &mut Fuel) -> R<String> {
    f.step(canonical.len())?;
    text(f, |w| {
        for (i, member) in members(canonical).enumerate() {
            w.write_char(if i == 0 { '{' } else { ',' })?;
            if member.starts_with(r#""absent":"#) {
                w.write_str(r#""absent":"#)?;
                write_names(w, s.absent().iter())?;
            } else if member.starts_with(r#""revisions":"#) {
                w.write_str(r#""revisions":"#)?;
                write_revisions(w, &s.inner.manifest)?;
            } else {
                w.write_str(member)?;
            }
        }
        w.write_char('}')
    })
}

impl Snapshot {
    /// Bind an RFC 11 read set to this snapshot.
    ///
    /// The bytes must be canonical JSON, and each number must be an integer in
    /// its shortest form. `revisions` must list each file of the snapshot with
    /// its digest and analysis, and `absent` must repeat the names of the pin.
    /// The store keeps the other members and does not interpret them.
    pub fn bind(&self, canonical_read_set: &[u8], f: &mut Fuel) -> R<ReadSet> {
        let doc = JsonValue::parse_bytes(canonical_read_set, f)?;
        let canonical = doc.canonical(f)?;
        f.step(canonical.len())?;
        if canonical.as_bytes() != canonical_read_set || !plain_numbers(&canonical) {
            return Err(Error::Invalid);
        }
        if string(doc.root(), "project_id")? != self.project_id() {
            return Err(Error::Unmanaged);
        }
        self.explain(doc.root(), f)?;
        if repeat(&canonical, self, f)? != canonical {
            return Err(Error::Invalid);
        }
        Ok(ReadSet {
            snapshot: self.clone(),
            digest: tree(&canonical, self, f)?,
            canonical,
        })
    }

    /// Give the exact error for a read that this snapshot does not support.
    fn explain(&self, reads: JsonRef<'_>, f: &mut Fuel) -> R<()> {
        let m = &self.inner.manifest;
        let (revisions, absent) = (elements(reads, "revisions")?, elements(reads, "absent")?);
        if revisions.len() + absent.len() > FILES {
            return Err(Error::Invalid);
        }
        let mut names = BoundedVec::new();
        for row in revisions {
            let row = revision(row?)?;
            match self.revision(row.source_id) {
                Ok(own) if own == row => {}
                Ok(_) => return Err(Error::Reanalyze),
                Err(_) => return Err(m.stranger(row.source_id, f)?),
            }
            names.push(row.source_id, f)?;
        }
        for name in absent {
            let JsonKind::String(name) = name?.kind() else {
                return Err(Error::Invalid);
            };
            if m.holds(name, f)? || !managed(name) {
                return Err(m.stranger(name, f)?);
            }
            names.push(name, f)?;
        }
        fold(names.iter().copied(), f).map(drop)
    }
}
