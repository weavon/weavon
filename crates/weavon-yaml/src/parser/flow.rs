use super::{
    FlowKind, Parsed, Parser, Props, Raw, RawKind, Result, Scalar, Stop, Style, YamlError,
    empty_scalar, empty_scalar_at, scalar_raw,
};

/// The place of a node in a flow collection.
#[derive(Clone, Copy)]
enum FlowPlace {
    Value,
    /// An entry of a sequence, which can be the key of a mapping.
    SequenceKey,
    /// A key of a mapping, with the error text for an entry that cannot start.
    MappingKey(&'static str),
}

/// Returns `true` for a character that separates tokens. Pandoc takes other
/// Unicode spaces as text.
pub(super) fn is_blank(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n')
}

pub(super) fn is_flow_indicator(c: char) -> bool {
    matches!(c, ',' | '[' | ']' | '{' | '}')
}

impl Parser<'_, '_> {
    fn skip_flow_space(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t') => self.pos += 1,
                Some('\n') => {
                    self.pos += 1;
                    self.check_flow_line();
                }
                Some('#') if self.after_space() => self.skip_to_eol(),
                _ => return,
            }
        }
    }

    fn check_flow_line(&mut self) {
        if self.flow.violation.is_none() {
            self.flow.violation = self.flow_line_error().err();
        }
    }

    fn flow_line_error(&self) -> Result<()> {
        let n = self.rest().bytes().take_while(|b| *b == b' ').count();
        if n >= self.flow.indent {
            return Ok(());
        }
        let Some(&c) = self.rest().as_bytes().get(n) else {
            return Ok(());
        };
        if matches!(c, b'\n' | b'#') {
            return Ok(());
        }
        let (kind, brackets, start) = match self.flow.open.last() {
            Some(&(FlowKind::Sequence, start)) => ("sequence", ['[', ']'], start),
            Some(&(FlowKind::Mapping, start)) => ("mapping", ['{', '}'], start),
            None => return Ok(()),
        };
        let [open, close] = brackets;
        let mut depth = 1_usize;
        let closed = self.rest().matches(brackets).any(|bracket| {
            depth = if bracket.starts_with(open) {
                depth + 1
            } else {
                depth - 1
            };
            depth == 0
        });
        if !closed {
            return Err(self.error(start, format!("unterminated flow {kind}")));
        }
        let message = if c == b'\t' {
            "tabs cannot be used for indentation".to_string()
        } else if char::from(c) == close {
            format!("'{close}' is indented too little to end the flow {kind}")
        } else {
            format!("the line is indented too little to continue the flow {kind}")
        };
        Err(self.error(self.pos + n, message))
    }

    pub(super) fn flow_collection(&mut self, depth: usize) -> Result<RawKind> {
        self.check_depth(depth)?;
        let open = if self.peek() == Some('{') {
            FlowKind::Mapping
        } else {
            FlowKind::Sequence
        };
        self.flow.open.push((open, self.pos));
        let kind = match open {
            FlowKind::Sequence => self.flow_sequence(depth),
            FlowKind::Mapping => self.flow_mapping(depth),
        };
        self.flow.open.pop();
        if self.flow.open.is_empty()
            && let Some(error) = self.flow.violation.take()
        {
            return Err(error);
        }
        kind
    }

    /// Reads a node in a flow collection. `next` is the error text for a
    /// token that cannot follow the node.
    fn flow_value(&mut self, depth: usize, next: &'static str) -> Result<Raw> {
        let (parsed, props) = self.flow_parsed(depth, next, FlowPlace::Value)?;
        Ok(self.finish_node(parsed, props))
    }

    // The parts of a flow node that do not nest are separate functions, so
    // that the frame of `flow_parsed`, which is on the stack once for each
    // nesting level, stays small.

    fn flow_parsed(
        &mut self,
        depth: usize,
        next: &'static str,
        place: FlowPlace,
    ) -> Result<(Parsed, Props)> {
        self.check_depth(depth)?;
        let props = self.flow_properties(next, place)?;
        let start = self.pos;
        let parsed = match self.peek() {
            None | Some(',' | ']' | '}') => empty_scalar(start),
            Some('[' | '{') => Parsed::Node(self.flow_collection(depth)?, start),
            Some(quote @ ('"' | '\'')) => Parsed::Scalar(self.flow_quoted(quote, next)?),
            Some('*') => Parsed::Node(self.flow_alias(place)?, start),
            Some('?') if !self.plain_indicator() => return Err(self.unexpected_here()),
            Some(_) => Parsed::Scalar(self.flow_plain()?),
        };
        Ok((parsed, props))
    }

    /// Reads the properties of a flow node and the space after them. When a
    /// line break separates them from the content, the content cannot be an
    /// alias.
    fn flow_properties(&mut self, next: &'static str, place: FlowPlace) -> Result<Props> {
        let entry = self.pos;
        let mut props = match (self.properties(Some(next)), place) {
            // Pandoc refuses the complete entry when a quoted scalar or a
            // collection touches the properties of a key.
            (Err(_), FlowPlace::MappingKey(message))
                if matches!(self.peek(), Some('"' | '\'' | '[' | '{')) =>
            {
                return Err(self.error(entry, message));
            }
            (props, _) => props?,
        };
        let mut broken = false;
        loop {
            let end = self.pos;
            self.skip_flow_space();
            broken |= !props.is_empty() && self.source_has_break(end);
            if props.is_empty() || !matches!(self.peek(), Some('&' | '!')) {
                break;
            }
            let at = self.pos;
            if !props.add(self.properties(Some(next))?) {
                return Err(self.error(at, next));
            }
        }
        if broken && self.peek() == Some('*') {
            return Err(self.expected(next));
        }
        self.token_error().map_or(Ok(props), Err)
    }

    fn flow_quoted(&mut self, quote: char, next: &'static str) -> Result<Scalar> {
        let pos = self.pos;
        let text = self.quoted(quote, self.flow.indent)?;
        if self
            .peek()
            .is_some_and(|c| !(is_blank(c) || c == ':' || is_flow_indicator(c)))
        {
            return Err(self.unexpected_after((!self.flow.key).then_some(next)));
        }
        let style = if quote == '"' {
            Style::DoubleQuoted
        } else {
            Style::SingleQuoted
        };
        Ok(Scalar { text, style, pos })
    }

    fn flow_alias(&mut self, place: FlowPlace) -> Result<RawKind> {
        let start = self.pos;
        let alias = self.alias()?;
        let close = match self.flow.open.last() {
            Some((FlowKind::Sequence, _)) => ']',
            _ => '}',
        };
        let after = self.rest().trim_start_matches([' ', '\t']);
        let separate_colon = !matches!(place, FlowPlace::Value)
            && after.strip_prefix(':').is_some_and(|rest| {
                matches!(
                    rest.chars().next(),
                    None | Some(' ' | '\t' | '\n' | ',' | ']' | '}')
                )
            });
        if self.slice(start, self.pos).ends_with(':')
            && !separate_colon
            && !after.starts_with(['\n', '#', ',', close])
            && !after.is_empty()
        {
            return Err(self.alias_colon_error(self.pos));
        }
        Ok(alias)
    }

    fn flow_plain(&mut self) -> Result<Scalar> {
        let start = self.pos;
        let mut text = String::new();
        loop {
            let line_start = self.pos;
            let (end, stop) = self.scan_plain(true);
            text.push_str(self.slice(line_start, end));
            self.pos = end;
            if stop != Stop::Eol {
                break;
            }
            let line_end = self.pos;
            self.skip_spaces();
            if self.peek() != Some('\n') {
                self.pos = line_end;
                break;
            }
            let mut empty_lines = 0;
            while self.peek() == Some('\n') {
                self.pos += 1;
                self.check_flow_line();
                self.skip_spaces();
                if self.peek() == Some('\n') {
                    empty_lines += 1;
                }
            }
            match self.peek() {
                None | Some(',' | '[' | ']' | '{' | '}' | '#' | ':') => {
                    self.pos = line_end;
                    break;
                }
                _ => {}
            }
            if empty_lines == 0 {
                text.push(' ');
            } else {
                text.push_str(&"\n".repeat(empty_lines));
            }
        }
        Ok(Scalar {
            text,
            style: Style::Plain,
            pos: start,
        })
    }

    fn flow_sequence(&mut self, depth: usize) -> Result<RawKind> {
        let start = self.pos;
        self.bump();
        let mut items = Vec::new();
        loop {
            self.skip_flow_space();
            match self.peek() {
                None => return Err(self.error(start, "unterminated flow sequence")),
                Some(']') => {
                    self.bump();
                    return Ok(RawKind::Sequence(items));
                }
                Some(',') => {
                    return Err(self.error(
                        self.pos,
                        "unexpected ',', a flow collection cannot have an empty entry",
                    ));
                }
                _ => {}
            }
            let entry = self.pos;
            if self.peek() == Some('?') && self.peek_second().is_some_and(is_flow_indicator) {
                return Err(self.expected(SEQUENCE_NEXT));
            }
            let explicit = self.peek() == Some('?') && !self.plain_indicator();
            if explicit {
                self.bump();
                self.skip_flow_space();
                if self.peek() == Some('?') && !self.plain_indicator() {
                    return Err(self.expected(SEQUENCE_NEXT));
                }
            }
            let (parsed, props) =
                self.flow_parsed(depth + 1, SEQUENCE_NEXT, FlowPlace::SequenceKey)?;
            self.skip_flow_space();
            // Only an explicit key can have more than one line.
            if !explicit && self.peek() == Some(':') && self.source_has_break(entry) {
                return Err(self.expected(SEQUENCE_NEXT));
            }
            if matches!(parsed, Parsed::Node(RawKind::Alias { .. }, _)) {
                self.check_alias_colon(SEQUENCE_NEXT, SEQUENCE_NEXT)?;
            }
            let item = if explicit || self.peek() == Some(':') {
                let key = self.finish_node(parsed, props);
                let colon = self.peek() == Some(':');
                if colon {
                    self.bump();
                }
                self.skip_flow_space();
                let value = if !colon || matches!(self.peek(), Some(',' | ']')) {
                    scalar_raw(empty_scalar_at(self.pos))
                } else {
                    self.flow_value(depth + 2, SEQUENCE_NEXT)?
                };
                Raw {
                    pos: entry,
                    tag: None,
                    anchors: Vec::new(),
                    kind: RawKind::Mapping(vec![(key, value)]),
                }
            } else {
                self.finish_node(parsed, props)
            };
            items.push(item);
            self.skip_flow_space();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some(']') => {}
                None => return Err(self.error(start, "unterminated flow sequence")),
                Some(_) => return Err(self.expected(SEQUENCE_NEXT)),
            }
        }
    }

    /// After an alias key in a flow collection, a `:` before a space, a line
    /// break or a flow indicator separates the value. A collection cannot
    /// start right after that `:`, and another `:` is not a separator.
    fn check_alias_colon(&self, key_message: &str, next_message: &str) -> Result<()> {
        if self.peek() != Some(':') {
            return Ok(());
        }
        match self.peek_second() {
            None | Some(' ' | '\t' | '\n' | ',' | ']' | '}') => Ok(()),
            Some('[' | '{') => Err(self.error(self.pos + 1, next_message)),
            Some(_) => Err(self.error(self.pos, key_message)),
        }
    }

    fn flow_mapping(&mut self, depth: usize) -> Result<RawKind> {
        let start = self.pos;
        self.bump();
        let mut entries = Vec::new();
        loop {
            self.skip_flow_space();
            match self.peek() {
                None => return Err(self.error(start, "unterminated flow mapping")),
                Some('}') => {
                    self.bump();
                    return Ok(RawKind::Mapping(entries));
                }
                Some(',') => {
                    return Err(self.error(
                        self.pos,
                        "unexpected ',', a flow collection cannot have an empty entry",
                    ));
                }
                Some(']') => return Err(self.expected(MAPPING_NEXT)),
                _ => {}
            }
            if self.peek() == Some('?') && self.peek_second().is_some_and(is_flow_indicator) {
                return Err(self.expected(MAPPING_NEXT));
            }
            let mut place = FlowPlace::MappingKey(MAPPING_NEXT);
            if self.peek() == Some('?') && !self.plain_indicator() {
                self.bump();
                self.skip_flow_space();
                place = FlowPlace::MappingKey(KEY_NEXT);
            }
            let (parsed, props) = self.flow_parsed(depth + 1, KEY_NEXT, place)?;
            let key = self.finish_node(parsed, props);
            self.skip_flow_space();
            if !matches!(self.peek(), None | Some(':' | ',' | '}')) {
                return Err(self.expected(KEY_NEXT));
            }
            if matches!(key.kind, RawKind::Alias { .. }) {
                self.check_alias_colon(KEY_NEXT, MAPPING_NEXT)?;
            }
            let value = if self.peek() == Some(':') {
                self.bump();
                let plain = matches!(
                    key.kind,
                    RawKind::Scalar {
                        style: Style::Plain,
                        ..
                    }
                );
                if plain && !matches!(self.peek(), None | Some(' ' | '\t' | '\n' | ',' | '}')) {
                    return Err(self.expected(MAPPING_NEXT));
                }
                self.skip_flow_space();
                if matches!(self.peek(), Some(',' | '}')) {
                    scalar_raw(empty_scalar_at(self.pos))
                } else {
                    self.flow_value(depth + 1, MAPPING_NEXT)?
                }
            } else {
                scalar_raw(empty_scalar_at(self.pos))
            };
            entries.push((key, value));
            self.skip_flow_space();
            match self.peek() {
                Some(',') => {
                    self.bump();
                }
                Some('}') => {}
                None => return Err(self.error(start, "unterminated flow mapping")),
                Some(_) => return Err(self.expected(MAPPING_NEXT)),
            }
        }
    }

    /// The error at a token that cannot follow a node in a flow collection.
    fn expected(&self, next: &'static str) -> YamlError {
        match self.peek() {
            Some(':') if self.flow.key => self.unexpected_colon(),
            _ if self.flow.key => self.unexpected_after(None),
            _ => self
                .token_error()
                .unwrap_or_else(|| self.error(self.pos, next)),
        }
    }
}

const SEQUENCE_NEXT: &str = "expected ',' or ']'";
const MAPPING_NEXT: &str = "expected ',' or '}'";
const KEY_NEXT: &str = "expected ':', ',' or '}'";

pub(super) fn starts_item(text: &str) -> bool {
    matches!(text.as_bytes(), [b'-'] | [b'-', b' ' | b'\t', ..])
}

/// The block collections that a line opens before a block scalar header, each
/// as its column and `true` for a sequence: one for each `- `, a mapping for
/// each `? ` or `: `, and a mapping for a key.
pub(super) fn opened_collections(line: &str) -> Vec<(usize, bool)> {
    let mut out = Vec::new();
    let mut at = line.bytes().take_while(|b| *b == b' ').count();
    while let Some([c @ (b'-' | b'?' | b':'), b' ' | b'\t', ..]) = line.as_bytes().get(at..) {
        out.push((at, *c == b'-'));
        at += 1 + line[at + 1..]
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
    }
    let rest = &line[at..];
    if rest.split_whitespace().any(|t| !t.starts_with(['&', '!'])) {
        out.push((at, false));
    }
    out
}
