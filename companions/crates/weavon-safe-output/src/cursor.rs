use weavon_base::{BoundedVec, BudgetError, Fuel};

pub(crate) enum Error {
    Syntax(usize),
    Budget(BudgetError),
}

impl From<BudgetError> for Error {
    fn from(b: BudgetError) -> Self {
        Self::Budget(b)
    }
}

impl Error {
    pub fn at(self, start: usize, stored: bool) -> Self {
        match self {
            Self::Syntax(n) if stored => Self::Syntax(start + n),
            Self::Syntax(_) => Self::Syntax(start),
            e => e,
        }
    }
}

pub(crate) type Parse<T> = Result<T, Error>;

pub(crate) fn ensure(ok: bool, at: usize) -> Parse<()> {
    if ok { Ok(()) } else { Err(Error::Syntax(at)) }
}

pub(crate) fn filled<T: Copy>(value: T, len: usize, fuel: &mut Fuel) -> Parse<BoundedVec<T>> {
    let mut out = BoundedVec::new();
    out.try_reserve_exact(len, fuel)?;
    for _ in 0..len {
        out.push(value, fuel)?;
    }
    Ok(out)
}

#[derive(Clone, Copy)]
pub(crate) struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    pub fn within(data: &'a [u8], pos: usize, end: usize) -> Parse<Self> {
        let window = data.get(..end).filter(|d| pos <= d.len());
        let data = window.ok_or(Error::Syntax(pos.min(data.len())))?;
        Ok(Self { data, pos })
    }
    pub fn pos(&self) -> usize {
        self.pos
    }
    pub fn rest(&self) -> &'a [u8] {
        self.data.get(self.pos..).unwrap_or_default()
    }
    pub fn since(&self, start: usize) -> Parse<&'a [u8]> {
        self.data.get(start..self.pos).ok_or(self.err())
    }
    pub fn span(&self, start: usize) -> Parse<Self> {
        Self::within(self.data, start, self.pos)
    }
    pub fn err(&self) -> Error {
        Error::Syntax(self.pos)
    }
    pub fn require(&self, ok: bool) -> Parse<()> {
        ensure(ok, self.pos)
    }
    pub fn take(&mut self, n: usize) -> Parse<&'a [u8]> {
        let chunk = self.rest().get(..n);
        let chunk = chunk.ok_or(Error::Syntax(self.data.len()))?;
        self.pos += n;
        Ok(chunk)
    }
    pub fn run(&mut self, keep: impl Fn(u8) -> bool) -> &'a [u8] {
        let rest = self.rest();
        let len = rest.iter().take_while(|b| keep(**b)).count();
        self.pos += len;
        rest.get(..len).unwrap_or_default()
    }
    pub fn split(&mut self, n: usize) -> Parse<Self> {
        let start = self.pos;
        self.take(n)?;
        self.span(start)
    }
    pub fn array<const N: usize>(&mut self) -> Parse<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| self.err())
    }
    pub fn byte(&mut self) -> Parse<u8> {
        let [n] = self.array()?;
        Ok(n)
    }
    pub fn be16(&mut self) -> Parse<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }
    pub fn le16(&mut self) -> Parse<u16> {
        Ok(u16::from_le_bytes(self.array()?))
    }
    pub fn be32(&mut self) -> Parse<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }
    pub fn le32(&mut self) -> Parse<u32> {
        Ok(u32::from_le_bytes(self.array()?))
    }
    pub fn literal(&mut self, s: &[u8]) -> Parse<()> {
        for b in s {
            ensure(self.rest().first() == Some(b), self.pos())?;
            self.take(1)?;
        }
        Ok(())
    }
    pub fn eat(&mut self, s: &[u8]) -> bool {
        self.rest().starts_with(s) && self.take(s.len()).is_ok()
    }
}
