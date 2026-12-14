use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TagKind {
    Variable,
    Open { inverted: bool },
    Close,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Tag {
    pub(super) kind: TagKind,
    pub(super) name: String,
    /// The position of the paragraph among the paragraphs of the part.
    pub(super) paragraph: usize,
    /// The range of the tag in the own text of its paragraph.
    pub(super) text: Range<usize>,
    pub(super) segment: usize,
    pub(super) section: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(super) struct Tokens {
    pub(super) tags: Vec<Tag>,
    pub(super) invalid: Vec<(usize, String)>,
}

const MAX_SHOWN_CHARS: usize = 40;

pub(super) fn tokenize(text: &str, segments: &[Range<usize>]) -> Tokens {
    let mut tokens = Tokens::default();
    for (segment, range) in segments.iter().enumerate() {
        let mut at = range.start;
        while let Some(start) = find(text, "{{", at..range.end) {
            let Some(close) = find(text, "}}", start + 2..range.end) else {
                let rest = text.get(start..range.end).unwrap_or_default();
                let shown = rest
                    .char_indices()
                    .nth(MAX_SHOWN_CHARS)
                    .map_or(rest.len(), |(at, _)| at);
                tokens
                    .invalid
                    .push((start, rest.get(..shown).unwrap_or_default().to_owned()));
                break;
            };
            let end = close + 2;
            let whole = text.get(start..end).unwrap_or_default();
            match text.get(start + 2..close).and_then(parse) {
                Some((kind, name)) => tokens.tags.push(Tag {
                    kind,
                    name: name.to_owned(),
                    paragraph: 0,
                    text: start..end,
                    segment,
                    section: None,
                }),
                None => tokens.invalid.push((start, whole.to_owned())),
            }
            at = end;
        }
    }
    tokens
}

fn find(text: &str, needle: &str, range: Range<usize>) -> Option<usize> {
    text.get(range.clone())?
        .find(needle)
        .map(|at| range.start + at)
}

fn parse(inside: &str) -> Option<(TagKind, &str)> {
    let inside = inside.trim();
    let (kind, name) = match inside.as_bytes().first()? {
        b'#' => (TagKind::Open { inverted: false }, inside.get(1..)?),
        b'^' => (TagKind::Open { inverted: true }, inside.get(1..)?),
        b'/' => (TagKind::Close, inside.get(1..)?),
        _ => (TagKind::Variable, inside),
    };
    let valid = name.split('.').all(|segment| {
        !segment.is_empty()
            && segment
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
    });
    valid.then_some((kind, name))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(text: &str) -> Tokens {
        tokenize(text, std::slice::from_ref(&(0..text.len())))
    }

    fn kinds(text: &str) -> Vec<(TagKind, &str, Range<usize>)> {
        whole(text)
            .tags
            .iter()
            .map(|tag| {
                let name = text.get(tag.text.clone()).unwrap_or_default();
                (tag.kind, name, tag.text.clone())
            })
            .collect()
    }

    #[test]
    fn each_sigil_gives_its_kind_and_spaces_inside_are_trimmed() {
        assert_eq!(
            kinds("A{{ client.name }}{{#items}}{{^none}}{{/items}}"),
            vec![
                (TagKind::Variable, "{{ client.name }}", 1..18),
                (TagKind::Open { inverted: false }, "{{#items}}", 18..28),
                (TagKind::Open { inverted: true }, "{{^none}}", 28..37),
                (TagKind::Close, "{{/items}}", 37..47),
            ]
        );
    }

    #[test]
    fn a_bad_name_and_an_unterminated_tag_are_invalid() {
        let text = "{{a b}} {{x-1.y_2}} {{}} {{a..b}} {{{c}} {{open";
        let tokens = whole(text);
        let names: Vec<_> = tokens.tags.iter().map(|tag| tag.name.as_str()).collect();
        assert_eq!(names, vec!["x-1.y_2"]);
        let invalid: Vec<_> = tokens.invalid.iter().map(|(_, tag)| tag.as_str()).collect();
        assert_eq!(
            invalid,
            vec!["{{a b}}", "{{}}", "{{a..b}}", "{{{c}}", "{{open"]
        );
    }

    #[test]
    fn a_tag_cannot_cross_a_segment_end() {
        let text = "{{a\nb}}";
        let tokens = tokenize(text, &[0..3, 4..7]);
        assert!(tokens.tags.is_empty());
        assert_eq!(tokens.invalid, vec![(0, "{{a".to_owned())]);
    }
}
