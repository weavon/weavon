use crate::lexer::{Kind, tokens};
use crate::position::{Axis, CellPos};

/// Translate the relative references of a shared formula to a member cell.
/// An off-sheet reference becomes `#REF!`. A malformed formula returns `None`.
pub fn shift_formula(source: &str, base: CellPos, dest: CellPos) -> Option<String> {
    let mut result = String::with_capacity(source.len());
    let mut last = 0;
    for token in tokens(source).ok()? {
        if !matches!(token.kind, Kind::Area(..)) {
            continue;
        }
        result.push_str(source.get(last..token.start)?);
        let reference = source.get(token.start..token.end)?;
        for (i, raw) in reference.split(':').enumerate() {
            if i > 0 {
                result.push(':');
            }
            let (row, col) = match Axis::parse(raw)? {
                Axis::Cell(pos) => (Some(pos.row()), Some(pos.column())),
                Axis::Row(n) => (Some(n), None),
                Axis::Column(n) => (None, Some(n)),
            };
            let fixed_col = col.is_some() && raw.starts_with('$');
            let fixed_row = row.is_some()
                && if col.is_some() {
                    raw.trim_start_matches('$').contains('$')
                } else {
                    raw.starts_with('$')
                };
            let shift = |n: Option<u32>, fixed: bool, from: u32, to: u32| match n {
                Some(n) if !fixed => n.checked_add(to)?.checked_sub(from),
                n => Some(n.unwrap_or_default()),
            };
            let shifted = || {
                CellPos::new(
                    shift(row, fixed_row, base.row(), dest.row())?,
                    shift(col, fixed_col, base.column(), dest.column())?,
                )
            };
            let Some(cell) = shifted() else {
                result.push_str("#REF!");
                continue;
            };
            let name = cell.to_string();
            let n = name.find(|c: char| c.is_ascii_digit())?;
            let (letters, digits) = name.split_at(n);
            if col.is_some() {
                if fixed_col {
                    result.push('$');
                }
                result.push_str(letters);
            }
            if row.is_some() {
                if fixed_row {
                    result.push('$');
                }
                result.push_str(digits);
            }
        }
        last = token.end;
    }
    result.push_str(source.get(last..)?);
    Some(result)
}

#[test]
fn shifts_only_references_including_absolute_axes_and_whole_ranges() {
    let shift = |s| shift_formula(s, "B2".parse().unwrap(), "C4".parse().unwrap()).unwrap();
    assert_eq!(
        shift(r#"SUM('Q 1'!A2:$C$3,A:A,$1:4,A$1,$A2,LOG10(3),"B3")"#),
        r#"SUM('Q 1'!B4:$C$3,B:B,$1:6,B$1,$A4,LOG10(3),"B3")"#
    );
    assert_eq!(shift("XFD1"), "#REF!");
}
