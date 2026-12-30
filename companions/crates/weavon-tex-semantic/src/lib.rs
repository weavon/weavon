#![forbid(unsafe_code)]

pub mod bibliography;
pub mod origins;
use std::collections::BTreeMap;
pub use weavon_base::{
    BudgetError, Fuel,
    hash::{Digest32, Sha256},
};

pub type Files = BTreeMap<String, String>;
pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    Budget(BudgetError),
    Resource,
    Origin,
    UnbalancedGroup,
    Duplicate,
    InvalidStructure,
    MissingAlt(u64),
    /// The figure has no image, so a sighted reader would see nothing.
    MissingImage(u64),
    /// The figure image has a format that an HTML `img` element cannot show.
    ImageFormat(u64),
    Unresolved {
        id: u64,
        source: String,
        outline: Digest32,
        reason: String,
    },
    InvalidMath,
    InvalidPath,
    Bibliography(weavon_bst::Error),
    MissingCitation,
    Control,
    Cycle,
    NonConvergent,
    Placement,
    Drift,
    Alignment,
    Proof,
}

impl From<BudgetError> for Error {
    fn from(e: BudgetError) -> Self {
        Self::Budget(e)
    }
}
impl From<weavon_bst::Error> for Error {
    fn from(e: weavon_bst::Error) -> Self {
        match e {
            weavon_bst::Error::Budget(b) => Self::Budget(b),
            _ => Self::Bibliography(e),
        }
    }
}
impl From<weavon_base::xml::XmlError> for Error {
    fn from(e: weavon_base::xml::XmlError) -> Self {
        match e {
            weavon_base::xml::XmlError::Budget(b) => Self::Budget(b),
            _ => Self::Control,
        }
    }
}
impl From<weavon_page_diff::Error> for Error {
    fn from(e: weavon_page_diff::Error) -> Self {
        match e {
            weavon_page_diff::Error::Budget(b) => Self::Budget(b),
            _ => Self::Drift,
        }
    }
}
impl From<weavon_proof_check::Error> for Error {
    fn from(e: weavon_proof_check::Error) -> Self {
        match e {
            weavon_proof_check::Error::Budget(b) => Self::Budget(b),
            _ => Self::Proof,
        }
    }
}

fn scoped<T>(f: &mut Fuel, run: impl FnOnce(&mut Fuel) -> Result<T>) -> Result<T> {
    let depth = f.depth();
    f.enter()?;
    let result = run(f);
    while f.depth() > depth {
        f.leave()?;
    }
    result
}

fn charge(f: &mut Fuel, n: usize, per_item: usize) -> Result<()> {
    f.step(n.max(1))?;
    f.reserve(n.checked_mul(per_item).ok_or(BudgetError::Overflow)?)?;
    Ok(())
}

fn path(name: &str) -> Result<()> {
    if name.len() > 512
        || name.split('/').any(|s| {
            matches!(s, "" | "." | "..")
                || !s
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".-_+=,@~()".contains(&c))
        })
    {
        return Err(Error::InvalidPath);
    }
    Ok(())
}

fn field(hash: &mut Sha256, bytes: &[u8], f: &mut Fuel) -> Result<()> {
    f.step(bytes.len().saturating_add(8))?;
    hash.update(&(bytes.len() as u64).to_be_bytes());
    hash.update(bytes);
    Ok(())
}

fn quote(out: &mut String, text: &str, f: &mut Fuel) -> Result<()> {
    charge(f, text.len().saturating_add(2), 6)?;
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c < ' ' => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    Ok(())
}

fn file_hash(files: &Files, f: &mut Fuel) -> Result<Digest32> {
    let mut h = Sha256::new();
    for (name, data) in files {
        field(&mut h, name.as_bytes(), f)?;
        field(&mut h, data.as_bytes(), f)?;
    }
    Ok(h.finalize())
}

pub mod alignment;
pub mod html;
mod outline;
pub mod structure;
pub mod tap;
