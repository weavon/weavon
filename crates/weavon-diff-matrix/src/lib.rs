#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![no_std]
#![forbid(unsafe_code)]

//! Compare original files and their reader-extracted text without host access.
//!
//! ```
//! use weavon_diff_matrix::{compare, Document, Fuel, Options};
//! let docs = [Document::markdown("a", "red"), Document::markdown("b", "red blue")];
//! let mut fuel = Fuel::new(1 << 20, 1 << 20, 32);
//! let matrix = compare(&docs, Options::default(), &mut fuel)?;
//! assert_eq!(matrix.pairs()[0].score.words.added, 1);
//! assert!(matrix.csv(&mut fuel)?.contains("3333"));
//! # Ok::<(), weavon_diff_matrix::Error>(())
//! ```

extern crate alloc;

pub use weavon_base::{BudgetError, Fuel, hash::Digest32};
mod date;
pub use date::{ExternalTimestamp, TimestampSource, Utc};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    Limit(BudgetError),
    DocumentLimit,
    InvalidOptions,
    DuplicateLabel,
    InconsistentText,
    InvalidTimestamp,
    InvalidPackage,
    InvalidMetadata,
}

impl From<BudgetError> for Error {
    fn from(error: BudgetError) -> Self {
        Self::Limit(error)
    }
}

pub type Result<T> = core::result::Result<T, Error>;

mod metadata;
pub use metadata::{Format, Metadata, extract};

mod lineage;
mod render;
mod score;
pub use lineage::{Edge, Finding, Lineage};
pub use score::{Edits, Score};

use alloc::vec::Vec;
use score::{Scratch, Text};
use weavon_base::{BoundedVec, hash::Sha256};

pub const MAX_DOCUMENTS: usize = 64;

#[derive(Clone, Copy, Debug)]
pub struct Document<'a> {
    pub label: &'a str,
    pub format: Format,
    pub bytes: &'a [u8],
    pub text: &'a str,
    pub fallback: Option<ExternalTimestamp>,
}

impl<'a> Document<'a> {
    pub fn markdown(label: &'a str, source: &'a str) -> Self {
        let body = source.trim_start_matches('\u{feff}');
        Self {
            label,
            format: Format::Text,
            bytes: source.as_bytes(),
            text: metadata::frontmatter(body.as_bytes())
                .map_or(body, |(_, offset)| &body[offset..]),
            fallback: None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub max_documents: usize,
    pub near_bp: u16,
    pub outlier_bp: u16,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            max_documents: MAX_DOCUMENTS,
            near_bp: 9000,
            outlier_bp: 3000,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Version<'a> {
    pub label: &'a str,
    pub digest: Digest32,
    pub dates: Metadata,
    pub representative: u8,
    pub cluster: u8,
    pub outlier: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Pair {
    pub a: u8,
    pub b: u8,
    pub score: Score,
    pub near: bool,
}

#[derive(Debug, Eq, PartialEq)]
pub struct Matrix<'a> {
    versions: Vec<Version<'a>>,
    pairs: Vec<Pair>,
    lineage: Lineage,
}

fn index(n: usize, i: usize, j: usize) -> usize {
    i * (2 * n - i - 1) / 2 + j - i - 1
}

impl<'a> Matrix<'a> {
    pub fn versions(&self) -> &[Version<'a>] {
        &self.versions
    }
    pub fn pairs(&self) -> &[Pair] {
        &self.pairs
    }
    pub fn score(&self, a: usize, b: usize) -> Option<Score> {
        let n = self.versions.len();
        if a.max(b) >= n {
            return None;
        }
        Some(match a.cmp(&b) {
            core::cmp::Ordering::Less => self.pairs[index(n, a, b)].score,
            core::cmp::Ordering::Equal => Score::identical(),
            core::cmp::Ordering::Greater => self.pairs[index(n, b, a)].score.reverse(),
        })
    }
}

fn storage<T>(n: usize, width: usize, fuel: &mut Fuel) -> Result<Vec<T>> {
    let mut v = Vec::new();
    fuel.reserve(
        n.checked_mul(width.max(core::mem::size_of::<T>()))
            .ok_or(BudgetError::Overflow)?,
    )?;
    v.try_reserve_exact(n)
        .map_err(|_| BudgetError::BytesExhausted)?;
    Ok(v)
}

/// Build a label-sorted matrix. The caller supplies one logical block per text line.
/// Each label must be unique. Identical byte slices must have the same text and format.
pub fn compare<'a>(
    inputs: &[Document<'a>],
    options: Options,
    fuel: &mut Fuel,
) -> Result<Matrix<'a>> {
    let n = inputs.len();
    if n > options.max_documents.min(MAX_DOCUMENTS) {
        return Err(Error::DocumentLimit);
    }
    if options.near_bp > 10000 || options.outlier_bp > options.near_bp {
        return Err(Error::InvalidOptions);
    }
    fuel.step(1 + n * n)?;
    let mut order = [0usize; MAX_DOCUMENTS];
    for (i, d) in inputs.iter().enumerate() {
        fuel.step(
            d.label
                .len()
                .checked_mul(n + 1)
                .ok_or(BudgetError::Overflow)?,
        )?;
        order[i] = i;
    }
    let order = &mut order[..n];
    order.sort_unstable_by_key(|&i| inputs[i].label);
    let mut versions: Vec<Version<'a>> = storage(n, 256, fuel)?;
    let mut texts = storage(n, 80, fuel)?;
    for (i, &k) in order.iter().enumerate() {
        let d = inputs[k];
        if i > 0 && inputs[order[i - 1]].label == d.label {
            return Err(Error::DuplicateLabel);
        }
        fuel.step(d.bytes.len())?;
        let digest = Sha256::digest(d.bytes);
        let mut rep = i;
        for (j, v) in versions.iter().enumerate() {
            if digest != v.digest {
                continue;
            }
            let prev = inputs[order[j]];
            fuel.step(d.bytes.len())?;
            if d.bytes == prev.bytes {
                fuel.step(d.text.len())?;
                if d.text != prev.text || d.format != prev.format {
                    return Err(Error::InconsistentText);
                }
                rep = j;
                break;
            }
        }
        let dates = if rep == i {
            texts.push(Some(Text::new(d.text, fuel)?));
            match extract(d.format, d.bytes, d.fallback, fuel) {
                Err(Error::InvalidMetadata | Error::InvalidPackage) => Metadata {
                    invalid: true,
                    fallback: d.fallback,
                    ..Metadata::default()
                },
                result => result?,
            }
        } else {
            texts.push(None);
            Metadata {
                fallback: d.fallback,
                ..versions[rep].dates
            }
        };
        versions.push(Version {
            label: d.label,
            digest,
            dates,
            representative: rep as u8,
            cluster: rep as u8,
            outlier: false,
        });
    }
    let mut pairs: BoundedVec<Pair> = BoundedVec::new();
    pairs.try_reserve_exact(n * n.saturating_sub(1) / 2, fuel)?;
    let mut scratch = Scratch::default();
    for i in 0..n {
        for j in i + 1..n {
            let a = versions[i].representative as usize;
            let b = versions[j].representative as usize;
            let score = if a == b {
                Score::identical()
            } else if (a, b) != (i, j) {
                let s = pairs[index(n, a.min(b), a.max(b))].score;
                if a > b { s.reverse() } else { s }
            } else {
                let x = texts[a].as_ref().ok_or(Error::InconsistentText)?;
                let y = texts[b].as_ref().ok_or(Error::InconsistentText)?;
                scratch.score(x, y, fuel)?
            };
            pairs.push(
                Pair {
                    a: i as u8,
                    b: j as u8,
                    score,
                    near: !score.exact && score.similarity_bp >= options.near_bp,
                },
                fuel,
            )?;
        }
    }
    let mut matrix = Matrix {
        versions,
        pairs: pairs.into_vec(),
        lineage: Lineage::default(),
    };
    matrix.analyze(options, fuel)?;
    Ok(matrix)
}
