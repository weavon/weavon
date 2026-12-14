//! The shared preprocessing of a Mermaid source.

/// The header and the body of a Mermaid source, with the front matter and the
/// comment lines removed.
pub(crate) struct MermaidSource<'a> {
    /// The 1-based line number of the header.
    pub(crate) header_line: usize,
    /// The first line with content, trimmed.
    pub(crate) header: &'a str,
    /// The trimmed lines after the header.
    pub(crate) body: Vec<(usize, &'a str)>,
}

impl<'a> MermaidSource<'a> {
    /// Splits `source`. A leading `---` block is front matter, and a line that
    /// starts with `%%` is a comment or a directive.
    pub(crate) fn parse(source: &'a str) -> crate::StrResult<MermaidSource<'a>> {
        let mut lines: Vec<(usize, &str)> = Vec::new();
        let mut in_front_matter = false;
        for (index, line) in source.lines().enumerate() {
            let trimmed = line.trim();
            if index == 0 && trimmed == "---" {
                in_front_matter = true;
                continue;
            }
            if in_front_matter {
                in_front_matter = trimmed != "---";
                continue;
            }
            if trimmed.is_empty() || trimmed.starts_with("%%") {
                continue;
            }
            lines.push((index + 1, trimmed));
        }
        let Some((&(header_line, header), body)) = lines.split_first() else {
            return Err("the Mermaid diagram is empty".into());
        };
        Ok(MermaidSource {
            header_line,
            header,
            body: body.to_vec(),
        })
    }
}

/// The part of `line` before its first `%%`.
pub(crate) fn strip_comment(line: &str) -> &str {
    line.split_once("%%").map_or(line, |(before, _)| before)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_skips_front_matter_and_comments() {
        let source = "---\nlayout: elk\n---\n%% a comment\nflowchart LR\n  a --> b\n";
        let parsed = MermaidSource::parse(source).unwrap();
        assert_eq!(parsed.header_line, 5);
        assert_eq!(parsed.header, "flowchart LR");
        assert_eq!(parsed.body, vec![(6, "a --> b")]);
    }

    #[test]
    fn parse_rejects_an_empty_source() {
        assert!(MermaidSource::parse("%% only a comment\n").is_err());
    }

    #[test]
    fn strip_comment_keeps_the_part_before_the_first_marker() {
        assert_eq!(strip_comment("a --> b %% note"), "a --> b ");
        assert_eq!(strip_comment("a --> b"), "a --> b");
    }
}
