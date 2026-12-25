use super::*;

pub(crate) fn join_abbreviations(mut xs: Vec<Inline>, ends: &AbbreviationEnds) -> Vec<Inline> {
    let only_dot = ends.only_dot;
    let len = xs.len();
    let mut read = 0usize;
    let mut first_join: Option<usize> = None;
    while read < len {
        match &mut xs[read] {
            Inline::Emph(inner)
            | Inline::Strong(inner)
            | Inline::Strikeout(inner)
            | Inline::Superscript(inner)
            | Inline::Subscript(inner)
            | Inline::Quoted(_, inner) => {
                *inner = join_abbreviations(std::mem::take(inner), ends);
            }
            Inline::Str(s) => {
                let maybe = if only_dot {
                    s.as_bytes().last() == Some(&b'.')
                } else {
                    ends.may_end(s)
                };
                if maybe
                    && matches!(xs.get(read + 1), Some(Inline::Space))
                    && !matches!(xs.get(read + 2), Some(Inline::Cite(..) | Inline::Note(_)))
                {
                    let Some(Inline::Str(s)) = xs.get(read) else {
                        unreachable!()
                    };
                    if ends.contains(abbrev_tail(s)) {
                        first_join = Some(read);
                        break;
                    }
                }
            }
            _ => {}
        }
        read += 1;
    }
    let Some(start_join) = first_join else {
        return xs;
    };
    let mut write = start_join;
    read = start_join;
    while read < xs.len() {
        if read > start_join
            && let Some(
                Inline::Emph(inner)
                | Inline::Strong(inner)
                | Inline::Strikeout(inner)
                | Inline::Superscript(inner)
                | Inline::Subscript(inner)
                | Inline::Quoted(_, inner),
            ) = xs.get_mut(read)
        {
            *inner = join_abbreviations(std::mem::take(inner), ends);
        }
        let joins = if read == start_join {
            true
        } else {
            match xs.get(read) {
                Some(Inline::Str(s))
                    if (if only_dot {
                        s.as_bytes().last() == Some(&b'.')
                    } else {
                        ends.may_end(s)
                    }) && matches!(xs.get(read + 1), Some(Inline::Space))
                        && !matches!(
                            xs.get(read + 2),
                            Some(Inline::Cite(..) | Inline::Note(_))
                        ) =>
                {
                    ends.contains(abbrev_tail(s))
                }
                _ => false,
            }
        };
        let at = read;
        read += 1;
        if joins {
            loop {
                // The space goes, and the next word joins when it is a `Str`.
                read += 1;
                let next = match xs.get_mut(read) {
                    Some(Inline::Str(next)) => {
                        read += 1;
                        Some(std::mem::take(next))
                    }
                    _ => None,
                };
                if let Some(Inline::Str(s)) = xs.get_mut(at) {
                    s.push('\u{a0}');
                    if let Some(ref next) = next {
                        s.push_str(next);
                    }
                }
                let Some(next) = next else {
                    break;
                };
                let chain = (if only_dot {
                    next.as_bytes().last() == Some(&b'.')
                } else {
                    ends.may_end(&next)
                }) && matches!(xs.get(read), Some(Inline::Space))
                    && !matches!(xs.get(read + 1), Some(Inline::Cite(..) | Inline::Note(_)))
                    && ends.contains(abbrev_tail(&next));
                if !chain {
                    break;
                }
            }
        }
        if write != at {
            xs.swap(write, at);
        }
        write += 1;
    }
    xs.truncate(write);
    xs
}

#[inline]
fn abbrev_tail(s: &str) -> &str {
    if s.is_ascii() {
        let bytes = s.as_bytes();
        let mut start = bytes.len();
        while start > 0 {
            let b = bytes[start - 1];
            if b.is_ascii_alphanumeric() || b == b'.' {
                start -= 1;
            } else {
                break;
            }
        }
        s.get(start..).unwrap_or(s)
    } else {
        s.rsplit(|c: char| !c.is_alphanumeric() && c != '.')
            .next()
            .unwrap_or(s)
    }
}
