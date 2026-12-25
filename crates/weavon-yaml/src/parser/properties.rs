use super::{
    END, Fault, LineIndex, Marker, NodeId, Parser, Props, RawKind, Result, Style, ends_token,
    first_line, is_blank, is_flow_indicator, marker, next_line, skip_blanks,
};

/// Reads the directive lines at `pos` and the `---` marker after them.
/// Returns the position after the marker and the tag handles.
pub(super) fn directives(
    text: &str,
    mut pos: usize,
    lines: &LineIndex<'_>,
) -> Result<(usize, Handles)> {
    let mut handles = Handles::new();
    let mut version = false;
    loop {
        let rest = text.get(pos..).unwrap_or("");
        let line = first_line(rest);
        if line.starts_with('%') {
            // A comment starts at a `#` after a space or a tab.
            let comment = line
                .char_indices()
                .find(|(i, c)| {
                    *c == '#' && line.get(..*i).is_some_and(|b| b.ends_with([' ', '\t']))
                })
                .map_or(line.len(), |(i, _)| i);
            let content = line.get(..comment).unwrap_or(line);
            let mut words = content.split([' ', '\t']).filter(|w| !w.is_empty());
            let end = pos + content.trim_end().len();
            match words.next() {
                Some("%YAML") => {
                    if version {
                        return Err(lines.error(pos, "duplicate %YAML directive"));
                    }
                    version = true;
                    let Some(number) = words.next() else {
                        return Err(lines.error(end, "expected a version such as 1.2 after %YAML"));
                    };
                    let at = pos + content.find(number).unwrap_or(0);
                    let valid = number.split_once('.').is_some_and(|(a, b)| {
                        !a.is_empty()
                            && !b.is_empty()
                            && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())
                    });
                    if !valid {
                        return Err(lines.error(at, "expected a version such as 1.2 after %YAML"));
                    }
                    let (major, minor) = number.split_once('.').unwrap_or((number, ""));
                    let (major, minor) =
                        (major.trim_start_matches('0'), minor.trim_start_matches('0'));
                    // Pandoc refuses a version number above 1,000,000 without its text.
                    let too_big =
                        |n: &str| n.len() > 7 || n.parse::<u32>().is_ok_and(|m| m > 1_000_000);
                    if too_big(major) || too_big(minor) {
                        return Err(lines.error(pos, "unsupported YAML version"));
                    }
                    if major != "1" {
                        let digits = |n: &str| if n.is_empty() { "0" } else { n }.to_string();
                        let (major, minor) = (digits(major), digits(minor));
                        return Err(
                            lines.error(pos, format!("unsupported YAML version {major}.{minor}"))
                        );
                    }
                    if let Some(extra) = words.next() {
                        let at = pos + content.rfind(extra).unwrap_or(0);
                        return Err(lines.error(at, "unexpected content after the %YAML version"));
                    }
                }
                Some("%TAG") => {
                    let Some(handle) = words.next() else {
                        return Err(lines.error(end, "expected a tag handle after %TAG"));
                    };
                    let Some(prefix) = words.next() else {
                        return Err(lines.error(
                            end,
                            "expected a prefix after the tag handle, e.g. tag:example.com,2000:",
                        ));
                    };
                    let inner = handle.strip_prefix('!').and_then(|h| h.strip_suffix('!'));
                    let valid_handle = handle == "!"
                        || inner.is_some_and(|h| {
                            h.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                        });
                    if !valid_handle {
                        let at = pos + content.find(handle).unwrap_or(0);
                        return Err(lines.error(at, "invalid tag handle"));
                    }
                    if decode_tag(prefix).is_none() {
                        let at = pos + content.find(prefix).unwrap_or(0);
                        return Err(lines.error(at, BAD_TAG_ESCAPE));
                    }
                    if let Some(extra) = words.next() {
                        let at = pos + content.rfind(extra).unwrap_or(0);
                        return Err(lines.error(at, "unexpected content after the tag prefix"));
                    }
                    if handles.iter().any(|(h, _)| h == handle) {
                        return Err(
                            lines.error(pos, format!("duplicate %TAG directive for {handle}"))
                        );
                    }
                    handles.push((handle.to_string(), prefix.to_string()));
                }
                _ => {}
            }
        } else if !is_comment_or_empty(line) {
            if matches!(marker(rest), Some(Marker::Start)) {
                return Ok((pos + 3, handles));
            }
            return Err(lines.error(pos, NO_START_MARKER));
        }
        if line.len() == rest.len() {
            return Err(lines.error(text.len(), NO_START_MARKER));
        }
        pos = next_line(text, pos);
    }
}

/// Returns the text from the first line at `pos` that is not blank and not a
/// comment.
pub(super) fn first_content(text: &str, mut pos: usize) -> &str {
    loop {
        let rest = text.get(pos..).unwrap_or("");
        let line = first_line(rest);
        if !is_comment_or_empty(line) || line.len() == rest.len() {
            return rest;
        }
        pos = next_line(text, pos);
    }
}

fn is_comment_or_empty(line: &str) -> bool {
    let text = skip_blanks(line);
    text.is_empty() || text.starts_with('#')
}

const NO_START_MARKER: &str = "expected a document start marker (---) after the directives";

/// The tag handles of a document, from its `%TAG` directives.
pub(super) type Handles = Vec<(String, String)>;

const CORE_PREFIX: &str = "tag:yaml.org,2002:";

/// Decodes the `%XX` escapes of a tag. Returns `None` for a bad escape and
/// `Some(Err(()))` for escapes that are not UTF-8.
fn decode_tag(text: &str) -> Option<std::result::Result<String, ()>> {
    let mut bytes = Vec::with_capacity(text.len());
    let mut rest = text.as_bytes();
    while let Some((&b, tail)) = rest.split_first() {
        if b == b'%' {
            let hex = tail.get(..2)?;
            let value = std::str::from_utf8(hex)
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())?;
            bytes.push(value);
            rest = tail.get(2..).unwrap_or(&[]);
        } else {
            bytes.push(b);
            rest = tail;
        }
    }
    Some(String::from_utf8(bytes).map_err(|_| ()))
}

pub(crate) fn node_name(text: &str) -> &str {
    let end = text
        .bytes()
        .position(|b| is_blank(b) || is_flow_indicator(b))
        .unwrap_or(text.len());
    text.get(..end).unwrap_or(text)
}

/// The number of characters of the full form of a short tag. The tag `!`
/// of a non-specific node has no characters.
pub(crate) fn full_tag_size(short: &str) -> usize {
    if short == "!" {
        0
    } else if let Some(full) = short.strip_prefix("!<").and_then(|t| t.strip_suffix('>')) {
        full.chars().count()
    } else if let Some(name) = short.strip_prefix("!!") {
        CORE_PREFIX.len() + name.chars().count()
    } else {
        short.chars().count()
    }
}

/// Writes a full tag in its short form: `!!name` for the core schema, `!name`
/// for a local tag, else `!<uri>`. A local tag that starts with `!!` keeps
/// the verbatim form `!<!!name>`, so that it is not a core tag.
fn short_tag(full: &str) -> String {
    if let Some(name) = full.strip_prefix(CORE_PREFIX) {
        format!("!!{name}")
    } else if full.starts_with('!') && !full.starts_with("!!") {
        full.to_string()
    } else {
        format!("!<{full}>")
    }
}

fn is_uri_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || "-#;/?:@&=+$,_.!~*'()[]%".contains(c)
}

/// The scheme of a URI (RFC 3986): a letter, then letters, digits, `+`, `-`
/// or `.`.
fn is_uri_scheme(scheme: &str) -> bool {
    let mut chars = scheme.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic())
        && chars.all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
}

/// A character of a tag after its handle: a URI character, but not `!` and
/// not a flow indicator.
fn is_tag_char(c: char) -> bool {
    is_uri_char(c) && !"!,[]".contains(c)
}

impl<'a, 'b> Parser<'a, 'b> {
    /// Reads the anchor and the tag in front of a node. In a flow collection,
    /// `flow` is the error text for a token that cannot follow the node.
    pub(super) fn properties(&mut self, flow: Option<&'static str>) -> Result<Props> {
        let entry = self.pos;
        let mut props = Props::default();
        loop {
            match self.peek() {
                b'&' => {
                    if props.anchor.is_some() && self.text_follows() {
                        return Err(self.duplicate_property(flow, entry));
                    }
                    self.bump();
                    let name = self.take_name();
                    if name.is_empty() {
                        if flow.is_none() && self.lone_on_line(entry) {
                            return Err(self.lone_properties_error(entry));
                        }
                        let on_name = flow.is_none() && props.anchor.is_none();
                        let at = self.pos - usize::from(!on_name);
                        return Err(self.error(at, NO_ANCHOR_NAME));
                    }
                    props.anchor = Some(self.define_anchor(name));
                }
                b'!' => {
                    if props.tag.is_some() {
                        return Err(self.duplicate_property(flow, entry));
                    }
                    let verbatim = self.peek_second() == b'<';
                    props.tag = Some(self.tag()?);
                    // A verbatim tag ends at '>', so a ':' right after it
                    // follows an empty node.
                    if verbatim && self.peek() == b':' {
                        props.end = self.pos;
                        return match flow {
                            Some(expected) if self.text_follows() => Err(self.error_here(expected)),
                            _ => Ok(props),
                        };
                    }
                }
                _ => return Ok(props),
            }
            props.end = self.pos;
            match (self.peek(), flow) {
                (END | b' ' | b'\t' | b'\n', _) => self.skip_spaces(),
                (b',' | b']' | b'}', Some(_)) => return Ok(props),
                (b'|' | b'>', Some(_)) => return Err(self.block_scalar_in_flow()),
                (b'`' | b'@' | b'%', None) if self.lone_on_line(entry) => {
                    return Err(self.lone_properties_error(entry));
                }
                (b'`' | b'@' | b'%', _) => return Ok(props),
                (b'*', Some(_)) => return Err(self.error_here(ALIAS_WITH_PROPERTIES)),
                (_, Some(expected)) => return Err(self.error_here(expected)),
                (b'|' | b'>', None) => return Err(self.unexpected_here()),
                (_, None) => return Err(self.duplicate_property(None, entry)),
            }
            if self.peek() == b'*' {
                return Err(self
                    .token_error()
                    .unwrap_or_else(|| self.error_here(ALIAS_WITH_PROPERTIES)));
            }
        }
    }

    pub(super) fn text_follows(&self) -> bool {
        let next = self.peek_second();
        !ends_token(next) && !is_flow_indicator(next)
    }

    fn duplicate_property(&self, flow: Option<&'static str>, entry: usize) -> Fault {
        match flow {
            None if self.lone_on_line(entry) => self.lone_properties_error(entry),
            Some(expected) => self.error_here(expected),
            None => self.unexpected_here(),
        }
    }

    fn tag(&mut self) -> Result<String> {
        let start = self.pos;
        self.bump();
        if self.peek() == b'<' {
            let Some((inner, _)) = self.rest().split_once('>') else {
                return Err(self.error(start, BAD_VERBATIM_TAG));
            };
            let end = self.pos + inner.len() + 1;
            let inner = inner.get(1..).unwrap_or("");
            let valid = if inner.starts_with('!') {
                inner.len() > 1
            } else {
                inner
                    .split_once(':')
                    .is_some_and(|(scheme, _)| is_uri_scheme(scheme))
            };
            if !valid || !inner.chars().all(is_uri_char) {
                return Err(self.error(start, BAD_VERBATIM_TAG));
            }
            self.pos = end;
            return match decode_tag(inner) {
                None => Err(self.error(start, BAD_VERBATIM_TAG)),
                Some(Err(())) => Err(self.error(start, BAD_TAG_TEXT)),
                Some(Ok(decoded)) => Ok(short_tag(&decoded)),
            };
        }
        let rest = self.rest();
        let word_end = rest
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .unwrap_or(rest.len());
        let handle = if rest.as_bytes().get(word_end) == Some(&b'!') {
            self.pos += word_end + 1;
            let handle = self.slice(start, self.pos);
            if !self.rest().starts_with(is_tag_char) {
                return Err(self.error(
                    self.pos,
                    format!("expected the rest of the tag after {handle}"),
                ));
            }
            if word_end > 0 && !self.handles.iter().any(|(h, _)| h == handle) {
                return Err(self.error(start, format!("undefined tag handle {handle}")));
            }
            handle
        } else {
            "!"
        };
        let suffix_start = self.pos;
        while let Some(c) = self.peek_char().filter(|c| is_tag_char(*c)) {
            let hex = self.slice(self.pos + 1, self.pos + 3);
            if c == '%' && !(hex.len() == 2 && hex.bytes().all(|b| b.is_ascii_hexdigit())) {
                return Err(self.error_here(BAD_TAG_ESCAPE));
            }
            self.bump();
        }
        let suffix = self.slice(suffix_start, self.pos);
        if handle == "!" && suffix.is_empty() {
            return Ok("!".to_string());
        }
        let source_len = self.pos - start;
        let directive_prefix = self
            .handles
            .iter()
            .find(|(h, _)| h == handle)
            .map(|(_, prefix)| prefix.as_str());
        if let Some(prefix) = directive_prefix {
            let min_added = (prefix.len() / 3).saturating_sub(CORE_PREFIX.len() + handle.len());
            if self.tag_added.saturating_add(min_added) > self.tag_budget {
                return Err(self.tag_budget_error(start));
            }
        }
        let prefix = match directive_prefix {
            Some(prefix) => prefix,
            None if handle == "!!" => CORE_PREFIX,
            None => "!",
        };
        match decode_tag(&format!("{prefix}{suffix}")) {
            Some(Ok(full)) => {
                let short = short_tag(&full);
                if directive_prefix.is_some() {
                    let added = short.len().saturating_sub(source_len);
                    self.tag_added = self.tag_added.saturating_add(added);
                    if self.tag_added > self.tag_budget {
                        return Err(self.tag_budget_error(start));
                    }
                }
                Ok(short)
            }
            _ => Err(self.error(start, BAD_TAG_TEXT)),
        }
    }

    fn tag_budget_error(&self, start: usize) -> Fault {
        self.error(
            start,
            format!(
                "the %TAG expansions add more than {} bytes",
                self.tag_budget
            ),
        )
    }

    pub(super) fn take_name(&mut self) -> &'a str {
        let name = node_name(self.rest());
        crate::steps::add(name.len());
        self.pos += name.len();
        name
    }

    /// An empty node is at the end of its properties.
    pub(super) fn finish_node(&mut self, id: NodeId, props: Props) {
        let Some(node) = self.nodes.get_mut(id) else {
            return;
        };
        let bare = node.tag.is_none() && node.anchors.is_empty();
        if bare
            && !props.is_empty()
            && matches!(&node.kind, RawKind::Scalar { text, style: Style::Plain } if text.is_empty())
        {
            node.pos = props.end;
        }
        node.anchors.extend(props.anchor);
        if node.tag.is_none() {
            node.tag = props.tag;
        }
    }
}

pub(super) const NO_ANCHOR_NAME: &str = "expected an anchor name after '&'";
const ALIAS_WITH_PROPERTIES: &str = "unexpected '*', an alias cannot have an anchor or a tag";
const BAD_VERBATIM_TAG: &str = "invalid verbatim tag";
const BAD_TAG_ESCAPE: &str = "invalid escape in the tag, write '%' and two hexadecimal digits";
const BAD_TAG_TEXT: &str = "the escapes of the tag are not valid UTF-8";
