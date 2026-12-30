use super::{BudgetExceeded, InvalidPdf, Result, UnsupportedPdf};
use crate::geometry::{MAX_DEPTH, MAX_TEXT};

#[derive(Debug)]
pub(super) enum Token<'a> {
    Number(f64),
    Text(Vec<u8>),
    Word(&'a str),
}
impl<'a> Token<'a> {
    pub fn number(&self) -> Result<f64> {
        match self {
            Self::Number(n) => Ok(*n),
            _ => Err(InvalidPdf),
        }
    }
    pub fn word(&self) -> Option<&'a str> {
        match self {
            Self::Word(w) => Some(*w),
            _ => None,
        }
    }
    pub fn integer(&self) -> Option<usize> {
        match self {
            Self::Number(n) if (0.0..=1e9).contains(n) && n.fract() == 0. => Some(*n as usize),
            _ => None,
        }
    }
}
pub(super) struct Lexer<'a> {
    pub data: &'a [u8],
    pub pos: usize,
    pub left: usize,
}
fn white(c: u8) -> bool {
    c == 0 || c.is_ascii_whitespace()
}
impl<'a> Lexer<'a> {
    fn take(&mut self) -> Result<u8> {
        let c = self.data.get(self.pos).copied().ok_or(InvalidPdf)?;
        self.pos += 1;
        Ok(c)
    }
    fn literal(&mut self) -> Result<Vec<u8>> {
        let mut depth = 1;
        let mut out = Vec::new();
        loop {
            let c = match self.take()? {
                b'(' => {
                    depth += 1;
                    if depth > MAX_DEPTH {
                        return Err(BudgetExceeded);
                    }
                    b'('
                }
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok(out);
                    }
                    b')'
                }
                b'\\' => match self.take()? {
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'b' => 8,
                    b'f' => 12,
                    b'\n' => continue,
                    b'\r' => {
                        if self.data.get(self.pos) == Some(&b'\n') {
                            self.pos += 1
                        }
                        continue;
                    }
                    d @ b'0'..=b'7' => {
                        let mut v = d - b'0';
                        for _ in 0..2 {
                            if matches!(self.data.get(self.pos), Some(b'0'..=b'7')) {
                                v = v.wrapping_mul(8) + (self.take()? - b'0')
                            } else {
                                break;
                            }
                        }
                        v
                    }
                    d => d,
                },
                d => d,
            };
            if out.len() >= MAX_TEXT * 2 {
                return Err(BudgetExceeded);
            }
            out.push(c)
        }
    }
    fn hex(&mut self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let mut high = None;
        loop {
            let c = self.take()?;
            if c == b'>' {
                if let Some(d) = high {
                    out.push(d * 16)
                }
                return Ok(out);
            }
            if white(c) {
                continue;
            }
            let n = char::from(c).to_digit(16).ok_or(InvalidPdf)? as u8;
            if let Some(d) = high.take() {
                out.push(d * 16 + n)
            } else {
                high = Some(n)
            }
            if out.len() > MAX_TEXT * 2 {
                return Err(BudgetExceeded);
            }
        }
    }
    pub fn required(&mut self) -> Result<Token<'a>> {
        self.next()?.ok_or(InvalidPdf)
    }
    pub fn require(&mut self, word: &str) -> Result<()> {
        if self.required()?.word() != Some(word) {
            return Err(InvalidPdf);
        }
        Ok(())
    }
    pub fn integer(&mut self) -> Result<usize> {
        self.required()?.integer().ok_or(InvalidPdf)
    }
    pub fn next(&mut self) -> Result<Option<Token<'a>>> {
        while let Some(&c) = self.data.get(self.pos) {
            if white(c) {
                self.pos += 1;
                continue;
            }
            if c == b'%' {
                while self
                    .data
                    .get(self.pos)
                    .is_some_and(|b| !matches!(b, b'\r' | b'\n'))
                {
                    self.pos += 1
                }
                continue;
            }
            break;
        }
        if self.pos == self.data.len() {
            return Ok(None);
        }
        self.left = self.left.checked_sub(1).ok_or(BudgetExceeded)?;
        let start = self.pos;
        let c = self.take()?;
        match c {
            b'(' => return Ok(Some(Token::Text(self.literal()?))),
            b'<' | b'>' if self.data.get(self.pos) == Some(&c) => self.pos += 1,
            b'<' => return Ok(Some(Token::Text(self.hex()?))),
            b'[' | b']' => {}
            b'>' | b')' => return Err(InvalidPdf),
            _ => {
                while let Some(&d) = self.data.get(self.pos) {
                    if white(d) || b"()<>[]/%".contains(&d) {
                        break;
                    }
                    self.pos += 1;
                }
            }
        }
        if self.pos - start > 2048 {
            return Err(BudgetExceeded);
        }
        let word = std::str::from_utf8(&self.data[start..self.pos]).map_err(|_| UnsupportedPdf)?;
        let token = if matches!(c, b'+' | b'-' | b'.' | b'0'..=b'9') {
            let n = word.parse::<f64>().map_err(|_| InvalidPdf)?;
            if !n.is_finite() {
                return Err(InvalidPdf);
            }
            Token::Number(n)
        } else {
            Token::Word(word)
        };
        Ok(Some(token))
    }
}
