use std::ops::Range;

/// The size of the offset table and of one table record of a font file
/// (ISO/IEC 14496-22).
const HEADER_LEN: usize = 12;
const RECORD_LEN: usize = 16;

/// A `name` table of version 0 with no record.
const NO_NAMES: [u8; 6] = [0, 0, 0, 0, 0, 6];

/// The tables that ISO/IEC 14496-22 names.
const TAGS: [&[u8; 4]; 50] = [
    b"BASE", b"CBDT", b"CBLC", b"CFF ", b"CFF2", b"COLR", b"CPAL", b"DSIG", b"EBDT", b"EBLC",
    b"EBSC", b"GDEF", b"GPOS", b"GSUB", b"HVAR", b"JSTF", b"LTSH", b"MATH", b"MERG", b"MVAR",
    b"OS/2", b"PCLT", b"STAT", b"SVG ", b"VDMX", b"VORG", b"VVAR", b"avar", b"cmap", b"cvar",
    b"cvt ", b"fpgm", b"fvar", b"gasp", b"glyf", b"gvar", b"hdmx", b"head", b"hhea", b"hmtx",
    b"kern", b"loca", b"maxp", b"meta", b"name", b"post", b"prep", b"sbix", b"vhea", b"vmtx",
];

struct Table {
    tag: [u8; 4],
    record: usize,
    data: Range<usize>,
}

/// Returns the data of `program` that can hold a text. The table directory
/// of a font file holds only the names of the format and numbers.
pub(crate) fn searchable(program: &[u8]) -> &[u8] {
    match tables(program) {
        Some(tables) if tables.iter().all(|table| TAGS.contains(&&table.tag)) => {
            &program[directory_len(tables.len())..]
        }
        _ => program,
    }
}

/// Returns `program` with an empty `name` table and with new checksums, or
/// `None` when `program` is not a font file that has the table. The `name`
/// table holds text about the font, such as its license, and no glyph. Each
/// other table keeps its bytes and its place.
pub(crate) fn without_names(program: &[u8]) -> Option<Vec<u8>> {
    let tables = tables(program)?;
    let find = |tag: &[u8; 4]| tables.iter().find(|table| table.tag == *tag);
    let names = find(b"name").filter(|names| names.data.len() >= NO_NAMES.len())?;
    let shared = tables.iter().any(|other| {
        other.record != names.record
            && other.data.start < names.data.end
            && names.data.start < other.data.end
    });
    if shared || names.data.start < directory_len(tables.len()) {
        return None;
    }
    let mut out = program.to_vec();
    let data = &mut out[names.data.clone()];
    data.fill(0);
    data[..NO_NAMES.len()].copy_from_slice(&NO_NAMES);
    let sum = checksum(data);
    out[names.record + 4..names.record + 8].copy_from_slice(&sum.to_be_bytes());
    if let Some(head) = find(b"head").filter(|head| head.data.len() >= 12) {
        let adjustment = head.data.start + 8..head.data.start + 12;
        out[adjustment.clone()].fill(0);
        let sum = 0xB1B0_AFBA_u32.wrapping_sub(checksum(&out));
        out[adjustment].copy_from_slice(&sum.to_be_bytes());
    }
    Some(out)
}

fn directory_len(tables: usize) -> usize {
    HEADER_LEN + RECORD_LEN * tables
}

fn tables(program: &[u8]) -> Option<Vec<Table>> {
    if !matches!(program.get(..4)?, [0, 1, 0, 0] | b"true" | b"OTTO") {
        return None;
    }
    let count = u16::from_be_bytes(*program.get(4..)?.first_chunk()?);
    (0..usize::from(count))
        .map(|index| table(program, directory_len(index)))
        .collect()
}

fn table(program: &[u8], record: usize) -> Option<Table> {
    let entry: &[u8; RECORD_LEN] = program.get(record..)?.first_chunk()?;
    let [tag, _, start, len] = *entry.as_chunks().0 else {
        return None;
    };
    let start = usize::try_from(u32::from_be_bytes(start)).ok()?;
    let end = start.checked_add(usize::try_from(u32::from_be_bytes(len)).ok()?)?;
    program.get(start..end)?;
    Some(Table {
        tag,
        record,
        data: start..end,
    })
}

/// The sum of the big-endian 32-bit words of `data`, with zeros after its
/// end.
fn checksum(data: &[u8]) -> u32 {
    data.chunks(4)
        .map(|chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            u32::from_be_bytes(word)
        })
        .fold(0, u32::wrapping_add)
}
