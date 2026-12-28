//! PNG row filters for images and PDF streams.

/// Reverses the PNG filter of one row in place. Returns false for an unknown filter.
pub fn unfilter(filter: u8, current: &mut [u8], previous: Option<&[u8]>, step: usize) -> bool {
    let above = |index: usize| {
        previous
            .and_then(|row| row.get(index).copied())
            .unwrap_or(0)
    };
    match filter {
        0 => {}
        1 => {
            for index in step..current.len() {
                current[index] = current[index].wrapping_add(current[index - step]);
            }
        }
        2 => {
            if let Some(row) = previous {
                for (value, up) in current.iter_mut().zip(row) {
                    *value = value.wrapping_add(*up);
                }
            }
        }
        3 => {
            for index in 0..current.len() {
                let left = if index >= step {
                    current[index - step]
                } else {
                    0
                };
                let mean = (u16::from(left) + u16::from(above(index))) / 2;
                current[index] = current[index].wrapping_add(mean as u8);
            }
        }
        4 => {
            for index in 0..current.len() {
                let (left, corner) = if index >= step {
                    (current[index - step], above(index - step))
                } else {
                    (0, 0)
                };
                current[index] = current[index].wrapping_add(paeth(left, above(index), corner));
            }
        }
        _ => return false,
    }
    true
}

fn paeth(left: u8, above: u8, corner: u8) -> u8 {
    let estimate = i16::from(left) + i16::from(above) - i16::from(corner);
    let to_left = (estimate - i16::from(left)).abs();
    let to_above = (estimate - i16::from(above)).abs();
    let to_corner = (estimate - i16::from(corner)).abs();
    if to_left <= to_above && to_left <= to_corner {
        left
    } else if to_above <= to_corner {
        above
    } else {
        corner
    }
}

/// Appends a row and applies its filter. Unknown filters leave the raw bytes in the output.
pub fn append_row(out: &mut Vec<u8>, row: &[u8], width: usize, step: usize) -> bool {
    let Some((&kind, bytes)) = row.split_first() else {
        return false;
    };
    let start = out.len();
    out.extend_from_slice(bytes);
    let (before, current) = out.split_at_mut(start);
    let previous = start.checked_sub(width).and_then(|at| before.get(at..));
    unfilter(kind, current, previous, step)
}

/// Decodes complete rows of single-byte PDF cross-reference fields.
pub fn decode_rows(data: &[u8], width: usize) -> Option<Vec<u8>> {
    decode_pixel_rows(data, width, 1)
}

/// Decodes complete rows of `width` bytes. `step` is the number of bytes of one
/// pixel, and at least 1.
pub fn decode_pixel_rows(data: &[u8], width: usize, step: usize) -> Option<Vec<u8>> {
    let stride = width.checked_add(1)?;
    if !data.len().is_multiple_of(stride) {
        return None;
    }
    let mut out = Vec::with_capacity(data.len() - data.len() / stride);
    for row in data.chunks_exact(stride) {
        if !append_row(&mut out, row, width, step) {
            return None;
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paeth_selects_the_nearest_neighbor() {
        assert_eq!(paeth(10, 20, 15), 15);
    }

    #[test]
    fn rows_use_the_previous_pixel_and_the_previous_line() {
        let mut out = vec![12, 6, 3, 4];
        assert!(append_row(&mut out, &[3, 2, 3, 1, 1], 4, 2));
        assert_eq!(out, [12, 6, 3, 4, 8, 6, 6, 6]);
        assert!(!append_row(&mut out, &[5, 8, 9], 4, 2));
        assert!(out.ends_with(&[8, 9]));
        assert_eq!(decode_rows(&[5, 8, 9], 2), None);
        assert_eq!(decode_rows(&[0, 8], 2), None);
        assert_eq!(
            decode_rows(&[0, 8, 9, 2, 1, 255], 2),
            Some(vec![8, 9, 9, 8])
        );
        assert_eq!(
            decode_pixel_rows(&[1, 8, 9, 1, 1], 4, 2),
            Some(vec![8, 9, 9, 10])
        );
        assert_eq!(
            decode_pixel_rows(&[1, 8, 9], 2, usize::MAX),
            Some(vec![8, 9])
        );
    }
}
