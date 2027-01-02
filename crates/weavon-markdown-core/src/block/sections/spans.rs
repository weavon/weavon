/// The place of a section in the text. The lines count from 1.
pub(in crate::block) struct Span {
    pub(super) number: usize,
    pub(super) start: usize,
    pub(super) end: usize,
    pub(super) line: u32,
    pub(in crate::block) next_line: u32,
}

pub(super) struct Spans<'t> {
    pub(super) text: &'t str,
    /// The least and the most bytes of a section. A longer section ends the
    /// iterator.
    pub(super) size: usize,
    pub(super) most: usize,
    pub(super) next: Span,
}

impl Iterator for Spans<'_> {
    type Item = Span;

    /// A section ends before a line that starts with `#`. A long section with
    /// no such line ends before a line that starts with an ASCII letter.
    #[cfg_attr(weavon_dist, optimize(speed))]
    fn next(&mut self) -> Option<Span> {
        let Span { start, line, .. } = self.next;
        let (mut at, mut n) = (start, line);
        let mut line_before = "";
        let mut letter = None;
        let mut fence = None;
        let cut = loop {
            let rest = self.text.get(at..)?;
            let Some(&first) = rest.as_bytes().first() else {
                break (at, n);
            };
            let size = at - start;
            if size > self.most {
                return None;
            }
            if size >= self.size
                && (first == b'#' || first.is_ascii_alphabetic())
                && (fence.is_none() || size >= 4 * self.size)
                && line_before
                    .bytes()
                    .all(|b| matches!(b, b' ' | b'\t' | b'\n'))
            {
                if first == b'#' {
                    break (at, n);
                }
                letter = letter.or(Some((at, n)));
            }
            if size >= 2 * self.size
                && let Some(cut) = letter
            {
                break cut;
            }
            let len = rest.find('\n').map_or(rest.len(), |k| k + 1);
            line_before = rest.get(..len)?;
            if matches!(first, b'`' | b'~') {
                let info = line_before.trim_start_matches(char::from(first));
                let marks = len - info.len() >= 3 && !info.contains(char::from(first));
                if marks && fence.is_none_or(|open| open == first) {
                    fence = fence.is_none().then_some(first);
                }
            }
            at += len;
            n = n.saturating_add(1);
        };
        let number = self.next.number;
        self.next = Span {
            number: number + 1,
            start: cut.0,
            end: cut.0,
            line: cut.1,
            next_line: cut.1,
        };
        (cut.0 > start).then_some(Span {
            number,
            start,
            end: cut.0,
            line,
            next_line: cut.1,
        })
    }
}
