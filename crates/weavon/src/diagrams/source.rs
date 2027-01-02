//! The shared preprocessing of a Mermaid source.

use super::config::{self, MermaidConfig};

const MAX_DIRECTIVES: usize = 64;

/// The accessible title and description of a Mermaid source.
#[derive(Default)]
pub(crate) struct Accessibility {
    pub(crate) title: Option<String>,
    pub(crate) description: Option<String>,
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
        let mut description: Option<String> = None;
        let mut in_text = false;
        for (index, line) in source.lines().enumerate() {
            let trimmed = line.trim();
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
            let mut statement = trimmed;
            if description.is_none() {
                let header = lines.first().map_or("", |&(_, header)| header);
                if in_text {
                    in_text = !ends_text(header, trimmed);
                } else if let Some(text) = accessibility_text(trimmed, "accTitle", ':') {
                    accessibility.title = single_line_text(text);
                    continue;
                } else if let Some(text) = accessibility_text(trimmed, "accDescr", ':') {
                    accessibility.description = single_line_text(text);
                    continue;
                } else if let Some(text) = accessibility_text(trimmed, "accDescr", '{') {
                    description = Some(String::new());
                    statement = text;
                } else {
                    in_text = starts_text(header, trimmed);
                }
            }
            if let Some(mut text) = description.take() {
                let (line, after) = match statement.split_once('}') {
                    Some((line, after)) => (line, Some(after)),
                    None => (statement, None),
                };
                for word in line.split_whitespace() {
                    if !text.is_empty() {
                        text.push(' ');
                    }
                    text.push_str(word);
                }
                let Some(after) = after else {
                    description = Some(text);
                    continue;
                };
                accessibility.description = Some(text).filter(|text| !text.is_empty());
                statement = strip_comment(after).trim();
                if statement.is_empty() {
                    continue;
                }
            }
            lines.push((index + 1, statement));
        }
        if description.is_some() {
            return Err(cold!("the 'accDescr' block has no closing '}'").into());
        }
        let Some((&(header_line, header), body)) = lines.split_first() else {
            return Err(cold!("the Mermaid diagram is empty").into());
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

/// The text after `keyword` and `mark`, with optional spaces between them.
fn accessibility_text<'a>(line: &'a str, keyword: &str, mark: char) -> Option<&'a str> {
    line.strip_prefix(keyword)?.trim_start().strip_prefix(mark)
}

/// The text of a single-line statement, without its comment and its quotes.
fn single_line_text(text: &str) -> Option<String> {
    let text = strip_comment(text).trim();
    let text = text
        .strip_prefix('"')
        .and_then(|text| text.strip_suffix('"'))
        .map_or(text, str::trim);
    (!text.is_empty()).then(|| text.to_owned())
}

/// Whether `line` opens a class body or a state note. Their lines are members
/// and text, so `accTitle: String` is not a statement there.
fn starts_text(header: &str, line: &str) -> bool {
    let line = strip_comment(line).trim();
    let word = line.split_whitespace().next().unwrap_or_default();
    if header.starts_with("classDiagram") {
        word == "class" && line.contains('{') && !line.ends_with('}')
    } else {
        header.starts_with("stateDiagram")
            && word.eq_ignore_ascii_case("note")
            && !line.contains(':')
    }
}

/// Whether `line` closes the block that [`starts_text`] found.
fn ends_text(header: &str, line: &str) -> bool {
    let line = strip_comment(line).trim();
    if header.starts_with("classDiagram") {
        line.ends_with('}')
    } else {
        super::state::is_end_note(line)
    }
}

/// The part of `line` before its first `%%`.
pub(crate) fn strip_comment(line: &str) -> &str {
    line.split_once("%%").map_or(line, |(before, _)| before)
}

pub(super) fn unquote(text: &str) -> String {
    let trimmed = text.trim();
    trimmed
        .strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| {
            trimmed
                .strip_prefix('\'')
                .and_then(|s| s.strip_suffix('\''))
        })
        .unwrap_or(trimmed)
        .to_owned()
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
    fn strip_comment_keeps_the_part_before_the_first_marker() {
        assert_eq!(strip_comment("a --> b %% note"), "a --> b ");
        assert_eq!(strip_comment("a --> b"), "a --> b");
    }
}
