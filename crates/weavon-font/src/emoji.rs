//! The glyphs of an emoji that has more than one character.

use crate::face::{Face, GlyphId, tag};
use crate::fallback::is_ignorable_char;
use crate::otl;
use crate::reader::{Ends, KEY, find_record, offset32_at, slice, tail, u16_at, u32_at};

const MAX_SEQUENCE: usize = 32;

const MAX_CHAINS: usize = 16;

const MAX_SUBTABLES: usize = 64;

/// The glyph of a removed position (`morx`).
const DELETED: u16 = 0xFFFF;

fn is_variation_selector(c: char) -> bool {
    matches!(c, '\u{FE00}'..='\u{FE0F}')
}

/// Returns true for a flag letter or the keycap mark. These characters start or
/// end an emoji sequence and have no emoji image of their own.
pub(crate) fn is_sequence_part(c: char) -> bool {
    matches!(c, '\u{1F1E6}'..='\u{1F1FF}' | '\u{20E3}')
}

/// One glyph emitted by [`sequence_glyphs`], with optional `GPOS` mark
/// attachment offsets relative to the current pen.
pub(crate) struct SequenceGlyph {
    pub(crate) index: usize,
    pub(crate) glyph: GlyphId,
    pub(crate) x_offset: i16,
    pub(crate) y_offset: i16,
    pub(crate) zero_advance: bool,
}

/// Returns the glyphs that the font has for the full emoji sequence `chars`,
/// from `GSUB` or else from `morx`, with `GPOS` `mark` attachment applied when
/// the sequence expands to more than one glyph. Each glyph has the index of
/// its first character. The result is `None` when the font has no such glyphs.
pub(crate) fn sequence_glyphs(face: &Face<'_>, chars: &[char]) -> Option<Vec<SequenceGlyph>> {
    if chars.len() > MAX_SEQUENCE {
        return None;
    }
    let gsub = face.opt_table(face.idx.gsub);
    let read = |selectors: bool| {
        let mut glyphs = Vec::with_capacity(chars.len());
        for (index, &c) in chars.iter().enumerate() {
            let hidden = is_ignorable_char(c);
            match face.glyph(c) {
                Some(glyph) if selectors || !is_variation_selector(c) => {
                    glyphs.push((index, glyph.0));
                }
                None if !hidden => return None,
                _ => {}
            }
        }
        if gsub.is_empty() {
            substitute(face.find_table(tag::MORX)?, &mut glyphs)?;
        } else {
            ligate(gsub, &mut glyphs);
        }
        // A joiner or a selector that stays has no image.
        glyphs.retain(|&(index, glyph)| {
            let c = chars.get(index).copied();
            c.is_some_and(|c| !is_ignorable_char(c) || face.glyph(c) != Some(GlyphId(glyph)))
        });
        if let Some((first, _)) = glyphs.first_mut() {
            *first = 0;
        }
        Some(glyphs)
    };
    let mapped = |(index, &c): (usize, &char)| Some((index, face.glyph(c)?.0));
    let visible = chars.iter().enumerate();
    let visible = visible.filter(|&(_, &c)| !is_ignorable_char(c));
    let plain: Vec<(usize, u16)> = visible.filter_map(mapped).collect();
    [true, false].into_iter().find_map(|selectors| {
        let glyphs = read(selectors)?;
        let known = |&(_, glyph): &(usize, u16)| glyph != 0 && glyph < face.num_glyphs();
        let joined = !glyphs.is_empty() && glyphs.len() <= plain.len() && glyphs != plain;
        (joined && glyphs.iter().all(known)).then(|| position_sequence(face, glyphs))
    })
}

fn position_sequence(face: &Face<'_>, glyphs: Vec<(usize, u16)>) -> Vec<SequenceGlyph> {
    let gpos = face.opt_table(face.idx.gpos);
    let lookups = if glyphs.len() > 1 && !gpos.is_empty() {
        otl::feature_lookups(gpos, *b"mark")
    } else {
        Vec::new()
    };
    let mut out = Vec::with_capacity(glyphs.len());
    let mut base: Option<(u16, i32)> = None;
    for (index, raw) in glyphs {
        let glyph = GlyphId(raw);
        if !lookups.is_empty()
            && let Some((base_glyph, adv_since_base)) = base
            && let Some((dx, dy)) = otl::mark_to_base(gpos, &lookups, base_glyph, raw)
        {
            let x_offset = (i32::from(dx) - adv_since_base)
                .clamp(i32::from(i16::MIN), i32::from(i16::MAX)) as i16;
            out.push(SequenceGlyph {
                index,
                glyph,
                x_offset,
                y_offset: dy,
                zero_advance: true,
            });
            continue;
        }
        base = Some((raw, i32::from(face.advance(glyph))));
        out.push(SequenceGlyph {
            index,
            glyph,
            x_offset: 0,
            y_offset: 0,
            zero_advance: false,
        });
    }
    out
}

fn ligate(gsub: &[u8], glyphs: &mut Vec<(usize, u16)>) {
    for feature in [*b"ccmp", *b"liga"] {
        let lookups = otl::feature_lookups(gsub, feature);
        let mut at = 0;
        while at < glyphs.len() {
            let rest: Vec<u16> = glyphs.iter().skip(at).map(|&(_, glyph)| glyph).collect();
            match otl::ligature_subst(gsub, &lookups, &rest) {
                Some((ligature, count)) if count > 1 => {
                    if let Some((_, glyph)) = glyphs.get_mut(at) {
                        *glyph = ligature;
                    }
                    glyphs.drain(at + 1..at + count);
                }
                _ => at += 1,
            }
        }
    }
}

/// Applies the subtables of `morx` that a font turns on by default.
fn substitute(morx: &[u8], glyphs: &mut Vec<(usize, u16)>) -> Option<()> {
    let mut ids: Vec<u16> = glyphs.iter().map(|&(_, glyph)| glyph).collect();
    let chains = offset32_at(morx, 4)?.min(MAX_CHAINS);
    let mut chain = tail(morx, 8)?;
    for _ in 0..chains {
        let flags = u32_at(chain, 0)?;
        let features = offset32_at(chain, 8)?;
        let subtables = offset32_at(chain, 12)?.min(MAX_SUBTABLES);
        let mut at = features.checked_mul(12)?.checked_add(16)?;
        for _ in 0..subtables {
            let length = offset32_at(chain, at)?;
            let coverage = u32_at(chain, at + 4)?;
            let subtable = slice(chain, at, length)?;
            if u32_at(chain, at + 8)? & flags != 0 {
                apply(tail(subtable, 12)?, coverage & 0xFF, &mut ids);
            }
            at = at.checked_add(length)?;
        }
        chain = tail(chain, offset32_at(chain, 4)?)?;
    }
    for ((_, glyph), id) in glyphs.iter_mut().zip(ids) {
        *glyph = id;
    }
    glyphs.retain(|&(_, glyph)| glyph != DELETED);
    Some(())
}

const CONTEXTUAL: u32 = 1;
const LIGATURE: u32 = 2;
const NONCONTEXTUAL: u32 = 4;

fn apply(table: &[u8], kind: u32, glyphs: &mut [u16]) -> Option<()> {
    match kind {
        CONTEXTUAL => {
            let lookups = tail(table, offset32_at(table, 16)?)?;
            let mut mark = None;
            run(table, 8, glyphs, |glyphs, at, flags, data| {
                let mut replace = |position: Option<usize>, index: usize| {
                    let lookup = u16_at(data, index).filter(|&lookup| lookup != 0xFFFF)?;
                    let lookup = tail(lookups, offset32_at(lookups, 4 * usize::from(lookup))?)?;
                    let glyph = glyphs.get_mut(position?)?;
                    *glyph = lookup_value(lookup, *glyph)?;
                    Some(())
                };
                replace(mark, 0);
                replace(Some(at), 2);
                if flags & 0x8000 != 0 {
                    mark = Some(at);
                }
            })
        }
        LIGATURE => {
            let actions = tail(table, offset32_at(table, 16)?)?;
            let components = tail(table, offset32_at(table, 20)?)?;
            let ligatures = tail(table, offset32_at(table, 24)?)?;
            let mut open: Vec<usize> = Vec::new();
            run(table, 6, glyphs, |glyphs, at, flags, data| {
                if flags & 0x8000 != 0 && at < glyphs.len() && open.last() != Some(&at) {
                    open.push(at);
                }
                if flags & 0x2000 != 0
                    && let Some(first) = u16_at(data, 0)
                {
                    let actions = tail(actions, 4 * usize::from(first)).unwrap_or_default();
                    join(actions, components, ligatures, &mut open, glyphs);
                }
            })
        }
        NONCONTEXTUAL => {
            for glyph in glyphs {
                *glyph = lookup_value(table, *glyph).unwrap_or(*glyph);
            }
            Some(())
        }
        _ => None,
    }
}

fn run(
    table: &[u8],
    entry_size: usize,
    glyphs: &mut [u16],
    mut step: impl FnMut(&mut [u16], usize, u16, &[u8]),
) -> Option<()> {
    let classes = offset32_at(table, 0)?;
    let class_table = tail(table, offset32_at(table, 4)?)?;
    let states = tail(table, offset32_at(table, 8)?)?;
    let entries = tail(table, offset32_at(table, 12)?)?;
    let (mut state, mut at) = (0, 0);
    // An entry can keep the position, so a damaged table needs a limit.
    for _ in 0..8 * (glyphs.len() + 1) {
        let class = match glyphs.get(at) {
            None => 0,
            Some(&DELETED) => 2,
            Some(&glyph) => lookup_value(class_table, glyph)
                .map(usize::from)
                .filter(|&class| class < classes)
                .unwrap_or(1),
        };
        let cell = classes.checked_mul(state)?.checked_add(class)?;
        let index = u16_at(states, cell.checked_mul(2)?)?;
        let entry = slice(entries, usize::from(index) * entry_size, entry_size)?;
        let flags = u16_at(entry, 2)?;
        step(glyphs, at, flags, tail(entry, 4)?);
        if at >= glyphs.len() {
            break;
        }
        state = usize::from(u16_at(entry, 0)?);
        if flags & 0x4000 == 0 {
            at += 1;
        }
    }
    Some(())
}

fn join(
    actions: &[u8],
    components: &[u8],
    ligatures: &[u8],
    open: &mut Vec<usize>,
    glyphs: &mut [u16],
) {
    let mut index = 0;
    let mut made = Vec::new();
    for step in 0.. {
        let (Some(at), Some(action)) = (open.pop(), u32_at(actions, 4 * step)) else {
            break;
        };
        let Some(glyph) = glyphs.get_mut(at) else {
            break;
        };
        // The low 30 bits are a signed offset.
        let offset = i64::from((action << 2).cast_signed() >> 2);
        let component = usize::try_from(i64::from(*glyph) + offset)
            .ok()
            .and_then(|component| u16_at(components, component.checked_mul(2)?));
        index += usize::from(component.unwrap_or(0));
        *glyph = DELETED;
        if action & 0xC000_0000 != 0 {
            *glyph = u16_at(ligatures, 2 * index).unwrap_or(DELETED);
            made.push(at);
        }
        if action & 0x8000_0000 != 0 {
            break;
        }
    }
    open.extend(made.into_iter().rev());
}

fn lookup_value(table: &[u8], glyph: u16) -> Option<u16> {
    let units = || {
        Some((
            usize::from(u16_at(table, 2)?),
            usize::from(u16_at(table, 4)?),
        ))
    };
    // A segment starts with its last glyph and its first glyph.
    const SEGMENT: Ends = [2, 0];
    let segment = || {
        let (size, count) = units().filter(|&(size, _)| size >= 6)?;
        find_record(table, 12, count, size, SEGMENT, glyph)
    };
    match u16_at(table, 0)? {
        0 => u16_at(table, 2 + 2 * usize::from(glyph)),
        2 => u16_at(table, segment()? + 4),
        4 => {
            let at = segment()?;
            let first = u16_at(table, at + 2)?;
            let values = usize::from(u16_at(table, at + 4)?);
            u16_at(table, values + 2 * usize::from(glyph.checked_sub(first)?))
        }
        6 => {
            let (size, count) = units().filter(|&(size, _)| size >= 4)?;
            let at = find_record(table, 12, count, size, KEY, glyph)?;
            u16_at(table, at + 2)
        }
        8 => {
            let index = glyph.checked_sub(u16_at(table, 2)?)?;
            (index < u16_at(table, 4)?)
                .then(|| u16_at(table, 6 + 2 * usize::from(index)))
                .flatten()
        }
        _ => None,
    }
}
