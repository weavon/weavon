use super::*;
use core::ops::Range;

fn valid_name(name: &str, fuel: &mut Fuel) -> Result<()> {
    fuel.step(name.len())?;
    let mut chars = name.chars();
    if !chars.next().is_some_and(is_name_start) || !chars.all(is_name_char) {
        return Err(InvalidName);
    }
    Ok(())
}

fn literal_char(c: char) -> bool {
    c != '\r' && is_char(c)
}

/// Writes one UTF-8 XML document. After an error, [`finish`](Self::finish)
/// returns that error.
pub struct XmlWriter<'f> {
    fuel: &'f mut Fuel,
    out: BoundedBuf,
    open: BoundedVec<Range<usize>>,
    root: bool,
    failure: Option<XmlError>,
}

impl<'f> XmlWriter<'f> {
    /// Returns a writer of an empty document.
    pub fn new(fuel: &'f mut Fuel) -> Self {
        Self {
            fuel,
            out: BoundedBuf::new(),
            open: BoundedVec::new(),
            root: false,
            failure: None,
        }
    }

    fn write(&mut self, action: impl FnOnce(&mut Self) -> Result<()>) -> Result<()> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        let result = self
            .fuel
            .step(1)
            .map_err(XmlError::from)
            .and_then(|()| action(self));
        self.failure = result.err();
        result
    }

    fn put(&mut self, s: &str) -> Result<()> {
        self.out.extend_from_slice(s.as_bytes(), self.fuel)?;
        Ok(())
    }

    fn put_escaped(&mut self, s: &str, attribute: bool) -> Result<()> {
        self.fuel.step(s.len())?;
        let mut start = 0;
        for (i, c) in s.char_indices() {
            let replacement = match c {
                '&' => "&amp;",
                '<' => "&lt;",
                '>' => "&gt;",
                '"' if attribute => "&quot;",
                '\t' if attribute => "&#9;",
                '\n' if attribute => "&#10;",
                '\r' => "&#13;",
                _ if is_char(c) => continue,
                _ => return Err(InvalidCharacter),
            };
            self.put(&s[start..i])?;
            self.put(replacement)?;
            start = i + 1;
        }
        self.put(&s[start..])
    }

    fn element(&mut self, name: &str, attrs: &[(&str, &str)], empty: bool) -> Result<()> {
        if self.open.is_empty() && self.root {
            return Err(MultipleRoots);
        }
        self.fuel.check_depth(self.open.len() + 1)?;
        valid_name(name, self.fuel)?;
        self.fuel.step(attrs.len())?;
        let mut sorted = BoundedVec::new();
        sorted.extend_from_slice(attrs, self.fuel)?;
        for &(key, _) in sorted.iter() {
            valid_name(key, self.fuel)?;
        }
        if !self.fuel.sort_unique(&mut sorted, |a| a.0)? {
            return Err(DuplicateAttribute);
        }
        self.put("<")?;
        let start = self.out.len();
        self.put(name)?;
        if !empty {
            self.open.push(start..self.out.len(), self.fuel)?;
        }
        for &(key, value) in sorted.iter() {
            self.put(" ")?;
            self.put(key)?;
            self.put("=\"")?;
            self.put_escaped(value, true)?;
            self.put("\"")?;
        }
        self.root = true;
        self.put(if empty { "/>" } else { ">" })
    }

    /// Writes a start tag. The attributes get the order of their names.
    pub fn start(&mut self, name: &str, attrs: &[(&str, &str)]) -> Result<()> {
        self.write(|w| w.element(name, attrs, false))
    }

    /// Writes an empty element. The attributes get the order of their names.
    pub fn empty(&mut self, name: &str, attrs: &[(&str, &str)]) -> Result<()> {
        self.write(|w| w.element(name, attrs, true))
    }

    /// Writes the end tag of the open element `name`.
    pub fn end(&mut self, name: &str) -> Result<()> {
        self.write(|w| {
            w.fuel.step(name.len())?;
            let range = w.open.pop().ok_or(MismatchedTag)?;
            if &w.out[range] != name.as_bytes() {
                return Err(MismatchedTag);
            }
            w.put("</")?;
            w.put(name)?;
            w.put(">")
        })
    }

    /// Writes character data with the escapes that it needs.
    pub fn text(&mut self, s: &str) -> Result<()> {
        self.write(|w| {
            if w.open.is_empty() {
                return Err(Syntax);
            }
            w.put_escaped(s, false)
        })
    }

    /// Writes a comment. A carriage return gives [`XmlError::InvalidCharacter`],
    /// because an XML reader changes it to a line feed.
    pub fn comment(&mut self, s: &str) -> Result<()> {
        self.write(|w| {
            w.fuel.step(s.len())?;
            check_comment(s)?;
            if !s.chars().all(literal_char) {
                return Err(InvalidCharacter);
            }
            w.put("<!--")?;
            w.put(s)?;
            w.put("-->")
        })
    }

    /// Writes a CDATA section. A carriage return gives
    /// [`XmlError::InvalidCharacter`], because an XML reader changes it to a
    /// line feed. [`text`](Self::text) keeps it.
    pub fn cdata(&mut self, s: &str) -> Result<()> {
        self.write(|w| {
            w.fuel.step(s.len())?;
            if w.open.is_empty() || s.contains("]]>") {
                return Err(Syntax);
            }
            if !s.chars().all(literal_char) {
                return Err(InvalidCharacter);
            }
            w.put("<![CDATA[")?;
            w.put(s)?;
            w.put("]]>")
        })
    }

    /// Returns the document. It has one root element with an end tag.
    pub fn finish(self) -> Result<String> {
        if let Some(e) = self.failure {
            return Err(e);
        }
        if !self.root {
            return Err(MissingRoot);
        }
        if !self.open.is_empty() {
            return Err(UnclosedTag);
        }
        String::from_utf8(self.out.into_vec()).map_err(|_| InvalidCharacter)
    }
}
