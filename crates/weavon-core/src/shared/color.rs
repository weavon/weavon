//! Packed CSS Color Module Level 4 / SVG named color table stored in `names.zlib`.

use super::name_lists::css_colors;

/// Resolves a lowercase CSS/SVG named color to its sRGB byte triple.
#[inline(never)]
pub fn lookup(name: &str) -> Option<[u8; 3]> {
    let table = css_colors();
    let target = name.as_bytes();
    let mut i = 0;
    while let Some(&len_b) = table.get(i) {
        let start = i + 1;
        let end = start + usize::from(len_b);
        if table.get(start..end) == Some(target)
            && let Some(&[r, g, b]) = table.get(end..end + 3)
        {
            return Some([r, g, b]);
        }
        i = end + 3;
    }
    None
}

/// Resolves an ASCII case-insensitive CSS/SVG named color to its sRGB byte triple.
#[inline(never)]
pub fn lookup_ignore_ascii_case(name: &str) -> Option<[u8; 3]> {
    let table = css_colors();
    let target = name.as_bytes();
    let mut i = 0;
    while let Some(&len_b) = table.get(i) {
        let start = i + 1;
        let end = start + usize::from(len_b);
        if table
            .get(start..end)
            .is_some_and(|entry| entry.eq_ignore_ascii_case(target))
            && let Some(&[r, g, b]) = table.get(end..end + 3)
        {
            return Some([r, g, b]);
        }
        i = end + 3;
    }
    None
}

/// Returns the alphabetical index of a lowercase CSS/SVG named color.
#[inline(never)]
pub fn index_of(name: &str) -> Option<usize> {
    let table = css_colors();
    let target = name.as_bytes();
    let mut i = 0;
    let mut index = 0;
    while let Some(&len_b) = table.get(i) {
        let start = i + 1;
        let end = start + usize::from(len_b);
        if table.get(start..end) == Some(target) {
            return Some(index);
        }
        i = end + 3;
        index += 1;
    }
    None
}

/// Returns the CSS/SVG color name at `index` in alphabetical order.
#[inline(never)]
pub fn name_at(index: usize) -> Option<&'static str> {
    let table = css_colors();
    let mut i = 0;
    let mut current = 0;
    while let Some(&len_b) = table.get(i) {
        let start = i + 1;
        let end = start + usize::from(len_b);
        if current == index {
            return table
                .get(start..end)
                .and_then(|bytes| std::str::from_utf8(bytes).ok());
        }
        i = end + 3;
        current += 1;
    }
    None
}

/// Iterates over all `(name, [r, g, b])` entries in alphabetical order.
pub fn iter() -> impl Iterator<Item = (&'static str, [u8; 3])> {
    let table = css_colors();
    let mut i = 0;
    std::iter::from_fn(move || {
        let len_b = *table.get(i)?;
        let start = i + 1;
        let end = start + usize::from(len_b);
        let name = std::str::from_utf8(table.get(start..end)?).ok()?;
        let &[r, g, b] = table.get(end..end + 3)? else {
            return None;
        };
        i = end + 3;
        Some((name, [r, g, b]))
    })
}
