use super::*;
use crate::program::{Command, FnRef, Kind, Op, Primitive};

#[derive(Debug)]
pub struct Output {
    pub bbl: String,
    pub warnings: BoundedVec<String>,
    pub log: BoundedVec<String>,
    pub entries: usize,
}

pub struct BstVm<'a> {
    program: &'a BstProgram<'a>,
    pub min_crossrefs: usize,
}

impl<'a> BstVm<'a> {
    pub fn new(program: &'a BstProgram<'a>) -> Self {
        Self {
            program,
            min_crossrefs: 2,
        }
    }
    pub fn run(&self, aux: &Aux, source: &str, f: &mut Fuel) -> Result<Output> {
        let db = input::read_bib(source, &self.program.macros, aux.databases.len() > 1, f)?;
        self.run_parsed(aux, &db, f)
    }

    pub fn run_parsed(&self, aux: &Aux, db: &Database, f: &mut Fuel) -> Result<Output> {
        scoped(f, |f| {
            let mut warnings = BoundedVec::new();
            for message in db.warnings.iter() {
                warnings.push(copy(message, f)?, f)?;
            }
            let selected = db.select(aux, self.min_crossrefs, &mut warnings, f)?;
            let rows = rows(self.program, db, selected, f)?;
            let globals = variables(&self.program.globals, f)?;
            Machine {
                p: self.program,
                db,
                rows,
                globals,
                current: None,
                default_type: None,
                stack: BoundedVec::new(),
                frames: BoundedVec::new(),
                writer: text::Writer::default(),
                log: BoundedVec::new(),
                warnings,
                f,
            }
            .run()
        })
    }
}

enum Value {
    Int(i32),
    Str(String),
    Missing(usize),
    Quote(FnRef),
}

impl Value {
    fn duplicate(&self, f: &mut Fuel) -> Result<Self> {
        Ok(match self {
            Self::Int(n) => Self::Int(*n),
            Self::Str(s) => Self::Str(copy(s, f)?),
            Self::Quote(id) => Self::Quote(*id),
            Self::Missing(i) => Self::Missing(*i),
        })
    }
    fn string(&self) -> Result<&str> {
        if let Self::Str(s) = self {
            Ok(s)
        } else {
            Err(Error::WrongType)
        }
    }
}

fn variables(kinds: &[Kind], f: &mut Fuel) -> Result<BoundedVec<Value>> {
    let mut cells = BoundedVec::new();
    cells.try_reserve_exact(kinds.len(), f)?;
    for k in kinds {
        f.step(1)?;
        cells.push(
            match k {
                Kind::Number => Value::Int(0),
                Kind::Text => Value::Str(String::new()),
            },
            f,
        )?;
    }
    Ok(cells)
}

struct Row<'a> {
    cite: &'a str,
    kind: &'a str,
    fields: BoundedVec<Option<&'a str>>,
    locals: BoundedVec<Value>,
    handler: Option<usize>,
    order: usize,
}

impl Row<'_> {
    fn sort_key(&self) -> &str {
        if let Value::Str(s) = &self.locals[0] {
            s
        } else {
            ""
        }
    }
}

fn rows<'a>(
    p: &BstProgram<'_>,
    db: &'a Database,
    selected: input::Selection<'a>,
    f: &mut Fuel,
) -> Result<BoundedVec<Row<'a>>> {
    let mut visited = BoundedVec::new();
    visited.try_reserve_exact(db.entries().len(), f)?;
    for _ in db.entries() {
        f.step(1)?;
        visited.push(None, f)?;
    }
    let mut rows = BoundedVec::new();
    rows.try_reserve_exact(selected.order.len(), f)?;
    for &idx in selected.order.iter() {
        f.step(1)?;
        let entry = &db.entries()[idx];
        let mut fields = BoundedVec::new();
        fields.try_reserve_exact(p.fields.len(), f)?;
        for &name in p.fields.iter() {
            f.step(1)?;
            fields.push(entry.lookup(name, f)?, f)?;
        }
        let mut parent = fields[0].take();
        let parent_depth = f.depth();
        visited[idx] = Some(idx);
        scoped(f, |f| {
            while let Some(key) = parent {
                f.step(1)?;
                f.enter()?;
                let Some(i) = db.find(key, f)? else { break };
                if visited[i] == Some(idx) {
                    return Err(Error::CrossrefCycle);
                }
                visited[i] = Some(idx);
                let ancestor = &db.entries()[i];
                if f.depth() == parent_depth + 1 {
                    fields[0] = selected.keys[i];
                    for (field, &name) in fields.iter_mut().zip(p.fields.iter()).skip(1) {
                        f.step(1)?;
                        if field.is_none() {
                            *field = ancestor.lookup(name, f)?;
                        }
                    }
                }
                parent = ancestor.lookup("crossref", f)?;
            }
            Ok(())
        })?;
        let handler = p.handler(&entry.kind, f)?;
        rows.push(
            Row {
                cite: selected.keys[idx].ok_or(Error::NoEntry)?,
                kind: &entry.kind,
                fields,
                handler,
                locals: variables(&p.locals, f)?,
                order: rows.len(),
            },
            f,
        )?;
    }
    Ok(rows)
}

#[derive(Clone, Copy)]
enum Frame {
    Invoke(FnRef),
    Next(usize),
    Loop { test: FnRef, body: FnRef },
}

struct Machine<'a, 'f> {
    p: &'a BstProgram<'a>,
    db: &'a Database,
    rows: BoundedVec<Row<'a>>,
    globals: BoundedVec<Value>,
    current: Option<usize>,
    default_type: Option<usize>,
    stack: BoundedVec<Value>,
    frames: BoundedVec<Frame>,
    writer: text::Writer,
    log: BoundedVec<String>,
    warnings: BoundedVec<String>,
    f: &'f mut Fuel,
}

fn decimal(n: i32, f: &mut Fuel) -> Result<String> {
    let mut digits = [0u8; 11];
    let mut i = digits.len();
    let mut value = n.unsigned_abs();
    loop {
        i -= 1;
        digits[i] = b'0' + (value % 10) as u8;
        value /= 10;
        if value == 0 {
            break;
        }
    }
    if n < 0 {
        i -= 1;
        digits[i] = b'-';
    }
    copy(
        core::str::from_utf8(&digits[i..]).map_err(|_| Error::InvalidCharacter)?,
        f,
    )
}

impl Machine<'_, '_> {
    fn run(mut self) -> Result<Output> {
        for &cmd in self.p.commands.iter() {
            self.f.step(1)?;
            match cmd {
                Command::DefaultType(start) => self.default_type = Some(start),
                Command::Execute(id) => self.execute(id, None)?,
                Command::Iterate(id, reverse) => {
                    let len = self.rows.len();
                    for i in 0..len {
                        self.f.step(1)?;
                        self.execute(id, Some(if reverse { len - 1 - i } else { i }))?;
                    }
                }
                Command::Sort => {
                    let rounds = self
                        .rows
                        .len()
                        .checked_ilog2()
                        .map_or(1, |x| x as usize + 1);
                    for (i, r) in self.rows.iter_mut().enumerate() {
                        self.f
                            .step((r.sort_key().len() + 1).saturating_mul(rounds))?;
                        r.order = i;
                    }
                    self.rows.sort_unstable_by(|a, b| {
                        a.sort_key().cmp(b.sort_key()).then(a.order.cmp(&b.order))
                    });
                }
            }
        }
        Ok(Output {
            bbl: self.writer.finish(),
            warnings: self.warnings,
            log: self.log,
            entries: self.rows.len(),
        })
    }

    fn schedule(&mut self, frame: Frame) -> Result<()> {
        self.f.enter()?;
        self.frames.push(frame, self.f)?;
        Ok(())
    }

    fn execute(&mut self, id: FnRef, current: Option<usize>) -> Result<()> {
        self.current = current;
        self.schedule(Frame::Invoke(id))?;
        while let Some(frame) = self.frames.pop() {
            self.f.leave()?;
            self.f.step(1)?;
            match frame {
                Frame::Invoke(id) => self.invoke(id)?,
                Frame::Loop { test, body } => {
                    if self.int()? > 0 {
                        self.schedule(frame)?;
                        self.schedule(Frame::Invoke(test))?;
                        self.schedule(Frame::Invoke(body))?;
                    }
                }
                Frame::Next(pc) => {
                    let op = self.p.code[pc];
                    let val = match op {
                        Op::Return => continue,
                        Op::Block(end) => {
                            self.schedule(Frame::Next(end))?;
                            self.push(Value::Quote(FnRef::Body(pc + 1)))?;
                            continue;
                        }
                        Op::Quote(id) => Value::Quote(id),
                        Op::Call(id) => {
                            self.schedule(Frame::Next(pc + 1))?;
                            self.invoke(id)?;
                            continue;
                        }
                        Op::Int(n) => Value::Int(n),
                        Op::Str(s) => Value::Str(copy(s, self.f)?),
                    };
                    self.schedule(Frame::Next(pc + 1))?;
                    self.push(val)?;
                }
            }
        }
        if !self.stack.is_empty() {
            return Err(Error::StackNotEmpty);
        }
        Ok(())
    }

    fn index(&self) -> Result<usize> {
        self.current.ok_or(Error::NoEntry)
    }

    fn invoke(&mut self, id: FnRef) -> Result<()> {
        self.f.step(1)?;
        let val = match id {
            FnRef::Builtin(op) => return self.builtin(op),
            FnRef::Body(start) => return self.schedule(Frame::Next(start)),
            FnRef::Field(i) => match self.rows[self.index()?].fields[i] {
                Some(s) => Value::Str(copy(s, self.f)?),
                None => Value::Missing(i),
            },
            FnRef::Limit(n) => Value::Int(n),
            FnRef::Global(i) => self.globals[i].duplicate(self.f)?,
            FnRef::Local(i) => self.rows[self.index()?].locals[i].duplicate(self.f)?,
        };
        self.push(val)
    }

    fn push(&mut self, v: Value) -> Result<()> {
        self.f.enter()?;
        self.stack.push(v, self.f)?;
        Ok(())
    }

    fn pop(&mut self) -> Result<Value> {
        let v = self.stack.pop().ok_or(Error::StackUnderflow)?;
        self.f.leave()?;
        self.f.step(1)?;
        Ok(v)
    }

    fn int(&mut self) -> Result<i32> {
        if let Value::Int(n) = self.pop()? {
            Ok(n)
        } else {
            Err(Error::WrongType)
        }
    }

    fn string(&mut self) -> Result<String> {
        if let Value::Str(s) = self.pop()? {
            self.f.step(s.len())?;
            Ok(s)
        } else {
            Err(Error::WrongType)
        }
    }

    fn quote(&mut self) -> Result<FnRef> {
        if let Value::Quote(id) = self.pop()? {
            Ok(id)
        } else {
            Err(Error::WrongType)
        }
    }

    fn assign(&mut self) -> Result<()> {
        let id = self.quote()?;
        let v = self.pop()?;
        let slot = match id {
            FnRef::Global(i) => &mut self.globals[i],
            FnRef::Local(i) => {
                let index = self.index()?;
                &mut self.rows[index].locals[i]
            }
            _ => return Err(Error::WrongType),
        };
        if !matches!(
            (&slot, &v),
            (Value::Int(_), Value::Int(_)) | (Value::Str(_), Value::Str(_))
        ) {
            return Err(Error::WrongType);
        }
        *slot = v;
        Ok(())
    }

    fn print(&mut self) -> Result<()> {
        let s = match self.pop()? {
            Value::Int(n) => decimal(n, self.f)?,
            Value::Str(s) => s,
            Value::Missing(i) => copy(self.p.fields[i], self.f)?,
            Value::Quote(id) => copy(self.p.name(id, self.f)?, self.f)?,
        };
        self.log.push(s, self.f)?;
        Ok(())
    }

    fn builtin(&mut self, op: Primitive) -> Result<()> {
        use Primitive::*;
        let v = match op {
            Gt | Lt | Add | Sub => {
                let b = self.int()?;
                let a = self.int()?;
                Value::Int(match op {
                    Gt => i32::from(a > b),
                    Lt => i32::from(a < b),
                    Add => a.wrapping_add(b),
                    _ => a.wrapping_sub(b),
                })
            }
            Eq => {
                let b = self.pop()?;
                let a = self.pop()?;
                Value::Int(i32::from(match (a, b) {
                    (Value::Int(a), Value::Int(b)) => a == b,
                    (Value::Str(a), Value::Str(b)) => {
                        self.f.step(a.len().min(b.len()))?;
                        a == b
                    }
                    _ => return Err(Error::WrongType),
                }))
            }
            Concat => {
                let b = self.string()?;
                let mut a = self.string()?;
                append(&mut a, &b, self.f)?;
                Value::Str(a)
            }
            Assign => return self.assign(),
            Period => {
                let mut s = self.string()?;
                if !s.is_empty() && !s.trim_end_matches('}').ends_with(['.', '?', '!']) {
                    put(&mut s, '.', self.f)?;
                }
                Value::Str(s)
            }
            Dispatch => {
                if let Some(start) = self.rows[self.index()?].handler.or(self.default_type) {
                    self.schedule(Frame::Next(start))?;
                }
                return Ok(());
            }
            Case => {
                let mode = self.string()?;
                let s = self.string()?;
                Value::Str(text::change(&s, &mode, self.f)?)
            }
            Code => {
                let s = self.string()?;
                if s.len() != 1 {
                    return Err(Error::InvalidCharacter);
                }
                Value::Int(i32::from(s.as_bytes()[0]))
            }
            Cite | Type => {
                let row = &self.rows[self.index()?];
                let s = if matches!(op, Cite) {
                    row.cite
                } else if row.handler.is_some() {
                    row.kind
                } else {
                    ""
                };
                Value::Str(copy(s, self.f)?)
            }
            Duplicate => self
                .stack
                .last()
                .ok_or(Error::StackUnderflow)?
                .duplicate(self.f)?,
            Missing => Value::Int(match self.pop()? {
                Value::Missing(_) => 1,
                Value::Str(_) => 0,
                _ => return Err(Error::WrongType),
            }),
            Empty => {
                let v = self.pop()?;
                let empty = if matches!(v, Value::Missing(_)) {
                    true
                } else {
                    let s = v.string()?;
                    self.f.step(s.len())?;
                    s.trim_ascii().is_empty()
                };
                Value::Int(i32::from(empty))
            }
            Name => {
                let pattern = self.string()?;
                let index = self.int()?;
                let s = self.string()?;
                Value::Str(names::format(
                    &s,
                    index,
                    &pattern,
                    &mut self.warnings,
                    self.f,
                )?)
            }
            If => {
                let no = self.quote()?;
                let yes = self.quote()?;
                let id = if self.int()? > 0 { yes } else { no };
                return self.schedule(Frame::Invoke(id));
            }
            Char => {
                let n = self.int()?;
                if !(0..=127).contains(&n) {
                    return Err(Error::InvalidCharacter);
                }
                let mut s = String::new();
                put(&mut s, char::from(n as u8), self.f)?;
                Value::Str(s)
            }
            Decimal => Value::Str(decimal(self.int()?, self.f)?),
            Newline => return self.writer.newline(self.f),
            Count => Value::Int(names::names(&self.string()?).count() as i32),
            Pop => {
                self.pop()?;
                return Ok(());
            }
            Preamble => Value::Str(copy(&self.db.preamble, self.f)?),
            Purify => Value::Str(text::purify(&self.string()?, self.f)?),
            Quote => Value::Str(copy("\"", self.f)?),
            Skip => return Ok(()),
            Stack => {
                while !self.stack.is_empty() {
                    self.print()?;
                }
                return Ok(());
            }
            Substring => {
                let n = self.int()?;
                let start = self.int()?;
                Value::Str(text::substring(&self.string()?, start, n, self.f)?)
            }
            Swap => {
                let n = self.stack.len();
                if n < 2 {
                    return Err(Error::StackUnderflow);
                }
                self.stack.swap(n - 1, n - 2);
                return Ok(());
            }
            Length => Value::Int(text::length(&self.string()?) as i32),
            Prefix => {
                let n = self.int()?.max(0) as usize;
                Value::Str(text::prefix(&self.string()?, n, self.f)?)
            }
            Top => return self.print(),
            Warning => {
                let s = self.string()?;
                self.warnings.push(s, self.f)?;
                return Ok(());
            }
            While => {
                let body = self.quote()?;
                let test = self.quote()?;
                self.schedule(Frame::Loop { test, body })?;
                return self.schedule(Frame::Invoke(test));
            }
            Width => Value::Int(text::width(&self.string()?)),
            Write => {
                let s = self.string()?;
                return self.writer.write(&s, self.f);
            }
        };
        self.push(v)
    }
}
