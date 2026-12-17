//! The shared preprocessing of a Mermaid source.

use super::config::{self, MermaidConfig};

const MAX_DIRECTIVES: usize = 64;

/// The accessible title and description of a Mermaid source.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct Accessibility {
    pub(crate) title: Option<String>,
    pub(crate) description: Option<String>,
}

impl Accessibility {
    /// Whether it holds neither a title nor a description.
    pub(crate) fn is_empty(&self) -> bool {
        self.title.is_none() && self.description.is_none()
    }
}

/// The header and the body of a Mermaid source, with the front matter and the
/// comment lines removed.
pub(crate) struct MermaidSource<'a> {
    /// The 1-based line number of the header.
    pub(crate) header_line: usize,
    /// The first line with content, trimmed.
    pub(crate) header: &'a str,
    /// The trimmed lines after the header.
    pub(crate) body: Vec<(usize, &'a str)>,
    /// The `config:` of the front matter, then each `init` directive.
    pub(crate) config: MermaidConfig,
    /// The accessible title and description.
    pub(crate) accessibility: Accessibility,
}

impl<'a> MermaidSource<'a> {
    /// Splits `source`. A leading `---` block is front matter, and a line that
    /// starts with `%%` is a comment or a directive.
    pub(crate) fn parse(source: &'a str) -> crate::StrResult<MermaidSource<'a>> {
        let mut lines: Vec<(usize, &str)> = Vec::new();
        let mut front_matter: Vec<(usize, &str)> = Vec::new();
        let mut in_front_matter = false;
        let mut directives: Vec<&str> = Vec::new();
        let mut accessibility = Accessibility::default();
        let mut in_descr = false;
        for (index, line) in source.lines().enumerate() {
            let trimmed = line.trim();
            if in_descr {
                if let Some(before) = trimmed.strip_suffix('}') {
                    append_description(&mut accessibility, before);
                    in_descr = false;
                } else {
                    append_description(&mut accessibility, trimmed);
                }
                continue;
            }
            if index == 0 && trimmed == "---" {
                in_front_matter = true;
                continue;
            }
            if in_front_matter {
                if trimmed == "---" {
                    in_front_matter = false;
                } else {
                    front_matter.push((index + 1, line));
                }
                continue;
            }
            if trimmed.is_empty() {
                continue;
            }
            if let Some(rest) = trimmed.strip_prefix("%%") {
                if let Some(payload) = init_directive(rest) {
                    directives.push(payload);
                }
                continue;
            }
            if let Some(text) = trimmed.strip_prefix("accTitle:") {
                accessibility.title = Some(text.trim().to_owned());
                continue;
            }
            if let Some(text) = trimmed.strip_prefix("accDescr:") {
                accessibility.description = Some(text.trim().to_owned());
                continue;
            }
            if let Some(text) = trimmed.strip_prefix("accDescr {") {
                in_descr = !text.contains('}');
                append_description(&mut accessibility, text.trim_end_matches('}'));
                continue;
            }
            lines.push((index + 1, trimmed));
        }
        let Some((&(header_line, header), body)) = lines.split_first() else {
            return Err("the Mermaid diagram is empty".into());
        };
        let mut config = config::parse_front_matter(&front_matter)?;
        for directive in directives.into_iter().take(MAX_DIRECTIVES) {
            config.add_init(directive);
        }
        Ok(MermaidSource {
            header_line,
            header,
            body: body.to_vec(),
            config,
            accessibility,
        })
    }
}

/// The payload of an `%%{init: ...}%%` directive.
fn init_directive(rest: &str) -> Option<&str> {
    let inner = rest.strip_prefix('{')?.strip_suffix("}%%")?;
    let colon = inner.trim().strip_prefix("init")?.trim_start();
    Some(colon.strip_prefix(':')?.trim())
}

/// Adds one line of the block form of `accDescr` to the description.
fn append_description(accessibility: &mut Accessibility, line: &str) {
    let line = line.trim();
    if line.is_empty() {
        return;
    }
    let description = accessibility.description.get_or_insert_with(String::new);
    if !description.is_empty() {
        description.push(' ');
    }
    description.push_str(line);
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
    fn parse_reads_the_config_and_the_init_directives() {
        let source = "---\nconfig:\n  sequence:\n    mirrorActors: false\n---\n\
                      %%{init: {\"sequence\": {\"mirrorActors\": true}}}%%\n\
                      sequenceDiagram\n  A->>B: hi\n";
        let parsed = MermaidSource::parse(source).unwrap();
        assert_eq!(parsed.config.boolean("sequence.mirrorActors"), Some(true));
        assert_eq!(parsed.body, vec![(8, "A->>B: hi")]);
    }

    #[test]
    fn parse_ignores_a_broken_init_and_rejects_a_broken_front_matter() {
        let source = "%%{init: {\"theme\": }}%%\nflowchart TD\n  a --> b\n";
        assert!(MermaidSource::parse(source).is_ok());
        let source = "---\nno colon\n---\nflowchart TD\n  a --> b\n";
        assert!(MermaidSource::parse(source).is_err());
    }

    #[test]
    fn parse_collects_the_accessibility_text() {
        let source = "flowchart LR\n  accTitle: A title\n  a --> b\n  accDescr: One line\n";
        let parsed = MermaidSource::parse(source).unwrap();
        assert_eq!(parsed.accessibility.title.as_deref(), Some("A title"));
        assert_eq!(
            parsed.accessibility.description.as_deref(),
            Some("One line")
        );
        assert_eq!(parsed.body, vec![(3, "a --> b")]);
    }

    #[test]
    fn parse_collects_a_block_description() {
        let source = "flowchart LR\naccDescr {\n  first line\n  second line\n}\na --> b\n";
        let parsed = MermaidSource::parse(source).unwrap();
        assert_eq!(
            parsed.accessibility.description.as_deref(),
            Some("first line second line")
        );
        assert_eq!(parsed.body, vec![(6, "a --> b")]);
    }

    #[test]
    fn strip_comment_keeps_the_part_before_the_first_marker() {
        assert_eq!(strip_comment("a --> b %% note"), "a --> b ");
        assert_eq!(strip_comment("a --> b"), "a --> b");
    }
}
