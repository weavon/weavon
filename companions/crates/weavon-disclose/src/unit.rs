use crate::handle::{rule, single_line, slug};
use crate::{Digest32 as D, Error, Fuel, Result, copy_text, hash, require};
use alloc::string::String;

pub type NodeId = [u8; 16];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capacity {
    pub(crate) pages: u32,
    pub(crate) units: u64,
    pub(crate) layers: u8,
    pub(crate) height: u8,
}

impl Capacity {
    pub fn new(pages: u32, f: &mut Fuel) -> Result<Self> {
        if pages == 0 || pages.checked_mul(65536).is_none() {
            return Err(Error::Capacity);
        }
        Self::dimensions(pages, u64::from(pages) * 1280, f)
    }
    fn dimensions(pages: u32, units: u64, f: &mut Fuel) -> Result<Self> {
        let mut power = 3u64;
        let mut layers = 1;
        while power <= units {
            f.step(1)?;
            power = power.checked_mul(3).ok_or(Error::Capacity)?;
            layers += 1;
        }
        let nodes = units.checked_add(1).ok_or(Error::Capacity)?;
        let slots = nodes
            .checked_mul(3 * u64::from(layers))
            .and_then(|v| v.checked_add(units))
            .ok_or(Error::Capacity)?;
        let height = slots
            .checked_next_power_of_two()
            .ok_or(Error::Capacity)?
            .ilog2() as u8;
        f.step(1)?;
        Ok(Self {
            pages,
            units,
            layers,
            height,
        })
    }
    #[cfg(test)]
    pub(crate) fn small(units: u32, f: &mut Fuel) -> Result<Self> {
        Self::dimensions(1, units.into(), f)
    }
    pub fn pages(self) -> u32 {
        self.pages
    }
    pub fn units(self) -> u64 {
        self.units
    }
    pub fn layers(self) -> u8 {
        self.layers
    }
    pub fn height(self) -> u8 {
        self.height
    }
    pub fn leaves(self) -> u64 {
        1u64 << self.height
    }
    pub(crate) fn envelope(self, signed: bool) -> Result<u32> {
        (self.pages * 65536)
            .checked_add(if signed { 2097152 } else { 0 })
            .ok_or(Error::EnvelopeOverflow)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Commitment {
    pub root: D,
    pub capacity: Capacity,
    pub start: NodeId,
    pub end: NodeId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisclosedOutputPin {
    pub digest: D,
    pub page_count: u32,
    pub byte_size: u64,
}

impl DisclosedOutputPin {
    pub(crate) fn validate(self, class: Capacity) -> Result<()> {
        require(self.byte_size != 0 && (1..=class.pages).contains(&self.page_count))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MaskId<'a>(pub &'a str);

impl MaskId<'_> {
    pub(crate) fn validate(self) -> Result<()> {
        require(
            self.0.strip_prefix("m_").is_some_and(|s| {
                (1..=8).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())
            }),
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UnitData<T> {
    Word {
        text: T,
        style: D,
        outline: D,
        cell: Option<T>,
    },
    ParaBreak,
    Fixed {
        template: T,
        slot: T,
        width: u32,
        value: T,
        outline: D,
    },
}
pub type Unit<'a> = UnitData<&'a str>;
pub type VisibleUnit = UnitData<String>;

impl VisibleUnit {
    pub fn borrowed(&self) -> Unit<'_> {
        match self {
            Self::Word {
                text,
                style,
                outline,
                cell,
            } => Unit::Word {
                text,
                style: *style,
                outline: *outline,
                cell: cell.as_deref(),
            },
            Self::ParaBreak => Unit::ParaBreak,
            Self::Fixed {
                template,
                slot,
                width,
                value,
                outline,
            } => Unit::Fixed {
                template,
                slot,
                width: *width,
                value,
                outline: *outline,
            },
        }
    }
}

impl Unit<'_> {
    pub(crate) fn validate(self, f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        match self {
            Self::Word { text, cell, .. } => {
                if let Some(role) = cell {
                    single_line(role, f)?;
                }
                require(!text.is_empty())
            }
            Self::ParaBreak => Ok(()),
            Self::Fixed {
                template,
                slot,
                width,
                value,
                ..
            } => {
                rule(template, f)?;
                require(slug(slot, 1, 64, false) && width > 0 && value.len() <= width as usize)
            }
        }
    }
    pub(crate) fn owned(self, f: &mut Fuel) -> Result<VisibleUnit> {
        Ok(match self {
            Self::Word {
                text,
                style,
                outline,
                cell,
            } => VisibleUnit::Word {
                text: copy_text(text, f)?,
                style,
                outline,
                cell: cell.map(|s| copy_text(s, f)).transpose()?,
            },
            Self::ParaBreak => VisibleUnit::ParaBreak,
            Self::Fixed {
                template,
                slot,
                width,
                value,
                outline,
            } => VisibleUnit::Fixed {
                template: copy_text(template, f)?,
                slot: copy_text(slot, f)?,
                width,
                value: copy_text(value, f)?,
                outline,
            },
        })
    }
    pub(crate) fn content(self, f: &mut Fuel) -> Result<Option<D>> {
        match self {
            Self::Word {
                text,
                style,
                outline,
                cell,
            } => hash(
                &[
                    b"weavon.unit.word.v1\0",
                    text.as_bytes(),
                    &[0],
                    style.as_bytes(),
                    outline.as_bytes(),
                    &[u8::from(cell.is_some())],
                    cell.unwrap_or("").as_bytes(),
                ],
                f,
            )
            .map(Some),
            Self::ParaBreak => Ok(None),
            Self::Fixed {
                template,
                slot,
                width,
                value,
                outline,
            } => hash(
                &[
                    b"weavon.unit.fixed_slot.v1\0",
                    template.as_bytes(),
                    &[0],
                    slot.as_bytes(),
                    &[0],
                    &width.to_be_bytes(),
                    value.as_bytes(),
                    &[0],
                    outline.as_bytes(),
                ],
                f,
            )
            .map(Some),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Opening {
    pub slot: u64,
    pub from: NodeId,
    pub to: NodeId,
    pub salt: [u8; 16],
}

impl Opening {
    pub fn unit(self, unit: Unit<'_>, f: &mut Fuel) -> Result<D> {
        let kind = match unit {
            Unit::Word { .. } => 1,
            Unit::ParaBreak => 2,
            Unit::Fixed { .. } => 3,
        };
        let content = unit.content(f)?;
        let tail = content
            .as_ref()
            .map_or(&[][..], |d| d.as_bytes().as_slice());
        hash(&[&[1, kind], &self.from, &self.to, &self.salt, tail], f)
    }
    pub fn edge(self, layer: u8, f: &mut Fuel) -> Result<D> {
        hash(&[&[2, layer], &self.from, &self.to, &self.salt], f)
    }
}

pub(crate) fn parent(left: D, right: D, f: &mut Fuel) -> Result<D> {
    hash(&[&[0], left.as_bytes(), right.as_bytes()], f)
}
