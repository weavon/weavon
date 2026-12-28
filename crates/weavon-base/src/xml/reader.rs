use super::*;

/// The name of the XML declaration. XML reserves it in each letter case.
const DECLARATION: &str = "xml";

fn entity(s: &str) -> Result<char> {
    match s {
        "amp" => Ok('&'),
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "quot" => Ok('"'),
        "apos" => Ok('\''),
        _ => {
            let (digits, base) = if let Some(hex) = s.strip_prefix("#x") {
                (hex, 16)
            } else {
                (s.strip_prefix('#').ok_or(InvalidReference)?, 10)
            };
            if digits.starts_with('+') {
                return Err(InvalidReference);
            }
            let n = u32::from_str_radix(digits, base).map_err(|_| InvalidReference)?;
            char::from_u32(n)
                .filter(|&c| is_char(c))
                .ok_or(InvalidCharacter)
        }
    }
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum TextMode {
    Literal,
    Content,
    Attribute,
}

fn decode<'a>(raw: &'a str, mode: TextMode, fuel: &mut Fuel) -> Result<Cow<'a, str>> {
    let mut buf = BoundedBuf::new();
    let mut rest = raw;
    let mut run = rest;
    while let Some(c) = rest.chars().next() {
        if !is_char(c) {
            return Err(InvalidCharacter);
        }
        let tail = &rest[c.len_utf8()..];
        let (value, next) = match c {
            '\r' => (
                if mode == TextMode::Attribute {
                    ' '
                } else {
                    '\n'
                },
                tail.strip_prefix('\n').unwrap_or(tail),
            ),
            '\n' | '\t' if mode == TextMode::Attribute => (' ', tail),
            '<' if mode == TextMode::Attribute => return Err(Syntax),
            '&' if mode != TextMode::Literal => {
                let (name, after) = tail.split_once(';').ok_or(InvalidReference)?;
                (entity(name)?, after)
            }
            _ => {
                rest = tail;
                continue;
            }
        };
        buf.extend_from_slice(&run.as_bytes()[..run.len() - rest.len()], fuel)?;
        buf.extend_from_slice(value.encode_utf8(&mut [0; 4]).as_bytes(), fuel)?;
        rest = next;
        run = rest;
    }
    if buf.is_empty() {
        return Ok(Cow::Borrowed(raw));
    }
    buf.extend_from_slice(run.as_bytes(), fuel)?;
    Ok(Cow::Owned(
        String::from_utf8(buf.into_vec()).map_err(|_| InvalidCharacter)?,
    ))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase {
    Initial,
    Prolog,
    Content,
    Epilog,
    Done,
}

/// Reads one UTF-8 XML document. Read to the end to check the closing tags and
/// the input after the root element.
///
/// The reader compares attribute names as text, with their prefixes. A caller
/// that uses XML Namespaces 1.0 must resolve the prefixes, and reject two
/// attributes with the same namespace URI and local name.
pub struct XmlReader<'a, 'f> {
    rest: &'a str,
    fuel: &'f mut Fuel,
    open: BoundedVec<&'a str>,
    phase: Phase,
}

impl<'a, 'f> XmlReader<'a, 'f> {
    /// Returns a reader of `input`. It skips a byte order mark.
    pub fn new(input: &'a str, fuel: &'f mut Fuel) -> Self {
        Self {
            rest: input.strip_prefix('\u{feff}').unwrap_or(input),
            fuel,
            open: BoundedVec::new(),
            phase: Phase::Initial,
        }
    }

    fn consume(&mut self, token: &str) -> Result<bool> {
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.fuel.step(token.len())?;
            self.rest = rest;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn scan(&mut self, accept: impl Fn(char) -> bool) -> Result<&'a str> {
        let start = self.rest;
        while let Some(c) = self.rest.chars().next() {
            if !accept(c) {
                break;
            }
            self.fuel.step(c.len_utf8())?;
            self.rest = &self.rest[c.len_utf8()..];
        }
        Ok(&start[..start.len() - self.rest.len()])
    }

    fn whitespace(&mut self) -> Result<bool> {
        Ok(!self
            .scan(|c| u8::try_from(c).is_ok_and(is_space))?
            .is_empty())
    }

    fn name(&mut self) -> Result<&'a str> {
        if !self.rest.chars().next().is_some_and(is_name_start) {
            return Err(InvalidName);
        }
        self.scan(is_name_char)
    }

    fn until(&mut self, delimiter: &str) -> Result<&'a str> {
        let start = self.rest;
        while !self.rest.starts_with(delimiter) {
            let c = self.rest.chars().next().ok_or(Syntax)?;
            self.fuel.step(c.len_utf8())?;
            self.rest = &self.rest[c.len_utf8()..];
        }
        let n = start.len() - self.rest.len();
        self.consume(delimiter)?;
        Ok(&start[..n])
    }

    fn assignment(&mut self) -> Result<&'a str> {
        self.whitespace()?;
        if !self.consume("=")? {
            return Err(Syntax);
        }
        self.whitespace()?;
        if self.consume("\"")? {
            self.until("\"")
        } else if self.consume("'")? {
            self.until("'")
        } else {
            Err(Syntax)
        }
    }

    fn declaration(&mut self) -> Result<XmlEvent<'a>> {
        if !self.whitespace()? || self.name()? != "version" || self.assignment()? != "1.0" {
            return Err(InvalidDeclaration);
        }
        let mut standalone = None;
        let mut encoding = false;
        loop {
            let gap = self.whitespace()?;
            if self.consume("?>")? {
                break;
            }
            if !gap || standalone.is_some() {
                return Err(InvalidDeclaration);
            }
            match self.name()? {
                "encoding" if !encoding => {
                    if !self.assignment()?.eq_ignore_ascii_case("UTF-8") {
                        return Err(InvalidDeclaration);
                    }
                    encoding = true;
                }
                "standalone" => {
                    standalone = Some(match self.assignment()? {
                        "yes" => true,
                        "no" => false,
                        _ => return Err(InvalidDeclaration),
                    })
                }
                _ => return Err(InvalidDeclaration),
            }
        }
        Ok(XmlEvent::Declaration { standalone })
    }

    fn instruction(&mut self, initial: bool) -> Result<XmlEvent<'a>> {
        let target = self.name()?;
        if target.eq_ignore_ascii_case(DECLARATION) {
            if !initial || target != DECLARATION {
                return Err(InvalidDeclaration);
            }
            return self.declaration();
        }
        let raw = if self.consume("?>")? {
            ""
        } else if self.whitespace()? {
            self.until("?>")?
        } else {
            return Err(Syntax);
        };
        let data = decode(raw, TextMode::Literal, self.fuel)?;
        Ok(XmlEvent::ProcessingInstruction { target, data })
    }

    fn start(&mut self) -> Result<XmlEvent<'a>> {
        if self.phase == Phase::Epilog {
            return Err(MultipleRoots);
        }
        self.fuel.check_depth(self.open.len() + 1)?;
        let name = self.name()?;
        let mut attrs = BoundedVec::new();
        let empty = loop {
            let gap = self.whitespace()?;
            if self.consume("/>")? {
                break true;
            }
            if self.consume(">")? {
                break false;
            }
            if !gap {
                return Err(Syntax);
            }
            let name = self.name()?;
            let value = decode(self.assignment()?, TextMode::Attribute, self.fuel)?;
            attrs.push(XmlAttribute { name, value }, self.fuel)?;
        };
        if !self.fuel.sort_unique(&mut attrs, |a| a.name)? {
            return Err(DuplicateAttribute);
        }
        if !empty {
            self.open.push(name, self.fuel)?;
        }
        self.phase = if self.open.is_empty() {
            Phase::Epilog
        } else {
            Phase::Content
        };
        Ok(XmlEvent::Start {
            name,
            attributes: attrs.into_vec(),
            empty,
        })
    }

    fn end(&mut self) -> Result<XmlEvent<'a>> {
        let name = self.name()?;
        self.whitespace()?;
        if !self.consume(">")? {
            return Err(Syntax);
        }
        if self.open.pop() != Some(name) {
            return Err(MismatchedTag);
        }
        if self.open.is_empty() {
            self.phase = Phase::Epilog;
        }
        Ok(XmlEvent::End(name))
    }

    fn event(&mut self) -> Result<Option<XmlEvent<'a>>> {
        let initial = self.phase == Phase::Initial;
        if initial {
            self.phase = Phase::Prolog;
        }
        let gap = if self.phase != Phase::Content {
            self.whitespace()?
        } else {
            false
        };
        if self.rest.is_empty() {
            return match self.phase {
                Phase::Epilog => Ok(None),
                Phase::Content => Err(UnclosedTag),
                _ => Err(MissingRoot),
            };
        }
        let event = if self.consume("<!--")? {
            let raw = self.until("-->")?;
            check_comment(raw)?;
            XmlEvent::Comment(decode(raw, TextMode::Literal, self.fuel)?)
        } else if self.consume("<![CDATA[")? {
            if self.phase != Phase::Content {
                return Err(Syntax);
            }
            let raw = self.until("]]>")?;
            XmlEvent::Cdata(decode(raw, TextMode::Literal, self.fuel)?)
        } else if self.consume("<!")? {
            return Err(ForbiddenDeclaration);
        } else if self.consume("<?")? {
            self.instruction(initial && !gap)?
        } else if self.consume("</")? {
            self.end()?
        } else if self.consume("<")? {
            self.start()?
        } else {
            if self.phase != Phase::Content {
                return Err(Syntax);
            }
            let raw = self.scan(|c| c != '<')?;
            if raw.contains("]]>") {
                return Err(Syntax);
            }
            XmlEvent::Text(decode(raw, TextMode::Content, self.fuel)?)
        };
        Ok(Some(event))
    }

    /// Returns the next event, or `None` at the end. The first error ends the
    /// document.
    pub fn read_event(&mut self) -> Result<Option<XmlEvent<'a>>> {
        if self.phase == Phase::Done {
            return Ok(None);
        }
        let event = self.event();
        if !matches!(event, Ok(Some(_))) {
            self.phase = Phase::Done;
        }
        event
    }
}

impl<'a> Iterator for XmlReader<'a, '_> {
    type Item = Result<XmlEvent<'a>>;
    fn next(&mut self) -> Option<Self::Item> {
        self.read_event().transpose()
    }
}
