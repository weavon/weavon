use crate::{
    rules::{Id, Since},
    *,
};
use weavon_base::BoundedVec;

/// The original Pandoc version. Its default represents an unknown version.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Source<'a> {
    pin: Option<&'a str>,
    version: [u32; 3],
}

impl<'a> Source<'a> {
    /// Parse a Pandoc 2.x or 3.1.x version, preserving the patch digits.
    pub fn parse(pin: &'a str) -> Result<Self> {
        let invalid = Error::Usage(UsageError::InvalidSource);
        if pin.len() > 64 {
            return Err(invalid);
        }
        let mut version = [0; 3];
        let mut count = 0;
        for (index, part) in pin.split('.').enumerate() {
            if !part.bytes().all(|b| b.is_ascii_digit()) {
                return Err(invalid);
            }
            let n = part.parse::<u32>().map_err(|_| invalid)?;
            if index < 3 {
                version[index] = n
            }
            count += 1;
        }
        if count < 2 || !matches!(version, [2, _, _] | [3, 1, _]) {
            return Err(invalid);
        }
        Ok(Self {
            pin: Some(pin),
            version,
        })
    }
    /// Return the supplied version string if present.
    pub fn pin(self) -> Option<&'a str> {
        self.pin
    }
    pub(crate) fn before(self, since: Since) -> bool {
        match since {
            Since::Pandoc(a, b, c) => {
                self.pin.is_some() && self.version < [a.into(), b.into(), c.into()]
            }
            _ => true,
        }
    }
    fn conditional(self, since: Since) -> bool {
        let Since::Pandoc(major, minor, patch) = since else {
            return false;
        };
        patch != 0
            && self.version[..2] == [u32::from(major), u32::from(minor)]
            && self.pin.is_some_and(|pin| pin.matches('.').count() == 1)
    }
}

/// One matched rule and its evidence.
#[derive(Debug, PartialEq, Eq)]
pub struct Finding {
    /// Identifier in the migration catalog.
    pub rule: Id,
    /// One-based line, or one for command arguments.
    pub line: usize,
    /// One-based character column or argument number.
    pub column: usize,
    /// The option or construct that matched.
    pub evidence: &'static str,
    /// Whether an unknown source patch can change this finding.
    pub conditional: bool,
    /// A proved rewrite. An empty string removes the option.
    pub replacement: Option<String>,
}

/// A local input for the host to resolve relative to the inspected file.
#[derive(Debug, PartialEq, Eq)]
pub struct Reference {
    /// The literal path as written.
    pub path: String,
    /// Parser to use on this input.
    pub kind: filter_scan::Script,
    /// Line of the referring option.
    pub line: usize,
    /// Column or argument number of the referring option.
    pub column: usize,
}

impl Reference {
    /// Inspect the bytes the host read for this reference.
    pub fn scan<'a>(
        &'a self,
        bytes: &[u8],
        source: Source<'a>,
        fuel: &mut Fuel,
    ) -> Result<Report<'a>> {
        filter_scan::scan(&self.path, bytes, self.kind, source, fuel)
    }
}

pub(crate) fn local(file: &str) -> bool {
    !file.is_empty()
        && !file.starts_with(['/', '\\', '~'])
        && !file.contains(':')
        && !file.split(['/', '\\']).any(|p| p == "..")
        && !file.chars().any(char::is_control)
}

/// The findings and local inputs of a single scan.
#[derive(Debug, PartialEq, Eq)]
pub struct Report<'a> {
    /// Name supplied by the caller.
    pub file: &'a str,
    /// Source version evidence used by the rules.
    pub source: Source<'a>,
    /// Matches ordered by physical position.
    pub findings: BoundedVec<Finding>,
    /// False when the scanner could not resolve part of the job.
    pub complete: bool,
    /// Local inputs to scan separately.
    pub references: BoundedVec<Reference>,
}

impl<'a> Report<'a> {
    pub(crate) fn new(file: &'a str, source: Source<'a>, fuel: &mut Fuel) -> Result<Self> {
        check_size(file.len(), fuel)?;
        if !local(file) {
            return Err(Error::InvalidInput);
        }
        Ok(Self {
            file,
            source,
            findings: BoundedVec::new(),
            complete: true,
            references: BoundedVec::new(),
        })
    }
    pub(crate) fn add(
        &mut self,
        rule: Id,
        at: (usize, usize),
        evidence: &'static str,
        replacement: Option<String>,
        fuel: &mut Fuel,
    ) -> Result<()> {
        if self.findings.len() >= MAX_FINDINGS {
            return Err(Error::TooManyFindings);
        }
        fuel.step(1)?;
        self.findings.push(
            Finding {
                rule,
                line: at.0,
                column: at.1,
                evidence,
                conditional: false,
                replacement,
            },
            fuel,
        )?;
        Ok(())
    }
    pub(crate) fn implicit(
        &mut self,
        id: Id,
        since: Since,
        at: (usize, usize),
        evidence: &'static str,
        fuel: &mut Fuel,
    ) -> Result<()> {
        if self.source.before(since) {
            self.add(id, at, evidence, None, fuel)?;
            if let Some(f) = self.findings.last_mut() {
                f.conditional = self.source.conditional(since);
            }
        }
        Ok(())
    }
    pub(crate) fn finish(mut self, fuel: &mut Fuel) -> Result<Self> {
        let count = self.findings.len();
        if count > 1 {
            fuel.step(count * (1 + count.ilog2() as usize))?;
            sort_findings(&mut self.findings);
        }
        Ok(self)
    }
    /// Return 0 for clean, 1 for findings or 2 for an incomplete scan.
    pub fn exit_code(&self) -> u8 {
        if self.complete {
            u8::from(!self.findings.is_empty())
        } else {
            2
        }
    }
    /// Render one line per finding plus any incomplete scan notice.
    #[inline(never)]
    pub fn human(&self, fuel: &mut Fuel) -> Result<String> {
        let mut out = Output::new(fuel);
        for f in self.findings.iter() {
            out.raw(self.file)?;
            out.raw(":")?;
            out.num(f.line)?;
            out.raw(":")?;
            out.num(f.column)?;
            out.raw(" [")?;
            out.raw(f.rule.name())?;
            out.raw("] ")?;
            if f.conditional {
                out.raw("Check the source patch. ")?;
            }
            out.raw(
                f.replacement
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| f.rule.rule().hint()),
            )?;
            out.raw("\n")?;
        }
        if !self.complete {
            out.raw(self.file)?;
            out.raw(": incomplete scan\n")?;
        }
        out.finish()
    }
    /// Serialize the report as versioned JSON.
    #[inline(never)]
    pub fn json(&self, fuel: &mut Fuel) -> Result<String> {
        let mut out = Output::new(fuel);
        out.raw("{\"complete\":")?;
        out.flag(self.complete)?;
        out.raw(",\"file\":")?;
        out.quote(self.file)?;
        out.raw(",\"findings\":[")?;
        for (n, f) in self.findings.iter().enumerate() {
            if n > 0 {
                out.raw(",")?;
            }
            let rule = f.rule.rule();
            out.raw("{\"column\":")?;
            out.num(f.column)?;
            out.raw(",\"conditional\":")?;
            out.flag(f.conditional)?;
            out.raw(",\"effect\":\"")?;
            out.raw(rule.effect.name())?;
            out.raw("\",\"evidence\":")?;
            out.quote(f.evidence)?;
            out.raw(",\"hint\":")?;
            out.quote(rule.hint())?;
            out.raw(",\"line\":")?;
            out.num(f.line)?;
            out.raw(",\"replacement\":")?;
            out.optional(f.replacement.as_deref())?;
            out.raw(",\"rule\":\"")?;
            out.raw(f.rule.name())?;
            out.raw("\"}")?;
        }
        out.raw("],\"from\":")?;
        out.optional(self.source.pin)?;
        out.raw(",\"schema\":\"weavon.migration\",\"version\":1}")?;
        out.finish()
    }
}

fn finding_lt(a: &Finding, b: &Finding) -> bool {
    (a.line, a.column, a.rule, a.evidence) < (b.line, b.column, b.rule, b.evidence)
}

#[inline(never)]
fn sort_findings(items: &mut [Finding]) {
    let n = items.len();
    let sift = |items: &mut [Finding], mut root: usize, end: usize| {
        while root * 2 + 1 < end {
            let mut child = root * 2 + 1;
            if child + 1 < end && finding_lt(&items[child], &items[child + 1]) {
                child += 1;
            }
            if !finding_lt(&items[root], &items[child]) {
                break;
            }
            items.swap(root, child);
            root = child;
        }
    };
    for start in (0..n / 2).rev() {
        sift(items, start, n);
    }
    for end in (1..n).rev() {
        items.swap(0, end);
        sift(items, 0, end);
    }
}

struct Output<'a> {
    buf: BoundedBuf,
    fuel: &'a mut Fuel,
}
impl<'a> Output<'a> {
    fn new(fuel: &'a mut Fuel) -> Self {
        Self {
            buf: BoundedBuf::new(),
            fuel,
        }
    }
    fn raw(&mut self, s: &str) -> Result<()> {
        self.fuel.step(s.len())?;
        self.buf.extend_from_slice(s.as_bytes(), self.fuel)?;
        Ok(())
    }
    fn flag(&mut self, b: bool) -> Result<()> {
        self.raw(if b { "true" } else { "false" })
    }
    fn num(&mut self, mut n: usize) -> Result<()> {
        let mut digits = [0u8; 20];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        let s = core::str::from_utf8(&digits[i..]).map_err(|_| Error::InvalidInput)?;
        self.raw(s)
    }
    fn optional(&mut self, s: Option<&str>) -> Result<()> {
        match s {
            Some(value) => self.quote(value),
            None => self.raw("null"),
        }
    }
    fn quote(&mut self, s: &str) -> Result<()> {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        self.raw("\"")?;
        for c in s.chars() {
            match c {
                '\\' => self.raw("\\\\")?,
                '"' => self.raw("\\\"")?,
                '\n' => self.raw("\\n")?,
                '\r' => self.raw("\\r")?,
                '\t' => self.raw("\\t")?,
                '\u{8}' => self.raw("\\b")?,
                '\u{c}' => self.raw("\\f")?,
                c if c < ' ' => {
                    let v = c as usize;
                    let esc = [b'\\', b'u', b'0', b'0', HEX[v >> 4], HEX[v & 0xf]];
                    let text = core::str::from_utf8(&esc).map_err(|_| Error::InvalidInput)?;
                    self.raw(text)?;
                }
                _ => self.raw(c.encode_utf8(&mut [0; 4]))?,
            }
        }
        self.raw("\"")
    }
    fn finish(self) -> Result<String> {
        String::from_utf8(self.buf.into_vec()).map_err(|_| Error::InvalidInput)
    }
}
