#[cfg(any(test, feature = "test-hooks"))]
use super::super::arguments::COPIED_LINE_BYTES;
use super::super::*;
use weavon_ast::slicing::SliceExt as _;

impl<'a, 'c> Parser<'a, 'c> {
    /// The error of Pandoc for a construct that the input ends inside. In a
    /// package file, the error names the end of that file. Native mode
    /// closes the construct there, as LaTeX does.
    pub fn ends_inside(&self, message: &str) -> R<()> {
        if self.native_features {
            return Ok(());
        }
        if let Some(end) = &self.package_end {
            if self.copies > self.cell_copies {
                return Ok(());
            }
            return Err(Stop::Unexpected(
                format!(
                    "Error at \"{}\" (line {}, column {}):\n{message}",
                    end.source, end.line, end.column
                )
                .into(),
            ));
        }
        if self.copies > self.cell_copies {
            return Ok(());
        }
        if self.div_rule.drops_error_text {
            return Err(Stop::Unexpected(message.into()));
        }
        let lines = self.input_line_count_checked()?;
        let line = u32::try_from(lines + 1).unwrap_or(u32::MAX);
        let source = if self.source_name.is_empty() {
            String::new()
        } else {
            weavon_ast::join_text!("\"", self.source_name, "\" ")
        };
        Err(Stop::Unexpected(
            format!("Error at {source}(line {line}, column 2):\n{message}\n\n ^").into(),
        ))
    }

    /// The parse error at a position of the input. A rule that reads a copy
    /// of tokens has no such error, as in [`Parser::ends_inside`].
    pub fn stop_at(&self, line: u32, column: u32, message: &str) -> R<()> {
        if self.copies > self.cell_copies {
            return Ok(());
        }
        Err(self.error_at_position(line, column, message))
    }

    /// The parse error of Pandoc for the next token.
    pub fn unexpected(&self) -> Stop {
        if let Some((call, origin, with_note)) = self.expansion_call {
            return self.macro_not_found(&call, origin, false, with_note);
        }
        let Some(tok) = self.peek_raw() else {
            return Stop::Unexpected(Text::default());
        };
        let shown = if let Some(name) = self.tok_word(tok) {
            let spelling = self.diagnostic_spelling(tok, self.ahead().nth(1));
            format!(
                "(CtrlSeq \"{name}\") {}",
                weavon_ast::json::show_string(&spelling)
            )
        } else if let Kind::Param(n @ 1..) = tok.kind() {
            weavon_ast::join_text!("(Arg ", n, ") \"#", n, "\"")
        } else {
            weavon_ast::join_text!("Symbol \"", self.tok_first_text(tok), "\"")
        };
        let SourcePos {
            source,
            line,
            column,
        } = self.tok_source_pos(tok);
        let source = if source.is_empty() {
            String::new()
        } else {
            weavon_ast::join_text!("\"", source, "\" ")
        };
        let message = format!(
            "unexpected Tok {source}(line {line}, column {column}) {shown}\nexpecting end of input"
        );
        if (line, column) == (1, 1) && self.pending.is_empty() {
            return Stop::Unexpected(
                weavon_ast::join_text!("Error at \"source\" (line 1, column 1):\n", message).into(),
            );
        }
        self.error_at(tok, &message)
    }

    /// A parse error at `tok`, with the source line and a caret, as Pandoc
    /// prints it. An error in an included file has no source line.
    pub fn error_at(&self, tok: &Tok, message: &str) -> Stop {
        self.error_at_origin(self.tok_origin(tok), message)
    }

    /// Formats Pandoc's `Error at (line L, column C):unknown parse error`
    /// diagnostic (no newline after the colon) right after `tok`.
    pub fn unknown_parse_error_after(&self, tok: &Tok) -> Stop {
        let origin = self.tok_origin(tok);
        let (line, col) = self.resolve_origin(origin);
        let column = col.saturating_add(1);
        if let Origin::Token(included) = origin
            && let Some((name, ..)) = self.pool.included_position(included.span)
        {
            return Stop::Unexpected(
                format!("Error at \"{name}\" (line {line}, column {column}):unknown parse error")
                    .into(),
            );
        }
        let Ok(offsets) = self.line_offsets_checked() else {
            return Stop::Late;
        };
        let index = usize::try_from(line).unwrap_or(1).saturating_sub(1);
        let source_line = offsets.get(index).map_or("", |&start| {
            let end = offsets.get(index + 1).copied().unwrap_or(self.input.len());
            self.input.at(start..end).trim_end_matches(['\r', '\n'])
        });
        let caret = " ".repeat(usize::try_from(column).unwrap_or(1).saturating_sub(1));
        let source = if self.source_name.is_empty() {
            String::new()
        } else {
            format!("\"{}\" ", self.source_name)
        };
        Stop::Unexpected(
            format!(
                "Error at {source}(line {line}, column {column}):unknown parse error\n{source_line}\n{caret}^"
            )
            .into(),
        )
    }

    /// `error_at` for the token of `origin`.
    pub fn error_at_origin(&self, origin: Origin, message: &str) -> Stop {
        let (line, column) = self.resolve_origin(origin);
        if let Origin::Token(included) = origin
            && let Some((name, ..)) = self.pool.included_position(included.span)
        {
            return Stop::Unexpected(
                format!("Error at \"{name}\" (line {line}, column {column}):\n{message}").into(),
            );
        }
        self.error_at_position(line, column, message)
    }

    pub fn error_at_position(&self, line: u32, column: u32, message: &str) -> Stop {
        if self.div_rule.drops_error_text {
            return Stop::Unexpected(message.into());
        }
        let Ok(offsets) = self.line_offsets_checked() else {
            return Stop::Late;
        };
        let index = usize::try_from(line).unwrap_or(1).saturating_sub(1);
        let source_line = offsets.get(index).map_or("", |&start| {
            let end = offsets.get(index + 1).copied().unwrap_or(self.input.len());
            self.input.at(start..end).trim_end_matches(['\r', '\n'])
        });
        #[cfg(any(test, feature = "test-hooks"))]
        COPIED_LINE_BYTES.set(COPIED_LINE_BYTES.get() + source_line.len());
        let caret = " ".repeat(usize::try_from(column).unwrap_or(1).saturating_sub(1));
        let source = if self.source_name.is_empty() {
            String::new()
        } else {
            weavon_ast::join_text!("\"", self.source_name, "\" ")
        };
        Stop::Unexpected(
            format!(
                "Error at {source}(line {line}, column {column}):\n{message}\n{source_line}\n{caret}^"
            )
            .into(),
        )
    }

    pub fn macro_not_found(
        &self,
        call: &Tok,
        origin: Origin,
        paragraph: bool,
        with_note: bool,
    ) -> Stop {
        let call_text = self.tok_text(call);
        let name = self.tok_word(call).unwrap_or(call_text);
        let prefix = if paragraph { "() or " } else { "" };
        let (line, column) = self.resolve_origin(origin);
        let spelling = weavon_ast::json::show_string(call_text);
        let note = if with_note { "\nMacro not found" } else { "" };
        self.error_at_position(line, column, &format!(
            "unexpected {prefix}Tok (line {line}, column {column}) (CtrlSeq \"{name}\") {spelling}\nexpecting end of input{note}"
        ))
    }
}
