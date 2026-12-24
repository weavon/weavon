use super::{
    Context, END, Fault, NodeId, Parser, Props, RawKind, Result, Stop, Style, byte_at, ends_token,
    skip_blanks,
};

/// The index of the first `:` of a key text that a character that starts a
/// value follows: the author forgot the space after `:`.
fn colon_without_space(text: &str) -> Option<usize> {
    text.match_indices(':').map(|(i, _)| i).find(|&i| {
        let after = byte_at(text, i + 1);
        after.is_ascii_alphanumeric() || matches!(after, b'[' | b'{' | b'"' | b'\'')
    })
}

/// Returns `true` when a text starts with a `:` that ends a key.
fn starts_with_separator(text: &str) -> bool {
    text.starts_with(':') && ends_token(byte_at(text, 1))
}

const LIST_ON_PROPERTIES_LINE: &str =
    "unexpected '-', a list cannot start on the line of its anchor or tag";
pub(super) const LIST_ON_KEY_LINE: &str =
    "unexpected '-', a list cannot start on the line of its key";
const NO_COLON: &str = "expected ':' after the key";
const UNEXPECTED_EOL: &str = "unexpected end of line";

impl Parser<'_, '_> {
    /// Reads a node in block context. The position is at its first character.
    /// `parent` is the indentation of the parent collection, or -1.
    pub(super) fn block_node(
        &mut self,
        parent: isize,
        context: Context,
        depth: usize,
    ) -> Result<NodeId> {
        self.check_depth(depth)?;
        let mut col = self.column(self.pos);
        let mut props = self.properties(None)?;
        let node = if !props.is_empty() && self.at_comment_or_eol() {
            self.below_properties(&mut props, col, parent, context, depth)?
        } else {
            // Properties in front of a mapping belong to its first key.
            if !props.is_empty() && !self.line_is_key() {
                col = self.column(self.pos);
            }
            self.key_props = Some(props);
            let node = self.block_content(col, parent, context, depth)?;
            props = self.key_props.take().unwrap_or_default();
            node
        };
        self.finish_node(node, props);
        Ok(node)
    }

    /// Reads the node below properties that end their line. More lines with
    /// only properties add to them: a node has at most one anchor and one
    /// tag. Properties in front of a mapping key belong to that key.
    fn below_properties(
        &mut self,
        props: &mut Props,
        mut props_col: usize,
        parent: isize,
        context: Context,
        depth: usize,
    ) -> Result<NodeId> {
        let mut lowest_col = props_col;
        loop {
            let _ = self.finish_line();
            let line = self.pos;
            self.skip_blank_lines();
            self.skip_spaces();
            let at = self.pos;
            let col = self.column(at);
            let inside = col as isize > parent;
            let key_expected = |parser: &Self| {
                context != Context::AfterKey
                    && (col == props_col || col == lowest_col)
                    && !parser.no_key_expected(col)
            };
            if !matches!(self.peek(), b'&' | b'!') || !inside || self.key_after_properties() {
                if self.peek() == b'*' && inside && !self.line_is_key() {
                    let end = at + self.line().len();
                    self.alias()?;
                    let name_end = self.pos;
                    self.skip_spaces();
                    let key = key_expected(self);
                    return Err(match self.peek() {
                        b'#' if key => self.error(name_end, NO_COLON),
                        END | b'\n' if key => self.error(end, NO_COLON),
                        END | b'\n' => self.error(end, UNEXPECTED_EOL),
                        _ => self.unexpected_here(),
                    });
                }
                self.pos = line;
                break;
            }
            let added = self.properties(None)?;
            if self.at_dash_item() {
                return Err(self.error_here(LIST_ON_PROPERTIES_LINE));
            }
            if !props.add(added) {
                if self.at_comment_or_eol() {
                    return Err(self.lone_properties_error(at));
                }
                // The text depends on the lines of the properties above.
                let message = if key_expected(self) {
                    NO_COLON
                } else {
                    UNEXPECTED_EOL
                };
                self.skip_to_eol();
                return Err(self.error_here(message));
            }
            props_col = col;
            lowest_col = lowest_col.min(props_col);
            if !self.at_comment_or_eol() {
                let col = self.column(self.pos);
                self.key_props = None;
                return self.block_content(col, parent, Context::Block, depth);
            }
        }
        let same_level_list = matches!(context, Context::AfterKey | Context::BelowKey);
        self.node_below(parent, same_level_list, depth)
    }

    fn key_after_properties(&mut self) -> bool {
        let start = self.pos;
        while matches!(self.peek(), b'&' | b'!') {
            while !ends_token(self.peek()) {
                self.pos += 1;
            }
            self.skip_spaces();
        }
        let key = !self.at_comment_or_eol() && self.line_is_key();
        self.pos = start;
        key
    }

    /// Reads a node that starts on a later line, or gives an empty scalar.
    /// `same_level_list` permits a list at the indentation of `parent`.
    fn node_below(&mut self, parent: isize, same_level_list: bool, depth: usize) -> Result<NodeId> {
        self.skip_blank_lines();
        let start = self.pos;
        if !self.eof() {
            let n = self.enter_line(parent)?;
            if n as isize > parent {
                let context = if same_level_list {
                    Context::BelowKey
                } else {
                    Context::Block
                };
                return self.block_node(parent, context, depth + 1);
            }
            if same_level_list && n as isize == parent && self.at_dash_item() {
                return self.block_sequence(n, true, depth + 1);
            }
            self.pos = start;
        }
        Ok(self.empty_scalar(start))
    }

    /// Reads the node after an indicator, on the line of the indicator or on a
    /// later line.
    fn node_after_indicator(
        &mut self,
        col: usize,
        context: Context,
        same_level_list: bool,
        depth: usize,
    ) -> Result<NodeId> {
        if self.at_comment_or_eol() {
            let _ = self.finish_line();
            self.node_below(col as isize, same_level_list, depth)
        } else {
            self.block_node(col as isize, context, depth + 1)
        }
    }

    pub(super) fn alias(&mut self) -> Result<NodeId> {
        let star = self.pos;
        self.bump();
        let name = self.take_name();
        if name.is_empty() {
            let at = if self.flow.open.is_empty() {
                self.pos
            } else {
                star
            };
            return Err(self.error(at, "expected an alias name after '*'"));
        }
        let target = self.anchors.get(name).copied();
        Ok(self.node(star, RawKind::Alias(target)))
    }

    /// A block collection on the line of an indicator gets its column from the
    /// space after the indicator, so a tab cannot be in that space.
    fn skip_indicator_space(&mut self) -> Result<()> {
        let start = self.pos;
        self.skip_spaces();
        match self.slice(start, self.pos).find('\t') {
            Some(tab) if self.at_block_collection() => Err(self.tab_error(start + tab)),
            _ => Ok(()),
        }
    }

    pub(super) fn at_block_collection(&mut self) -> bool {
        match self.peek() {
            b'-' if self.at_dash_item() => true,
            b'?' if !self.plain_indicator() => true,
            b'[' | b'{' => {
                let line = self.line();
                let mut depth = 0_usize;
                let end = line.bytes().position(|b| {
                    match b {
                        b'[' | b'{' => depth += 1,
                        b']' | b'}' => depth -= 1,
                        _ => {}
                    }
                    depth == 0
                });
                end.and_then(|end| line.get(end + 1..))
                    .is_some_and(|after| starts_with_separator(skip_blanks(after)))
            }
            b'&' | b'!' => self.key_after_properties(),
            _ => self.line_is_key(),
        }
    }

    fn line_is_key(&self) -> bool {
        let quote = self.peek();
        match quote {
            b'"' | b'\'' => {
                let line = self.line();
                let mut at = 1;
                loop {
                    let b = byte_at(line, at);
                    at += 1;
                    if b == END {
                        return false;
                    }
                    let escape = if quote == b'"' {
                        b == b'\\'
                    } else {
                        b == quote && byte_at(line, at) == quote
                    };
                    if escape {
                        at += 1;
                    } else if b == quote {
                        break;
                    }
                }
                starts_with_separator(skip_blanks(line.get(at..).unwrap_or("")))
            }
            b'[' | b'{' | b'|' | b'>' | END => false,
            _ => self.scan_plain(false).1 == Stop::Colon,
        }
    }

    /// A list needs its own line, without properties in front of it.
    fn check_list_start(&self, context: Context) -> Result<()> {
        let message = if self.key_props.as_ref().is_some_and(|p| !p.is_empty()) {
            LIST_ON_PROPERTIES_LINE
        } else if context == Context::Marker {
            "unexpected '-', a list cannot start on the line of '---'"
        } else if !context.own_line() {
            LIST_ON_KEY_LINE
        } else {
            return Ok(());
        };
        Err(self.error_here(message))
    }

    fn block_content(
        &mut self,
        col: usize,
        parent: isize,
        context: Context,
        depth: usize,
    ) -> Result<NodeId> {
        let start = self.pos;
        let own_line = context.own_line();
        match self.peek() {
            END => Ok(self.empty_scalar(start)),
            b'-' if self.at_dash_item() => {
                self.check_list_start(context)?;
                self.block_sequence(col, false, depth)
            }
            b'|' | b'>' => self.block_scalar(parent),
            b'[' | b'{' | b'"' | b'\'' | b'*' => {
                let first = self.first_node(parent, context, depth)?;
                if self.is_first_key(start, own_line)? {
                    self.rewind(start, first);
                    return self.block_mapping(col, depth);
                }
                if self.finish_line().is_err() {
                    return Err(self.unexpected_after(None));
                }
                Ok(first)
            }
            b'@' | b'`' | b'%' => Err(self.unexpected_token()),
            b'?' if !self.plain_indicator() && own_line => self.block_mapping(col, depth),
            b']' | b'}' | b',' if own_line && col > 0 && self.starts_line(start) => {
                Err(self.error(start, "unexpected indentation"))
            }
            b']' | b'}' | b',' => Err(self.unexpected_here()),
            b'?' if !self.plain_indicator() => Err(self.unexpected_here()),
            _ => {
                let (end, stop) = self.scan_plain(false);
                if stop != Stop::Colon {
                    return self.block_plain(parent);
                }
                if own_line {
                    return self.block_mapping(col, depth);
                }
                self.pos = end;
                self.skip_spaces();
                Err(self.unexpected_colon())
            }
        }
    }

    /// Reads a flow collection, a quoted scalar or an alias, which can be a
    /// complete node or the first key of a mapping.
    fn first_node(&mut self, parent: isize, context: Context, depth: usize) -> Result<NodeId> {
        let start = self.pos;
        let indent = usize::try_from(parent.saturating_add(1)).unwrap_or(0);
        match self.peek() {
            b'[' | b'{' => {
                self.flow.indent = indent;
                return self.flow_collection(depth);
            }
            b'*' => {}
            _ => return self.quoted(indent),
        }
        if context == Context::Block
            && (parent < 0 || !self.starts_line(start))
            && matches!(self.peek_second(), END | b'\n')
        {
            return Err(self.error(start + 1, NO_COLON));
        }
        let alias = self.alias()?;
        let name_end = self.pos;
        self.skip_spaces();
        // After a name that ends with `:`, only a separate `:` of a key on its
        // own line can follow.
        if self.slice(start, name_end).ends_with(':')
            && !self.at_comment_or_eol()
            && (!context.own_line() || self.peek() != b':')
        {
            return Err(self.alias_colon_error(name_end));
        }
        self.pos = name_end;
        Ok(alias)
    }

    /// Returns `true` when a `:` after the node from `start` makes that node
    /// the first key of a mapping.
    fn is_first_key(&mut self, start: usize, own_line: bool) -> Result<bool> {
        let end = self.pos;
        self.skip_spaces();
        if self.peek() != b':' {
            self.pos = end;
            return Ok(false);
        }
        if !ends_token(self.peek_second()) {
            if own_line {
                self.bump();
                return Err(self.unexpected_after_colon());
            }
            return Err(self.unexpected_after(None));
        }
        if self.slice(start, end).contains('\n') {
            return Err(self.error_here("unexpected ':', a key must be on a single line"));
        }
        if !own_line {
            return Err(self.unexpected_colon());
        }
        Ok(true)
    }

    /// Returns `true` when an indicator `?`, `-` or `:` at the position starts
    /// a plain scalar, because a character that is not a space follows it.
    pub(super) fn plain_indicator(&self) -> bool {
        if self.flow.open.is_empty() {
            !ends_token(self.peek_second())
        } else {
            self.text_follows()
        }
    }

    /// Reads a block sequence whose `-` indicators are at column `col`.
    /// `same_level` is `true` for a list at the indentation of its key.
    fn block_sequence(&mut self, col: usize, same_level: bool, depth: usize) -> Result<NodeId> {
        self.check_depth(depth)?;
        let start = self.pos;
        let mut items = Vec::new();
        loop {
            self.bump();
            self.skip_indicator_space()?;
            items.push(self.node_after_indicator(col, Context::Block, false, depth)?);
            let line_start = self.pos;
            if !self.next_entry(col, true)? {
                break;
            }
            if self.at_dash_item() {
                continue;
            }
            if same_level {
                self.pos = line_start;
                break;
            }
            return Err(self.unexpected_among_items());
        }
        Ok(self.node(start, RawKind::Sequence(items)))
    }

    /// Goes to the next line of a block collection at column `col`. Returns
    /// `false` when the collection ends before that line.
    fn next_entry(&mut self, col: usize, list: bool) -> Result<bool> {
        self.skip_blank_lines();
        if self.eof() {
            return Ok(false);
        }
        let n = self.indent_after_node(list)?;
        if n < col {
            return Ok(false);
        }
        self.pos += n;
        if n > col {
            return Err(self.unexpected_line(None));
        }
        Ok(true)
    }

    fn block_mapping(&mut self, col: usize, depth: usize) -> Result<NodeId> {
        self.check_depth(depth)?;
        let start = self.pos;
        let mut entries = Vec::new();
        loop {
            // An explicit key skips `block_key`, so that a chain of explicit
            // keys has one stack frame less for each level.
            let explicit = self.key_props.as_ref().is_none_or(Props::is_empty)
                && self.peek() == b'?'
                && !self.plain_indicator();
            let (key, context) = if explicit {
                self.key_props = None;
                let key = self.explicit_key(col, depth)?;
                (key, self.explicit_value(col)?.then_some(Context::Block))
            } else {
                (self.block_key(depth)?, Some(Context::AfterKey))
            };
            let value = match context {
                None => self.empty_scalar(self.pos),
                Some(context) => {
                    if explicit {
                        self.skip_indicator_space()?;
                    } else {
                        self.skip_spaces();
                    }
                    self.node_after_indicator(col, context, true, depth)?
                }
            };
            entries.push((key, value));
            if !self.next_entry(col, false)? {
                break;
            }
            if let Some(error) = self.unexpected_entry(context.is_none()) {
                return Err(error);
            }
        }
        Ok(self.node(start, RawKind::Mapping(entries)))
    }

    fn block_key(&mut self, depth: usize) -> Result<NodeId> {
        let props_at = self.pos;
        let props = match self.key_props.take() {
            Some(props) => props,
            None => self.properties(None)?,
        };
        if !props.is_empty() && self.at_comment_or_eol() {
            return Err(self.lone_properties_error(props_at));
        }
        let start = self.pos;
        let first = self.peek();
        let key = match first {
            b'@' | b'`' | b'%' => return Err(self.unexpected_token()),
            b',' | b']' | b'}' | b'|' | b'>' => return Err(self.unexpected_here()),
            b'*' => {
                let alias = self.alias()?;
                // The name can end with `:` only when a separate `:` follows.
                if self.slice(start, self.pos).ends_with(':')
                    && ends_token(self.peek())
                    && !skip_blanks(self.rest()).starts_with(':')
                {
                    return Err(self.alias_colon_error(self.pos));
                }
                alias
            }
            b'"' | b'\'' => {
                let key = self.quoted(0)?;
                if self.source_has_break(start) {
                    self.pos = start;
                    self.skip_to_eol();
                    return Err(self.error_here("a key must be on a single line"));
                }
                key
            }
            b'[' | b'{' => self.key_collection(depth)?,
            b'-' if self.at_dash_item() => {
                return Err(self.error_here(if props.is_empty() {
                    "unexpected list item among mapping entries"
                } else {
                    LIST_ON_PROPERTIES_LINE
                }));
            }
            b'?' if !self.plain_indicator() => return Err(self.unexpected_here()),
            _ => {
                let (end, _) = self.scan_plain(false);
                self.pos = end;
                self.scalar(start, self.slice(start, end).to_string(), Style::Plain)
            }
        };
        let end = self.pos;
        self.skip_spaces();
        match self.peek() {
            b':' => {
                self.bump();
                if !ends_token(self.peek()) {
                    return Err(self.unexpected_after_colon());
                }
                self.finish_node(key, props);
                Ok(key)
            }
            _ if first == b'*'
                && !self.at_comment_or_eol()
                && self.slice(start, end).ends_with(':') =>
            {
                Err(self.alias_colon_error(end))
            }
            END | b'\n' => Err(self.key_line_error(props_at, end)),
            b'#' if self.after_space() => Err(self.key_line_error(props_at, end)),
            _ => Err(self.unexpected_after(None)),
        }
    }

    /// A flow collection in the place of a key ends on its line.
    fn key_collection(&mut self, depth: usize) -> Result<NodeId> {
        let start = self.pos;
        let text = self.text;
        self.skip_to_eol();
        self.text = text.get(..self.pos).unwrap_or(text);
        self.pos = start;
        self.flow.indent = 0;
        self.flow.key = true;
        let mut key = self.flow_collection(depth);
        self.flow.key = false;
        if key.is_err() && self.eof() {
            let line = self.slice(start, self.pos);
            let comment = [" #", "\t#"].iter().filter_map(|c| line.find(c)).min();
            let line = line.get(..comment.unwrap_or(line.len())).unwrap_or("");
            let end = start + line.trim_end().len();
            self.pos = end;
            self.skip_spaces();
            key = Err(self.key_line_error(start, end));
        }
        self.text = text;
        key
    }

    fn key_line_error(&self, start: usize, end: usize) -> Fault {
        let line = self.slice(start, end);
        let comment = self.peek() == b'#';
        if line.contains(": ")
            || line.contains(":\t")
            || line.ends_with(':')
            || self.no_key_expected(self.column(start))
        {
            return if comment {
                self.unexpected_after(None)
            } else {
                self.error_here(UNEXPECTED_EOL)
            };
        }
        if let Some(i) = colon_without_space(line) {
            return self.error(start + i + 1, "expected a space after ':'");
        }
        self.error(if comment { end } else { self.pos }, NO_COLON)
    }

    /// Reads an explicit key `? key`.
    fn explicit_key(&mut self, col: usize, depth: usize) -> Result<NodeId> {
        self.bump();
        self.skip_indicator_space()?;
        // An empty key is at the end of its line.
        let end = if self.at_comment_or_eol() {
            self.pos
        } else {
            0
        };
        let key = self.node_after_indicator(col, Context::Block, false, depth)?;
        self.finish_node(
            key,
            Props {
                end,
                ..Props::default()
            },
        );
        Ok(key)
    }

    /// Goes over the `:` of the line after an explicit key. Without such a
    /// line, the value is empty.
    fn explicit_value(&mut self, col: usize) -> Result<bool> {
        let line_start = self.pos;
        self.skip_blank_lines();
        let n = self.indent_here()?;
        self.pos += n;
        let found = n == col && starts_with_separator(self.rest());
        if found {
            self.pos += 1;
        } else {
            self.pos = line_start;
        }
        Ok(found)
    }
}
