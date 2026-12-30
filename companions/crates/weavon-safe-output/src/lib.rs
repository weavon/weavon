#![no_std]
#![forbid(unsafe_code)]

extern crate alloc;

mod accept_cff;
mod accept_font;
mod accept_image;
mod accept_jpeg;
mod accept_layout;
mod accept_office;
mod accept_pdf;
mod accept_zip;
mod codec;
mod cursor;
mod grammar;
mod preserve_tile;
mod xml;
pub use preserve_tile::*;

use cursor::{Cursor, Error, Parse};
use weavon_base::{
    BoundedVec, BudgetError, Fuel,
    hash::{Digest32, Sha256},
};

pub const EXECUTABLE_LOC_CEILING: u32 = 3_500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GrammarId {
    SafePdfV1,
    SafeDocxV1,
    SafeXlsxV1,
    SafePptxV1,
    SafeImageV1,
    SafeFontV1,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GrammarDescriptor {
    pub id: GrammarId,
    pub wire_name: &'static str,
    pub policy_id: &'static str,
    pub grammar_sha256: Digest32,
}

fn artifact(id: GrammarId) -> &'static str {
    use GrammarId::*;
    match id {
        SafePdfV1 => include_str!("../grammar/pdf.txt"),
        SafeDocxV1 => include_str!("../grammar/docx.txt"),
        SafeXlsxV1 => include_str!("../grammar/xlsx.txt"),
        SafePptxV1 => include_str!("../grammar/pptx.txt"),
        SafeImageV1 => include_str!("../grammar/image.txt"),
        SafeFontV1 => include_str!("../grammar/font.txt"),
    }
}

pub fn descriptor(id: GrammarId) -> GrammarDescriptor {
    let artifact = artifact(id);
    let mut lines = artifact.lines();
    GrammarDescriptor {
        id,
        wire_name: lines.next().unwrap_or_default(),
        policy_id: lines.next().unwrap_or_default(),
        grammar_sha256: Sha256::digest(artifact.as_bytes()),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NestedAsset {
    pub grammar: GrammarId,
    pub offset: u64,
    pub len: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AcceptResult {
    Accepted {
        consumed_bytes: u64,
        nested_assets: BoundedVec<NestedAsset>,
    },
    Rejected {
        consumed_bytes: u64,
        rejection_offset: u64,
        rule_code: u16,
    },
}

type Assets = BoundedVec<NestedAsset>;

fn check(
    grammar: GrammarId,
    bytes: &[u8],
    fuel: &mut Fuel,
    jpeg: Option<accept_jpeg::Dimensions>,
) -> Parse<Assets> {
    use GrammarId::*;
    fuel.step(1)?;
    fuel.step(bytes.len())?;
    fuel.enter()?;
    let mut assets = Assets::new();
    let c = &mut Cursor::new(bytes);
    match grammar {
        SafePdfV1 => accept_pdf::pdf(c, &mut assets, fuel),
        SafeImageV1 => accept_image::image(c, fuel, jpeg),
        SafeFontV1 => accept_font::font(c, fuel),
        office => accept_office::package(office, c, &mut assets, fuel),
    }?;
    fuel.leave()?;
    c.require(c.rest().is_empty())?;
    Ok(assets)
}

fn embedded(
    grammar: GrammarId,
    bytes: &[u8],
    (start, stored): (usize, bool),
    jpeg: Option<accept_jpeg::Dimensions>,
    assets: &mut Assets,
    fuel: &mut Fuel,
) -> Parse<()> {
    check(grammar, bytes, fuel, jpeg).map_err(|e| e.at(start, stored))?;
    if stored {
        let asset = NestedAsset {
            grammar,
            offset: start as u64,
            len: bytes.len() as u64,
        };
        assets.push(asset, fuel)?;
    }
    Ok(())
}

pub fn accept(
    grammar: GrammarId,
    candidate: &[u8],
    fuel: &mut Fuel,
) -> Result<AcceptResult, BudgetError> {
    let depth = fuel.depth();
    let result = check(grammar, candidate, fuel, None);
    while fuel.depth() > depth {
        fuel.leave()?;
    }
    let offset = match result {
        Ok(nested_assets) => {
            return Ok(AcceptResult::Accepted {
                consumed_bytes: candidate.len() as u64,
                nested_assets,
            });
        }
        Err(Error::Budget(b)) => return Err(b),
        Err(Error::Syntax(pos)) => pos as u64,
    };
    Ok(AcceptResult::Rejected {
        consumed_bytes: offset,
        rejection_offset: offset,
        rule_code: grammar as u16 + 1,
    })
}

pub fn accept_recursive(
    grammar: GrammarId,
    candidate: &[u8],
    fuel: &mut Fuel,
) -> Result<AcceptResult, BudgetError> {
    accept(grammar, candidate, fuel)
}
