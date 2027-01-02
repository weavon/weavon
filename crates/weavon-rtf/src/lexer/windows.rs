use std::sync::LazyLock;

pub(super) const PAGE_COUNT: usize = 11;
pub(super) const MAC_IDX: usize = 0;
pub(super) const PC_IDX: usize = 1;
pub(super) const PCA_IDX: usize = 2;

/// The code pages in the LZMA format of `tools/gen_code_pages.py`, which writes the file.
const PACKED: &[u8] = include_bytes!("code_pages.bin");

static TABLES: LazyLock<Box<[[u16; 128]; PAGE_COUNT]>> = LazyLock::new(|| {
    let mut tables = Box::new([[0u16; 128]; PAGE_COUNT]);
    let Some(raw) = weavon_data::lzma_decompress_prefix(PACKED, PAGE_COUNT * 128 * 2) else {
        return tables;
    };
    if raw.len() != PAGE_COUNT * 128 * 2 {
        return tables;
    }
    for (page, dst) in tables.iter_mut().enumerate() {
        let base = page * 256;
        let mut acc = 0u16;
        for (i, slot) in dst.iter_mut().enumerate() {
            let v = u16::from_le_bytes([raw[base + 2 * i], raw[base + 2 * i + 1]]);
            *slot = if page <= PC_IDX {
                acc = acc.wrapping_add(v);
                acc
            } else {
                v
            };
        }
    }
    let pc = tables[PC_IDX];
    for (dst, base) in tables[PCA_IDX].iter_mut().zip(pc) {
        *dst = dst.wrapping_add(base);
    }
    for table in &mut tables[3..] {
        for (i, dst) in table.iter_mut().enumerate() {
            let base = if i < 32 {
                super::ANSI[i]
            } else {
                (128 + i) as u16
            };
            *dst = dst.wrapping_add(base);
        }
    }
    tables
});

pub(super) fn lookup(page: usize, index: usize) -> u16 {
    TABLES[page][index]
}
