use std::borrow::Cow;
use std::collections::HashSet;

const MAX_XML_DEPTH: usize = 128;

pub(super) fn is_valid_xmp(bytes: &[u8]) -> bool {
    let Some(text) = decode_xml_text(bytes) else {
        return false;
    };
    if text.chars().any(is_forbidden_xml_char) {
        return false;
    }
    let mut parser = XmlCheck {
        src: text.as_ref(),
        pos: 0,
    };
    parser.check_xmp()
}

fn decode_xml_text(bytes: &[u8]) -> Option<Cow<'_, str>> {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(rest).ok().map(Cow::Borrowed);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16(rest, u16::from_be_bytes).map(Cow::Owned);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16(rest, u16::from_le_bytes).map(Cow::Owned);
    }
    std::str::from_utf8(bytes).ok().map(Cow::Borrowed)
}

fn decode_utf16(bytes: &[u8], decode: fn([u8; 2]) -> u16) -> Option<String> {
    let (pairs, rest) = bytes.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    char::decode_utf16(pairs.iter().copied().map(decode))
        .collect::<Result<String, _>>()
        .ok()
}

fn is_forbidden_xml_char(c: char) -> bool {
    matches!(c, '\u{0000}'..='\u{0008}' | '\u{000B}' | '\u{000C}' | '\u{000E}'..='\u{001F}' | '\u{FFFE}' | '\u{FFFF}')
}

fn is_xml_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r')
}

fn is_name_start(c: char) -> bool {
    c.is_ascii_alphabetic() || matches!(c, '_' | ':') || (!c.is_ascii() && !c.is_whitespace())
}

fn is_name_char(c: char) -> bool {
    is_name_start(c) || c.is_ascii_digit() || matches!(c, '-' | '.')
}

struct XmlCheck<'a> {
    src: &'a str,
    pos: usize,
}

impl<'a> XmlCheck<'a> {
    fn rest(&self) -> &'a str {
        self.src.get(self.pos..).unwrap_or("")
    }

    fn peek(&self) -> Option<u8> {
        self.src.as_bytes().get(self.pos).copied()
    }

    fn skip_ws(&mut self) -> bool {
        let start = self.pos;
        while self.peek().is_some_and(is_xml_ws) {
            self.pos += 1;
        }
        self.pos > start
    }

    fn starts_with(&self, prefix: &str) -> bool {
        self.rest().starts_with(prefix)
    }

    fn parse_name(&mut self) -> Option<&'a str> {
        let rest = self.rest();
        let mut chars = rest.char_indices();
        let (_, first) = chars.next()?;
        if !is_name_start(first) {
            return None;
        }
        let mut end = first.len_utf8();
        for (idx, ch) in chars {
            if is_name_char(ch) {
                end = idx + ch.len_utf8();
            } else {
                break;
            }
        }
        let name = &rest[..end];
        self.pos += end;
        Some(name)
    }

    fn skip_comment(&mut self) -> bool {
        if !self.starts_with("<!--") {
            return false;
        }
        self.pos += 4;
        let Some(end) = self.rest().find("-->") else {
            return false;
        };
        let body = &self.rest()[..end];
        if body.contains("--") || body.ends_with('-') {
            return false;
        }
        self.pos += end + 3;
        true
    }

    fn skip_pi(&mut self) -> bool {
        if !self.starts_with("<?") {
            return false;
        }
        self.pos += 2;
        if self.parse_name().is_none() {
            return false;
        }
        if !self.starts_with("?>") && !self.skip_ws() {
            return false;
        }
        let Some(end) = self.rest().find("?>") else {
            return false;
        };
        self.pos += end + 2;
        true
    }

    fn skip_cdata(&mut self) -> bool {
        if !self.starts_with("<![CDATA[") {
            return false;
        }
        self.pos += 9;
        let Some(end) = self.rest().find("]]>") else {
            return false;
        };
        self.pos += end + 3;
        true
    }

    fn skip_misc(&mut self) -> bool {
        loop {
            self.skip_ws();
            if self.starts_with("<!--") {
                if !self.skip_comment() {
                    return false;
                }
            } else if self.starts_with("<?") {
                if !self.skip_pi() {
                    return false;
                }
            } else {
                return true;
            }
        }
    }

    fn check_entity_ref(&mut self) -> bool {
        if self.peek() != Some(b'&') {
            return false;
        }
        self.pos += 1;
        let Some(semi) = self.rest().find(';') else {
            return false;
        };
        let body = &self.rest()[..semi];
        let valid = if let Some(num) = body.strip_prefix("#x") {
            !num.is_empty()
                && num.len() <= 6
                && num.bytes().all(|b| b.is_ascii_hexdigit())
                && u32::from_str_radix(num, 16)
                    .ok()
                    .and_then(char::from_u32)
                    .is_some_and(|c| !is_forbidden_xml_char(c))
        } else if let Some(num) = body.strip_prefix('#') {
            !num.is_empty()
                && num.len() <= 7
                && num.bytes().all(|b| b.is_ascii_digit())
                && num
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .is_some_and(|c| !is_forbidden_xml_char(c))
        } else {
            matches!(body, "amp" | "lt" | "gt" | "quot" | "apos")
        };
        if !valid {
            return false;
        }
        self.pos += semi + 1;
        true
    }

    fn parse_start_tag(&mut self) -> Option<(&'a str, bool)> {
        if self.peek() != Some(b'<') {
            return None;
        }
        self.pos += 1;
        let name = self.parse_name()?;
        let mut attrs: HashSet<&'a str> = HashSet::new();
        loop {
            let had_ws = self.skip_ws();
            if self.starts_with("/>") {
                self.pos += 2;
                return Some((name, true));
            }
            if self.peek() == Some(b'>') {
                self.pos += 1;
                return Some((name, false));
            }
            if !had_ws {
                return None;
            }
            let attr = self.parse_name()?;
            if !attrs.insert(attr) {
                return None;
            }
            self.skip_ws();
            if self.peek() != Some(b'=') {
                return None;
            }
            self.pos += 1;
            self.skip_ws();
            let quote = match self.peek()? {
                q @ (b'"' | b'\'') => q,
                _ => return None,
            };
            self.pos += 1;
            loop {
                match self.peek()? {
                    b if b == quote => {
                        self.pos += 1;
                        break;
                    }
                    b'<' => return None,
                    b'&' => {
                        if !self.check_entity_ref() {
                            return None;
                        }
                    }
                    _ => self.pos += 1,
                }
            }
        }
    }

    fn check_xmp(&mut self) -> bool {
        if !self.skip_misc() {
            return false;
        }
        if self.starts_with("<!") || self.starts_with("</") {
            return false;
        }
        let Some((root, self_closed)) = self.parse_start_tag() else {
            return false;
        };
        let local = root.rsplit_once(':').map_or(root, |(_, local)| local);
        if !matches!(local, "xmpmeta" | "RDF") {
            return false;
        }
        let mut stack: Vec<&'a str> = Vec::new();
        if !self_closed {
            stack.push(root);
        }
        while !stack.is_empty() {
            match self.peek() {
                None => return false,
                Some(b'<') => {
                    if self.starts_with("<!--") {
                        if !self.skip_comment() {
                            return false;
                        }
                    } else if self.starts_with("<![CDATA[") {
                        if !self.skip_cdata() {
                            return false;
                        }
                    } else if self.starts_with("<?") {
                        if !self.skip_pi() {
                            return false;
                        }
                    } else if self.starts_with("</") {
                        self.pos += 2;
                        let Some(name) = self.parse_name() else {
                            return false;
                        };
                        self.skip_ws();
                        if self.peek() != Some(b'>') || stack.pop() != Some(name) {
                            return false;
                        }
                        self.pos += 1;
                    } else if self.starts_with("<!") {
                        return false;
                    } else {
                        if stack.len() >= MAX_XML_DEPTH {
                            return false;
                        }
                        let Some((child, closed)) = self.parse_start_tag() else {
                            return false;
                        };
                        if !closed {
                            stack.push(child);
                        }
                    }
                }
                Some(b'&') => {
                    if !self.check_entity_ref() {
                        return false;
                    }
                }
                Some(b']') if self.starts_with("]]>") => return false,
                Some(_) => self.pos += 1,
            }
        }
        self.skip_misc() && self.pos == self.src.len()
    }
}

#[cfg(test)]
mod tests {
    use super::is_valid_xmp;

    #[test]
    fn validates_xmp_and_rejects_malformed_or_non_xml_bytes() {
        assert!(is_valid_xmp(b"<x:xmpmeta/>"));
        assert!(is_valid_xmp(
            b"\xEF\xBB\xBF<?xpacket begin=\"\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\
              <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
              <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
              <rdf:Description rdf:about=\"\"><!-- note --><dc:title>A &amp; B</dc:title></rdf:Description>\
              </rdf:RDF></x:xmpmeta><?xpacket end=\"w\"?>"
        ));
        assert!(is_valid_xmp(b"<rdf:RDF/>"));

        let mut utf16be = vec![0xFE, 0xFF];
        for unit in "<x:xmpmeta/>".encode_utf16() {
            utf16be.extend_from_slice(&unit.to_be_bytes());
        }
        assert!(is_valid_xmp(&utf16be));

        for bad in [
            b"".as_slice(),
            b"NOT_XML_ARBITRARY_BYTES",
            b"<evil/>",
            b"<x:xmpmeta>",
            b"<x:xmpmeta></x:other>",
            b"<x:xmpmeta a=\"1\" a=\"2\"/>",
            b"<!DOCTYPE x><x:xmpmeta/>",
            b"<x:xmpmeta/>\x00",
            b"<x:xmpmeta/> trailing",
            b"<x:xmpmeta>&unknown;</x:xmpmeta>",
            b"\xFF\xFE\x00",
        ] {
            assert!(!is_valid_xmp(bad), "{bad:?}");
        }
    }

    #[test]
    fn validates_many_attributes_and_rejects_trailing_duplicate() {
        use std::fmt::Write as _;

        let mut xml = String::from("<x:xmpmeta");
        for i in 0..20_000 {
            let _ = write!(xml, " a{i}=\"1\"");
        }
        let valid = format!("{xml}/>");
        assert!(is_valid_xmp(valid.as_bytes()));

        let dup = format!("{xml} a0=\"2\"/>");
        assert!(!is_valid_xmp(dup.as_bytes()));
    }
}
