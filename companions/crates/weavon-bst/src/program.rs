use super::*;

macro_rules! builtins {
    ($($name:literal => $variant:ident),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub(crate) enum Primitive { $($variant),+ }

        impl Primitive {
            fn parse(s: &str) -> Option<Self> {
                $(if s.eq_ignore_ascii_case($name) {return Some(Self::$variant);})+
                None
            }
            pub(crate) fn name(self) -> &'static str {
                match self { $(Self::$variant => $name),+ }
            }
        }
    };
}

builtins! {
    ">"=>Gt,"<"=>Lt,"="=>Eq,"+"=>Add,"-"=>Sub,"*"=>Concat,":="=>Assign,
    "add.period$"=>Period,"call.type$"=>Dispatch,"change.case$"=>Case,
    "chr.to.int$"=>Code,"cite$"=>Cite,"duplicate$"=>Duplicate,"empty$"=>Empty,
    "format.name$"=>Name,"if$"=>If,"int.to.chr$"=>Char,"int.to.str$"=>Decimal,
    "missing$"=>Missing,"newline$"=>Newline,"num.names$"=>Count,
    "pop$"=>Pop,"preamble$"=>Preamble,"purify$"=>Purify,"quote$"=>Quote,
    "skip$"=>Skip,"stack$"=>Stack,"substring$"=>Substring,"swap$"=>Swap,
    "text.length$"=>Length,"text.prefix$"=>Prefix,"top$"=>Top,"type$"=>Type,
    "warning$"=>Warning,"while$"=>While,"width$"=>Width,"write$"=>Write,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Number,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FnRef {
    Builtin(Primitive),
    Body(usize),
    Field(usize),
    Global(usize),
    Local(usize),
    Limit(i32),
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Op<'a> {
    Int(i32),
    Str(&'a str),
    Quote(FnRef),
    Call(FnRef),
    Block(usize),
    Return,
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum Command {
    DefaultType(usize),
    Execute(FnRef),
    Iterate(FnRef, bool),
    Sort,
}

#[derive(Debug)]
pub struct BstProgram<'a> {
    pub(crate) code: BoundedVec<Op<'a>>,
    pub(crate) commands: BoundedVec<Command>,
    names: BoundedVec<(&'a str, FnRef)>,
    pub(crate) fields: BoundedVec<&'a str>,
    pub(crate) globals: BoundedVec<Kind>,
    pub(crate) locals: BoundedVec<Kind>,
    read_end: usize,
    pub(crate) macros: BoundedVec<(&'a str, &'a str)>,
}

impl<'a> BstProgram<'a> {
    pub fn parse(source: &'a str, f: &mut Fuel) -> Result<Self> {
        f.step(source.len())?;
        scoped(f, |f| {
            Parser {
                source,
                pos: 0,
                p: Self {
                    code: BoundedVec::new(),
                    commands: BoundedVec::new(),
                    names: BoundedVec::new(),
                    fields: BoundedVec::new(),
                    globals: BoundedVec::new(),
                    locals: BoundedVec::new(),
                    read_end: 0,
                    macros: BoundedVec::new(),
                },
            }
            .parse(f)
        })
    }

    pub fn parse_bib(&self, source: &str, f: &mut Fuel) -> Result<Database> {
        input::read_bib(source, &self.macros, false, f)
    }

    pub(crate) fn handler(&self, name: &str, f: &mut Fuel) -> Result<Option<usize>> {
        Ok(match self.lookup(name, f)? {
            Some(FnRef::Body(start)) if start < self.read_end => Some(start),
            _ => None,
        })
    }

    fn lookup(&self, name: &str, f: &mut Fuel) -> Result<Option<FnRef>> {
        f.step(name.len() + 1)?;
        if let Some(op) = Primitive::parse(name) {
            return Ok(Some(FnRef::Builtin(op)));
        }
        for &(key, id) in self.names.iter().rev() {
            if equal(key, name, f)? {
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    pub(crate) fn name(&self, id: FnRef, f: &mut Fuel) -> Result<&str> {
        if let FnRef::Builtin(op) = id {
            return Ok(op.name());
        }
        for &(key, item) in self.names.iter() {
            f.step(1)?;
            if id == item {
                return Ok(key);
            }
        }
        Ok("anonymous")
    }
}

#[derive(PartialEq)]
enum Phase {
    Initial,
    Standalone,
    Entry,
    Read,
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    p: BstProgram<'a>,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        &self.source[self.pos..]
    }

    fn peek(&mut self) -> Option<u8> {
        loop {
            self.pos = self.source.len() - self.rest().trim_start().len();
            if !self.rest().starts_with('%') {
                return self.rest().bytes().next();
            }
            self.pos += self.rest().find('\n').map_or(self.rest().len(), |x| x + 1);
        }
    }

    fn require(&mut self, b: u8) -> Result<()> {
        if self.peek() != Some(b) {
            return Err(Error::Bst(self.pos));
        }
        self.pos += 1;
        Ok(())
    }

    fn token(&mut self) -> Result<&'a str> {
        self.peek();
        let len = self
            .rest()
            .split_once(|c: char| c.is_whitespace() || "{}\"'%#,".contains(c))
            .map_or(self.rest().len(), |(word, _)| word.len());
        if len == 0 {
            return Err(Error::Bst(self.pos));
        }
        let s = &self.rest()[..len];
        self.pos += len;
        Ok(s)
    }

    fn ident(&mut self) -> Result<&'a str> {
        let s = self.token()?;
        if s.as_bytes()[0].is_ascii_digit() {
            return Err(Error::Bst(self.pos - s.len()));
        }
        Ok(s)
    }

    fn group(&mut self) -> Result<&'a str> {
        self.require(b'{')?;
        let name = self.ident()?;
        self.require(b'}')?;
        Ok(name)
    }

    fn literal(&mut self) -> Result<&'a str> {
        self.require(b'"')?;
        let end = self
            .rest()
            .find(['"', '\r', '\n'])
            .ok_or(Error::Bst(self.pos))?;
        let part = &self.rest()[..end];
        self.pos += end;
        if !self.rest().starts_with('"') {
            return Err(Error::Bst(self.pos));
        }
        self.pos += 1;
        Ok(part)
    }

    fn define(&mut self, name: &'a str, id: FnRef, f: &mut Fuel) -> Result<()> {
        if self.p.lookup(name, f)?.is_some() {
            return Err(Error::Bst(self.pos));
        }
        self.p.names.push((name, id), f)?;
        Ok(())
    }

    fn declarations(&mut self, kind: Option<Kind>, local: bool, f: &mut Fuel) -> Result<()> {
        self.require(b'{')?;
        while self.peek() != Some(b'}') {
            f.step(1)?;
            let name = self.ident()?;
            let symbol = if let Some(k) = kind {
                if local {
                    self.p.locals.push(k, f)?;
                    FnRef::Local(self.p.locals.len() - 1)
                } else {
                    self.p.globals.push(k, f)?;
                    FnRef::Global(self.p.globals.len() - 1)
                }
            } else {
                self.p.fields.push(name, f)?;
                FnRef::Field(self.p.fields.len() - 1)
            };
            self.define(name, symbol, f)?;
        }
        self.pos += 1;
        Ok(())
    }

    fn function(&mut self, f: &mut Fuel) -> Result<()> {
        let name = self.group()?;
        let body = self.p.code.len();
        self.require(b'{')?;
        f.enter()?;
        let mut blocks = BoundedVec::<usize>::new();
        loop {
            f.step(1)?;
            let op = match self.peek().ok_or(Error::Bst(self.pos))? {
                b'}' => {
                    self.pos += 1;
                    f.leave()?;
                    self.p.code.push(Op::Return, f)?;
                    if let Some(start) = blocks.pop() {
                        self.p.code[start] = Op::Block(self.p.code.len());
                        continue;
                    }
                    self.define(name, FnRef::Body(body), f)?;
                    if name.eq_ignore_ascii_case("default.type") {
                        self.p.commands.push(Command::DefaultType(body), f)?;
                    }
                    return Ok(());
                }
                b'{' => {
                    self.pos += 1;
                    f.enter()?;
                    blocks.push(self.p.code.len(), f)?;
                    Op::Block(0)
                }
                b'"' => Op::Str(self.literal()?),
                b'#' => {
                    self.pos += 1;
                    let number = self.token()?;
                    if number.starts_with('+') {
                        return Err(Error::Bst(self.pos - number.len()));
                    }
                    Op::Int(number.parse().map_err(|_| Error::Bst(self.pos))?)
                }
                c => {
                    let quote = c == b'\'';
                    if quote {
                        self.pos += 1;
                    }
                    let pos = self.pos;
                    let s = self.ident()?;
                    let sym = self.p.lookup(s, f)?.ok_or(Error::Undefined(pos))?;
                    if quote { Op::Quote(sym) } else { Op::Call(sym) }
                }
            };
            self.p.code.push(op, f)?;
        }
    }

    fn command_target(&mut self, pos: usize, f: &mut Fuel) -> Result<FnRef> {
        let name = self.group()?;
        self.p.lookup(name, f)?.ok_or(Error::Undefined(pos))
    }

    fn parse(mut self, f: &mut Fuel) -> Result<BstProgram<'a>> {
        self.p.locals.push(Kind::Text, f)?;
        self.p.fields.push("crossref", f)?;
        self.define("crossref", FnRef::Field(0), f)?;
        self.define("sort.key$", FnRef::Local(0), f)?;
        self.define("entry.max$", FnRef::Limit(500), f)?;
        self.define("global.max$", FnRef::Limit(200000), f)?;
        let mut phase = Phase::Initial;
        while self.peek().is_some() {
            let pos = self.pos;
            let cmd = self.ident()?;
            f.step(1)?;
            if cmd.eq_ignore_ascii_case("entry") && phase == Phase::Initial {
                self.declarations(None, true, f)?;
                self.declarations(Some(Kind::Number), true, f)?;
                self.declarations(Some(Kind::Text), true, f)?;
                phase = Phase::Entry;
            } else if cmd.eq_ignore_ascii_case("strings") {
                self.declarations(Some(Kind::Text), false, f)?;
            } else if cmd.eq_ignore_ascii_case("integers") {
                self.declarations(Some(Kind::Number), false, f)?;
            } else if cmd.eq_ignore_ascii_case("macro") && phase != Phase::Read {
                let name = self.group()?;
                self.require(b'{')?;
                let value = self.literal()?;
                self.require(b'}')?;
                for &(other, _) in self.p.macros.iter() {
                    if equal(name, other, f)? {
                        return Err(Error::Bst(pos));
                    }
                }
                self.p.macros.push((name, value), f)?;
            } else if cmd.eq_ignore_ascii_case("function") {
                self.function(f)?;
            } else if cmd.eq_ignore_ascii_case("read") && phase == Phase::Entry {
                self.p.read_end = self.p.code.len();
                phase = Phase::Read;
            } else if cmd.eq_ignore_ascii_case("sort") && phase == Phase::Read {
                self.p.commands.push(Command::Sort, f)?;
            } else if cmd.eq_ignore_ascii_case("execute") && phase != Phase::Entry {
                if phase == Phase::Initial {
                    phase = Phase::Standalone;
                }
                let id = self.command_target(pos, f)?;
                self.p.commands.push(Command::Execute(id), f)?;
            } else if phase == Phase::Read
                && (cmd.eq_ignore_ascii_case("iterate") || cmd.eq_ignore_ascii_case("reverse"))
            {
                let id = self.command_target(pos, f)?;
                self.p
                    .commands
                    .push(Command::Iterate(id, cmd.eq_ignore_ascii_case("reverse")), f)?;
            } else {
                return Err(Error::Bst(pos));
            }
        }
        Ok(self.p)
    }
}
