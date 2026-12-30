use super::*;

const UTF8_CHECKPOINT_SHIFT: u32 = 12;
const UTF8_CHECKPOINT_STRIDE: usize = 1 << UTF8_CHECKPOINT_SHIFT;

#[cfg(test)]
thread_local! {
    static BYTES_COUNTED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[inline(never)]
fn count_utf8_chars(bytes: &[u8]) -> usize {
    const HI: u64 = 0x8080_8080_8080_8080;
    #[cfg(test)]
    BYTES_COUNTED.set(BYTES_COUNTED.get() + bytes.len());
    let (chunks, remainder) = bytes.as_chunks::<8>();
    let mut cont = 0usize;
    for chunk in chunks {
        let w = u64::from_ne_bytes(*chunk);
        cont += (w & (!w << 1) & HI).count_ones() as usize;
    }
    for &b in remainder {
        cont += usize::from((b & 0xC0) == 0x80);
    }
    bytes.len() - cont
}

#[cold]
#[inline(never)]
pub(super) fn count_utf8_chars_checked(bytes: &[u8], context: &Context) -> u32 {
    let mut total = 0usize;
    for (ci, chunk) in bytes.chunks(BYTES_PER_DEADLINE_CHECK).enumerate() {
        if ci > 0 && context.check_deadline().is_err() {
            break;
        }
        total = total.saturating_add(count_utf8_chars(chunk));
    }
    u32::try_from(total).unwrap_or(u32::MAX)
}

pub(crate) fn count_newlines_checked(bytes: &[u8], context: &Context) -> Option<usize> {
    let mut count = 0usize;
    for (ci, chunk) in bytes.chunks(BYTES_PER_DEADLINE_CHECK).enumerate() {
        if ci > 0 && context.check_deadline().is_err() {
            return None;
        }
        count += chunk.iter().filter(|&&b| b == b'\n').count();
    }
    Some(count)
}

pub(crate) fn has_more_than_n_newlines_checked(
    bytes: &[u8],
    limit: usize,
    context: &Context,
) -> Option<bool> {
    let mut count = 0usize;
    for (ci, chunk) in bytes.chunks(BYTES_PER_DEADLINE_CHECK).enumerate() {
        if ci > 0 && context.check_deadline().is_err() {
            return None;
        }
        for &b in chunk {
            if b == b'\n' {
                count += 1;
                if count > limit {
                    return Some(true);
                }
            }
        }
    }
    Some(false)
}

#[cold]
#[inline(never)]
fn build_utf8_checkpoints(bytes: &[u8], context: &Context) -> Option<Vec<usize>> {
    let mut checkpoints = Vec::with_capacity(bytes.len() / UTF8_CHECKPOINT_STRIDE + 1);
    let mut total = 0usize;
    checkpoints.push(0);
    for (idx, chunk) in bytes.chunks(UTF8_CHECKPOINT_STRIDE).enumerate() {
        if idx > 0 && idx & 3 == 0 && context.check_deadline().is_err() {
            return None;
        }
        total = total.saturating_add(count_utf8_chars(chunk));
        if chunk.len() == UTF8_CHECKPOINT_STRIDE {
            checkpoints.push(total);
        }
    }
    Some(checkpoints)
}

#[inline(never)]
fn utf8_prefix_chars(checkpoints: &[usize], bytes: &[u8], offset: usize) -> usize {
    let block = offset >> UTF8_CHECKPOINT_SHIFT;
    let block_start = block << UTF8_CHECKPOINT_SHIFT;
    checkpoints.get(block).copied().unwrap_or(0) + count_utf8_chars(&bytes[block_start..offset])
}

#[inline]
pub fn advance_line_cursor(
    input: &str,
    cursor: &mut (usize, u32, usize, u32),
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    utf8_checkpoints: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    offset: usize,
    context: &Context,
) -> (u32, u32) {
    let (cur_off, line, line_start, col) = cursor;
    let clamped = offset.min(input.len());
    if clamped >= *cur_off && clamped - *cur_off <= 16_384 {
        const MASK7F: u64 = 0x7F7F_7F7F_7F7F_7F7F;
        const HI: u64 = 0x8080_8080_8080_8080;
        const NL: u64 = 0x0A0A_0A0A_0A0A_0A0A;
        let slice = &input.as_bytes()[*cur_off..clamped];
        let mut nl_count = 0u32;
        let mut last_nl = 0usize;
        let mut has_nl = false;
        let mut non_ascii = 0u64;
        let (chunks, remainder) = slice.as_chunks::<8>();
        let mut base = 0usize;
        for chunk in chunks {
            let word = u64::from_ne_bytes(*chunk);
            non_ascii |= word & HI;
            let x = word ^ NL;
            let mask = !(((x & MASK7F) + MASK7F) | x) & HI;
            if mask != 0 {
                nl_count = nl_count.saturating_add(mask.count_ones());
                #[cfg(target_endian = "little")]
                let last_in_word = 7 - (mask.leading_zeros() as usize >> 3);
                #[cfg(target_endian = "big")]
                let last_in_word = 7 - (mask.trailing_zeros() as usize >> 3);
                last_nl = base + last_in_word;
                has_nl = true;
            }
            base += 8;
        }
        for (j, &b) in remainder.iter().enumerate() {
            non_ascii |= u64::from(b & 0x80);
            if b == b'\n' {
                nl_count = nl_count.saturating_add(1);
                last_nl = base + j;
                has_nl = true;
            }
        }
        if has_nl {
            *line = line.saturating_add(nl_count);
            *line_start = *cur_off + last_nl + 1;
            let tail = &input.as_bytes()[*line_start..clamped];
            let c = if non_ascii == 0 {
                tail.len()
            } else {
                count_utf8_chars(tail)
            };
            *col = u32::try_from(c).unwrap_or(u32::MAX);
        } else {
            let delta = if non_ascii == 0 {
                slice.len()
            } else {
                count_utf8_chars(slice)
            };
            *col = col.saturating_add(u32::try_from(delta).unwrap_or(u32::MAX));
        }
        *cur_off = clamped;
        return (*line, col.saturating_add(1));
    }
    if clamped < *cur_off
        && clamped >= *line_start
        && *cur_off - clamped <= 16_384
        && *col < u32::MAX
    {
        let delta = count_utf8_chars(&input.as_bytes()[clamped..*cur_off]);
        *col = col.saturating_sub(u32::try_from(delta).unwrap_or(u32::MAX));
        *cur_off = clamped;
        return (*line, col.saturating_add(1));
    }
    offset_line_column_slow(
        input,
        cursor,
        line_offsets,
        utf8_checkpoints,
        last_line_idx,
        clamped,
        context,
    )
}

#[cold]
#[inline(never)]
pub(super) fn line_starts(input: &str, context: &Context) -> (Vec<usize>, bool) {
    let mut starts = vec![0];
    let bytes = input.as_bytes();
    let mut base = 0usize;
    while base < bytes.len() {
        if base > 0 && context.check_deadline().is_err() {
            return (starts, false);
        }
        let end = bytes.len().min(base + BYTES_PER_DEADLINE_CHECK);
        for (rel, &b) in bytes[base..end].iter().enumerate() {
            if b == b'\n' {
                if starts.len() & (DEADLINE_STEPS - 1) == 0 && context.check_deadline().is_err() {
                    return (starts, false);
                }
                starts.push(base + rel + 1);
            }
        }
        base = end;
    }
    (starts, true)
}

#[cold]
#[inline(never)]
fn offset_line_column_slow(
    input: &str,
    cursor: &mut (usize, u32, usize, u32),
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    utf8_checkpoints: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    clamped: usize,
    context: &Context,
) -> (u32, u32) {
    let (cur_off, line, line_start, col) = cursor;
    let offsets = if let Some(cached) = line_offsets.get() {
        cached
    } else {
        let (built, ok) = line_starts(input, context);
        if !ok {
            return (*line, 1);
        }
        line_offsets.get_or_init(|| built)
    };
    let cached = last_line_idx.get();
    let line_idx = if let Some(&start) = offsets.get(cached)
        && clamped >= start
    {
        if offsets.get(cached + 1).is_none_or(|&next| clamped < next) {
            cached
        } else if offsets.get(cached + 2).is_none_or(|&next2| clamped < next2) {
            cached + 1
        } else {
            offsets
                .partition_point(|&start| start <= clamped)
                .saturating_sub(1)
        }
    } else {
        offsets
            .partition_point(|&start| start <= clamped)
            .saturating_sub(1)
    };
    last_line_idx.set(line_idx);
    let new_line_start = offsets.get(line_idx).copied().unwrap_or(0);
    let bytes = input.as_bytes();
    if new_line_start == *line_start && clamped >= *cur_off && clamped - *cur_off <= 65_536 {
        let delta = count_utf8_chars_checked(&bytes[*cur_off..clamped], context);
        *col = col.saturating_add(delta);
    } else if new_line_start == *line_start
        && clamped < *cur_off
        && *col < u32::MAX
        && *cur_off - clamped <= clamped - new_line_start
        && *cur_off - clamped <= 65_536
    {
        let delta = count_utf8_chars_checked(&bytes[clamped..*cur_off], context);
        *col = col.saturating_sub(delta);
    } else if clamped - new_line_start <= 16_384 {
        *col = count_utf8_chars_checked(&bytes[new_line_start..clamped], context);
    } else if let Some(checkpoints) = utf8_checkpoints.get().or_else(|| {
        let built = build_utf8_checkpoints(bytes, context)?;
        Some(utf8_checkpoints.get_or_init(|| built))
    }) {
        let c = utf8_prefix_chars(checkpoints, bytes, clamped).saturating_sub(utf8_prefix_chars(
            checkpoints,
            bytes,
            new_line_start,
        ));
        *col = u32::try_from(c).unwrap_or(u32::MAX);
    } else {
        *col = count_utf8_chars_checked(&bytes[new_line_start..clamped], context);
    }
    *line_start = new_line_start;
    *line = u32::try_from(line_idx + 1).unwrap_or(u32::MAX);
    *cur_off = clamped;
    (*line, col.saturating_add(1))
}

#[inline]
pub fn offset_line_column_in(
    input: &str,
    line_cursor: &std::cell::Cell<(usize, u32, usize, u32)>,
    line_offsets: &std::cell::OnceCell<Vec<usize>>,
    utf8_checkpoints: &std::cell::OnceCell<Vec<usize>>,
    last_line_idx: &std::cell::Cell<usize>,
    offset: usize,
    context: &Context,
) -> (u32, u32) {
    let mut cursor = line_cursor.get();
    let res = advance_line_cursor(
        input,
        &mut cursor,
        line_offsets,
        utf8_checkpoints,
        last_line_idx,
        offset,
        context,
    );
    line_cursor.set(cursor);
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, OnceCell};

    #[test]
    fn jumps_on_a_long_non_ascii_line_are_exact_and_count_few_bytes() {
        let unit = "é日本語😀";
        let unit_bytes = unit.len();
        let unit_chars = unit.chars().count();
        let reps = 30_000;
        let input = unit.repeat(reps);
        assert!(input.len() > 300_000);

        let line_cursor = Cell::new((0usize, 1u32, 0usize, 0u32));
        let line_offsets = OnceCell::new();
        let utf8_checkpoints = OnceCell::new();
        let last_line_idx = Cell::new(0usize);
        let context = Context::pure();

        BYTES_COUNTED.set(0);
        let mut jumps = 0;
        for i in (1..=4_000).rev() {
            let hi = (reps - 1 - (i % 50)) * unit_bytes;
            let lo = hi - 3 * unit_bytes;
            let (l1, c1) = offset_line_column_in(
                &input,
                &line_cursor,
                &line_offsets,
                &utf8_checkpoints,
                &last_line_idx,
                hi,
                &context,
            );
            assert_eq!((l1, c1), (1, ((hi / unit_bytes) * unit_chars + 1) as u32));
            let (l2, c2) = offset_line_column_in(
                &input,
                &line_cursor,
                &line_offsets,
                &utf8_checkpoints,
                &last_line_idx,
                lo,
                &context,
            );
            assert_eq!((l2, c2), (1, ((lo / unit_bytes) * unit_chars + 1) as u32));
            jumps += 2;
            if i % 4 == 0 {
                let far = (i % 30) * unit_bytes;
                let (l3, c3) = offset_line_column_in(
                    &input,
                    &line_cursor,
                    &line_offsets,
                    &utf8_checkpoints,
                    &last_line_idx,
                    far,
                    &context,
                );
                assert_eq!((l3, c3), (1, ((far / unit_bytes) * unit_chars + 1) as u32));
                jumps += 1;
            }
        }
        let counted = BYTES_COUNTED.get();
        assert!(
            counted <= input.len() + jumps * 2 * UTF8_CHECKPOINT_STRIDE,
            "{counted} bytes counted for {jumps} jumps"
        );
    }
}
