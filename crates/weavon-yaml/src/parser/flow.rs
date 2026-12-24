use super::{
    END, Fault, FlowKind, NodeId, Parser, Props, RawKind, Result, Stop, Style, ends_token,
    indentation, is_flow_indicator, skip_blanks,
};

#[derive(Clone, Copy)]
enum FlowPlace {
    Value,
    SequenceKey,
    MappingKey(&'static str),
}

impl FlowKind {
    fn name(self) -> &'static str {
        match self {
            FlowKind::Sequence => "sequence",
            FlowKind::Mapping => "mapping",
        }
    }

    fn close(self) -> u8 {
        match self {
            FlowKind::Sequence => b']',
            FlowKind::Mapping => b'}',
        }
    }

    /// The error text for a token that cannot follow a complete entry.
    fn next(self) -> &'static str {
        match self {
            FlowKind::Sequence => "expected ',' or ']'",
            FlowKind::Mapping => "expected ',' or '}'",
        }
    }
}

const KEY_NEXT: &str = "expected ':', ',' or '}'";

impl Parser<'_, '_> {
    fn skip_flow_space(&mut self) {
        loop {
            match self.peek() {
                b' ' | b'\t' => self.pos += 1,
                b'\n' => {
                    self.pos += 1;
                    self.check_flow_line();
                }
                b'#' if self.after_space() => self.skip_to_eol(),
                _ => return,
            }
        }
    }

    fn check_flow_line(&mut self) {
        if self.flow.violation.is_none() {
            self.flow.violation = self.flow_line_error();
        }
    }

    fn unterminated(&self, kind: FlowKind, start: usize) -> Fault {
        self.error(start, format!("unterminated flow {}", kind.name()))
    }

    fn flow_line_error(&self) -> Option<Fault> {
        let rest = self.rest();
        let n = indentation(rest);
        let text = rest.get(n..).unwrap_or("");
        if n >= self.flow.indent || text.is_empty() || text.starts_with(['\n', '#']) {
            return None;
        }
        let &(kind, start) = self.flow.open.last()?;
        let close = kind.close();
        let open = if close == b']' { b'[' } else { b'{' };
        let mut depth = 1_usize;
        let closed = rest.bytes().any(|b| {
            depth += usize::from(b == open);
            depth -= usize::from(b == close);
            depth == 0
        });
        if !closed {
            return Some(self.unterminated(kind, start));
        }
        let at = self.pos + n;
        if text.starts_with('\t') {
            return Some(self.tab_error(at));
        }
        let name = kind.name();
        let message = if text.as_bytes().first() == Some(&close) {
            let close = char::from(close);
            format!("'{close}' is indented too little to end the flow {name}")
        } else {
            format!("the line is indented too little to continue the flow {name}")
        };
        Some(self.error(at, message))
    }

    pub(super) fn flow_collection(&mut self, depth: usize) -> Result<NodeId> {
        self.check_depth(depth)?;
        let start = self.pos;
        let kind = if self.peek() == b'{' {
            FlowKind::Mapping
        } else {
            FlowKind::Sequence
        };
        // The collection comes before its entries in the arena, so that
        // `rewind` can remove all of them.
        let node = self.empty_scalar(start);
        self.flow.open.push((kind, start));
        let content = match kind {
            FlowKind::Sequence => self.flow_sequence(depth),
            FlowKind::Mapping => self.flow_mapping(depth),
        };
        self.flow.open.pop();
        if self.flow.open.is_empty()
            && let Some(error) = self.flow.violation.take()
        {
            return Err(error);
        }
        let content = content?;
        if let Some(node) = self.nodes.get_mut(node) {
            node.kind = content;
        }
        Ok(node)
    }

    /// Reads a node in a flow collection. `next` is the error text for a
    /// token that cannot follow the node.
    fn flow_node(&mut self, depth: usize, next: &'static str, place: FlowPlace) -> Result<NodeId> {
        self.check_depth(depth)?;
        let props = self.flow_properties(next, place)?;
        let node = match self.peek() {
            END | b',' | b']' | b'}' => self.empty_scalar(self.pos),
            b'[' | b'{' => self.flow_collection(depth)?,
            b'"' | b'\'' => self.flow_quoted(next)?,
            b'*' => self.flow_alias(place)?,
            b'?' if !self.plain_indicator() => return Err(self.unexpected_here()),
            _ => self.flow_plain(),
        };
        self.finish_node(node, props);
        Ok(node)
    }

    /// After a line break between the properties and the content, the content
    /// cannot be an alias.
    fn flow_properties(&mut self, next: &'static str, place: FlowPlace) -> Result<Props> {
        let entry = self.pos;
        let mut props = match (self.properties(Some(next)), place) {
            // Pandoc refuses the complete entry when a quoted scalar or a
            // collection touches the properties of a key.
            (Err(_), FlowPlace::MappingKey(message))
                if matches!(self.peek(), b'"' | b'\'' | b'[' | b'{') =>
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
            if props.is_empty() || !matches!(self.peek(), b'&' | b'!') {
                break;
            }
            let at = self.pos;
            if !props.add(self.properties(Some(next))?) {
                return Err(self.error(at, next));
            }
        }
        if broken && self.peek() == b'*' {
            return Err(self.expected(next));
        }
        self.token_error().map_or(Ok(props), Err)
    }

    fn flow_quoted(&mut self, next: &'static str) -> Result<NodeId> {
        let node = self.quoted(self.flow.indent)?;
        let after = self.peek();
        if ends_token(after) || after == b':' || is_flow_indicator(after) {
            Ok(node)
        } else {
            Err(self.unexpected_after((!self.flow.key).then_some(next)))
        }
    }

    fn flow_alias(&mut self, place: FlowPlace) -> Result<NodeId> {
        let start = self.pos;
        let alias = self.alias()?;
        let close = match self.flow.open.last() {
            Some((FlowKind::Sequence, _)) => ']',
            _ => '}',
        };
        let after = skip_blanks(self.rest());
        let separate_colon = !matches!(place, FlowPlace::Value)
            && after
                .strip_prefix(':')
                .is_some_and(|rest| ends_flow_key(rest.bytes().next().unwrap_or(END)));
        if self.slice(start, self.pos).ends_with(':')
            && !separate_colon
            && !after.starts_with(['\n', '#', ',', close])
            && !after.is_empty()
        {
            return Err(self.alias_colon_error(self.pos));
        }
        Ok(alias)
    }

    fn flow_plain(&mut self) -> NodeId {
        let start = self.pos;
        let mut text = String::new();
        loop {
            let (end, stop) = self.scan_plain(true);
            text.push_str(self.slice(self.pos, end));
            self.pos = end;
            if stop != Stop::Eol {
                break;
            }
            self.skip_spaces();
            if self.peek() != b'\n' {
                self.pos = end;
                break;
            }
            let mut empty_lines = 0;
            while self.peek() == b'\n' {
                self.pos += 1;
                self.check_flow_line();
                self.skip_spaces();
                empty_lines += usize::from(self.peek() == b'\n');
            }
            let next = self.peek();
            if next == END || is_flow_indicator(next) || matches!(next, b'#' | b':') {
                self.pos = end;
                break;
            }
            super::scalar::fold(&mut text, empty_lines);
        }
        self.scalar(start, text, Style::Plain)
    }

    /// Goes to the next entry of a flow collection. Returns `false` after the
    /// end of the collection.
    fn flow_entry(&mut self, kind: FlowKind, start: usize) -> Result<bool> {
        self.skip_flow_space();
        match self.peek() {
            END => Err(self.unterminated(kind, start)),
            b',' => {
                Err(self.error_here("unexpected ',', a flow collection cannot have an empty entry"))
            }
            b if b == kind.close() => {
                self.bump();
                Ok(false)
            }
            b']' => Err(self.expected(kind.next())),
            b'?' if is_flow_indicator(self.peek_second()) => Err(self.expected(kind.next())),
            _ => Ok(true),
        }
    }

    /// Goes over a `?` that starts an explicit key in a flow collection.
    fn flow_explicit_key(&mut self) -> bool {
        let explicit = self.peek() == b'?' && !self.plain_indicator();
        if explicit {
            self.bump();
            self.skip_flow_space();
        }
        explicit
    }

    /// Goes to the `,` or the end after an entry of a flow collection.
    fn end_flow_entry(&mut self, kind: FlowKind, start: usize) -> Result<()> {
        self.skip_flow_space();
        match self.peek() {
            b',' => self.bump(),
            END => return Err(self.unterminated(kind, start)),
            b if b == kind.close() => {}
            _ => return Err(self.expected(kind.next())),
        }
        Ok(())
    }

    /// Reads the value after the `:` of a flow key, or gives an empty scalar.
    fn flow_value(&mut self, kind: FlowKind, colon: bool, depth: usize) -> Result<NodeId> {
        if colon {
            self.skip_flow_space();
            let next = self.peek();
            if next != b',' && next != kind.close() {
                return self.flow_node(depth, kind.next(), FlowPlace::Value);
            }
        }
        Ok(self.empty_scalar(self.pos))
    }

    fn flow_sequence(&mut self, depth: usize) -> Result<RawKind> {
        const KIND: FlowKind = FlowKind::Sequence;
        let start = self.pos;
        self.bump();
        let mut items = Vec::new();
        while self.flow_entry(KIND, start)? {
            let entry = self.pos;
            let explicit = self.flow_explicit_key();
            if explicit && self.peek() == b'?' && !self.plain_indicator() {
                return Err(self.expected(KIND.next()));
            }
            let mut item = self.flow_node(depth + 1, KIND.next(), FlowPlace::SequenceKey)?;
            self.skip_flow_space();
            let colon = self.peek() == b':';
            // Only an explicit key can have more than one line.
            if !explicit && colon && self.source_has_break(entry) {
                return Err(self.expected(KIND.next()));
            }
            self.check_alias_colon(item, KIND.next(), KIND.next())?;
            if explicit || colon {
                if colon {
                    self.bump();
                }
                let value = self.flow_value(KIND, colon, depth + 2)?;
                item = self.node(entry, RawKind::Mapping(vec![(item, value)]));
            }
            items.push(item);
            self.end_flow_entry(KIND, start)?;
        }
        Ok(RawKind::Sequence(items))
    }

    /// After an alias key in a flow collection, a `:` before a space, a line
    /// break or a flow indicator separates the value. A collection cannot
    /// start right after that `:`, and another `:` is not a separator.
    fn check_alias_colon(&self, key: NodeId, key_message: &str, next_message: &str) -> Result<()> {
        if self.peek() != b':' || !matches!(self.kind(key), Some(RawKind::Alias(_))) {
            return Ok(());
        }
        match self.peek_second() {
            b if ends_flow_key(b) => Ok(()),
            b'[' | b'{' => Err(self.error(self.pos + 1, next_message)),
            _ => Err(self.error(self.pos, key_message)),
        }
    }

    fn kind(&self, node: NodeId) -> Option<&RawKind> {
        self.nodes.get(node).map(|node| &node.kind)
    }

    fn flow_mapping(&mut self, depth: usize) -> Result<RawKind> {
        const KIND: FlowKind = FlowKind::Mapping;
        let start = self.pos;
        self.bump();
        let mut entries = Vec::new();
        while self.flow_entry(KIND, start)? {
            let message = if self.flow_explicit_key() {
                KEY_NEXT
            } else {
                KIND.next()
            };
            let key = self.flow_node(depth + 1, KEY_NEXT, FlowPlace::MappingKey(message))?;
            self.skip_flow_space();
            if !matches!(self.peek(), END | b':' | b',' | b'}') {
                return Err(self.expected(KEY_NEXT));
            }
            self.check_alias_colon(key, KEY_NEXT, KIND.next())?;
            let colon = self.peek() == b':';
            if colon {
                self.bump();
                let next = self.peek();
                let plain = matches!(
                    self.kind(key),
                    Some(RawKind::Scalar {
                        style: Style::Plain,
                        ..
                    })
                );
                if plain && !(ends_token(next) || matches!(next, b',' | b'}')) {
                    return Err(self.expected(KIND.next()));
                }
            }
            let value = self.flow_value(KIND, colon, depth + 1)?;
            entries.push((key, value));
            self.end_flow_entry(KIND, start)?;
        }
        Ok(RawKind::Mapping(entries))
    }

    fn expected(&self, next: &'static str) -> Fault {
        match self.peek() {
            b':' if self.flow.key => self.unexpected_colon(),
            _ if self.flow.key => self.unexpected_after(None),
            _ => self.token_error().unwrap_or_else(|| self.error_here(next)),
        }
    }
}

/// Returns `true` for a byte after the `:` of a flow key that separates the
/// key from its value.
fn ends_flow_key(b: u8) -> bool {
    ends_token(b) || matches!(b, b',' | b']' | b'}')
}
