use super::*;

impl CompactLexer<'_> {
    /// Reads the rest of an open tag after its name. Stops at the first
    /// attribute that does not have the form ` key="value"` and returns false.
    #[inline]
    pub(super) fn plain_attributes(&mut self) -> bool {
        let bytes = self.input.as_bytes();
        let flags_at = |at: usize| {
            bytes
                .get(at)
                .map_or(FLAG_ODD_KEY, |&b| BYTE_FLAGS[usize::from(b)])
        };
        while flags_at(self.byte) & FLAG_WHITE != 0 {
            let mut start = self.byte + 1;
            while flags_at(start) & FLAG_WHITE != 0 {
                start += 1;
            }
            let mut key_end = start;
            while flags_at(key_end) & FLAG_ODD_KEY == 0 {
                key_end += 1;
            }
            if key_end == start {
                self.byte = start;
                break;
            }
            let value_start = key_end + 2;
            if bytes.get(key_end..value_start) != Some(b"=\"") {
                return false;
            }
            let value_end = find_two_bytes(bytes, value_start, b'"', b'&');
            if bytes.get(value_end) != Some(&b'"') {
                return false;
            }
            self.attrs.push(CompactAttr {
                key: encode_span(start, key_end - start, false, &mut self.wide_spans),
                value: encode_span(
                    value_start,
                    value_end - value_start,
                    false,
                    &mut self.wide_spans,
                ),
            });
            self.byte = value_end + 1;
        }
        let ended = bytes.get(self.byte) == Some(&b'>');
        self.byte += usize::from(ended);
        ended
    }

    /// Reads the rest of any tag from a place between two attributes.
    #[inline(never)]
    pub(super) fn odd_attributes(&mut self, kind: TagKind) -> TagEnd {
        let bytes = self.input.as_bytes();
        let xml = kind == TagKind::Xml;
        let xml_end = if xml { FLAG_XML_Q } else { 0 };
        let bare_values = matches!(kind, TagKind::Xml | TagKind::Decl | TagKind::Script);
        // The last attribute has no value yet and takes the next one.
        let mut open_name = false;
        let mut after_name = false;
        loop {
            self.skip_white();
            let Some(&b) = bytes.get(self.byte) else {
                return TagEnd::Eof;
            };
            match b {
                b'>' => {
                    self.byte += 1;
                    return TagEnd::Plain;
                }
                b'/' => {
                    self.byte += 1;
                    if !xml && self.head_byte() == b'>' {
                        self.byte += 1;
                        return TagEnd::SelfClose;
                    }
                    after_name = false;
                    continue;
                }
                b'?' if xml => {
                    self.byte += 1;
                    if self.head_byte() == b'>' {
                        self.byte += 1;
                        return TagEnd::Plain;
                    }
                    after_name = false;
                    continue;
                }
                b'=' if after_name => self.byte += 1,
                b'"' | b'\'' if bare_values => open_name &= !after_name,
                _ => {
                    let start = self.byte;
                    self.byte += 1;
                    let flags = BYTE_FLAGS[usize::from(b)]
                        | self.scan_until_mask(FLAG_ATT_NAME_END | xml_end);
                    self.all_canonical &= (flags & FLAG_NON_CANONICAL) == 0;
                    let len = self.byte - start;
                    self.attrs.push(CompactAttr {
                        key: encode_span(start, len, false, &mut self.wide_spans),
                        value: TextSpan::EMPTY,
                    });
                    open_name = true;
                    after_name = self.head_byte() != b'=';
                    if after_name {
                        continue;
                    }
                    self.byte += 1;
                }
            }
            after_name = false;
            self.skip_white();
            let quote = match bytes.get(self.byte) {
                Some(&quote @ (b'"' | b'\'')) => {
                    self.byte += 1;
                    Some(quote)
                }
                None | Some(b'>') => continue,
                Some(b'?') if xml => continue,
                Some(_) => None,
            };
            let start = self.byte;
            self.skip_value(quote, xml_end);
            let value = if self.head_byte() == b'&' {
                self.decoded_value(start, quote, xml_end)
            } else {
                encode_span(start, self.byte - start, false, &mut self.wide_spans)
            };
            if quote.is_some() && self.byte < bytes.len() {
                self.byte += 1;
            }
            match self.attrs.last_mut() {
                Some(last) if open_name => last.value = value,
                _ => self.attrs.push(CompactAttr {
                    key: TextSpan::EMPTY,
                    value,
                }),
            }
            open_name = false;
        }
    }

    /// Advances to the `&` or the end of an attribute value.
    #[inline]
    fn skip_value(&mut self, quote: Option<u8>, xml_end: u8) {
        if let Some(quote) = quote {
            self.byte = find_two_bytes(self.input.as_bytes(), self.byte, quote, b'&');
        } else {
            self.scan_until_mask(FLAG_UNQUOTED_END | xml_end);
        }
    }

    /// Reads the rest of a value that starts at `start` from its first `&`.
    #[inline(never)]
    fn decoded_value(&mut self, start: usize, quote: Option<u8>, xml_end: u8) -> TextSpan {
        let mut value = TextBuf::Slice(start, self.byte);
        while self.head_byte() == b'&' {
            let amp_start = self.byte;
            self.byte += 1;
            let decoded = self.char_ref(amp_start);
            value.push_char_ref(self.input, &mut self.arena, decoded);
            let run_start = self.byte;
            self.skip_value(quote, xml_end);
            value.push_range(self.input, &mut self.arena, run_start..self.byte);
        }
        value.span(&self.arena, &mut self.wide_spans)
    }
}
