const POSITION_STEP: usize = 256;

#[derive(Clone, Copy)]
struct Position {
    offset: usize,
    line: usize,
    column: usize,
    quoted: bool,
}

pub(crate) struct Positions<'a> {
    source: &'a str,
    checkpoints: Vec<Position>,
    exact: bool,
}

impl<'a> Positions<'a> {
    pub(crate) fn new(
        source: &'a str,
        lines: impl IntoIterator<Item = (usize, usize, bool)>,
        exact: bool,
    ) -> Self {
        let mut iter = lines.into_iter();
        let checkpoints = Self::checkpoints(source, &mut iter);
        Self {
            source,
            checkpoints,
            exact,
        }
    }

    #[inline(never)]
    fn checkpoints(
        source: &str,
        lines: &mut dyn Iterator<Item = (usize, usize, bool)>,
    ) -> Vec<Position> {
        let mut checkpoints = Vec::new();
        let mut offset = 0;
        for (text, (line, column, quoted)) in source.split('\n').zip(lines) {
            checkpoints.push(Position {
                offset,
                line,
                column,
                quoted,
            });
            let mut next = POSITION_STEP;
            for (index, (byte, _)) in text.char_indices().enumerate() {
                if byte >= next {
                    checkpoints.push(Position {
                        offset: offset + byte,
                        line,
                        column: column + index,
                        quoted,
                    });
                    next = byte + POSITION_STEP;
                }
            }
            offset += text.len() + 1;
        }
        checkpoints
    }

    pub(super) fn range(&self, start: usize, end: usize) -> Option<String> {
        let (start_line, start_column) = self.coordinate(start, false)?;
        let (line, column) = self.coordinate(end.checked_sub(1)?, true)?;
        Some(weavon_data::concat_slices(&[
            &weavon_data::usize_str(start_line),
            ":",
            &weavon_data::usize_str(start_column),
            "-",
            &weavon_data::usize_str(line),
            ":",
            &weavon_data::usize_str(column),
        ]))
    }

    fn coordinate(&self, offset: usize, end: bool) -> Option<(usize, usize)> {
        let byte = *self.source.as_bytes().get(offset)?;
        let next = self
            .checkpoints
            .partition_point(|point| point.offset <= offset);
        if end && byte == b'\n' && !self.exact {
            let point = self.checkpoints.get(next)?;
            return Some((
                point.line,
                if point.quoted {
                    point.column.saturating_sub(1)
                } else {
                    0
                },
            ));
        }
        let point = self.checkpoints.get(next.checked_sub(1)?)?;
        // Count UTF-8 leading bytes to include the character at the end offset.
        let width = self
            .source
            .as_bytes()
            .get(point.offset..=offset)
            .unwrap_or_default()
            .iter()
            .filter(|&&b| b & 0xc0 != 0x80)
            .count();
        Some((point.line, point.column + width - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::Positions;

    #[test]
    fn source_positions_use_sparse_checkpoints() {
        let source = format!("{}\n{}", "é".repeat(4096), "a".repeat(2048));
        let positions = Positions::new(&source, [(1, 1, false), (2, 3, false)], false);
        assert!(positions.checkpoints.len() <= 41);
        assert_eq!(
            positions.range(8188, 8192).as_deref(),
            Some("1:4095-1:4096")
        );
        assert_eq!(positions.range(8192, 8193).as_deref(), Some("1:4097-2:0"));
        assert_eq!(positions.range(8193, 8194).as_deref(), Some("2:3-2:3"));
    }
}
