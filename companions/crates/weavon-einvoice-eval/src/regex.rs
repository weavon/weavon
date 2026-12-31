use crate::{Error, Result, nested, xml::space};
use weavon_base::{BoundedVec as List, Fuel};

const BAD: Error = Error::XPath;

enum Test {
    Range(char, char),
    Class(char),
}
enum Atom {
    Start,
    End,
    Any,
    Set(bool, List<Test>),
    Group(Pattern),
}
struct Piece {
    atom: Atom,
    min: usize,
    max: usize,
}
type Branch = List<Piece>;
pub struct Pattern(List<Branch>);
struct Parser<'a> {
    rest: &'a str,
    schema: bool,
}
impl Parser<'_> {
    fn take(&mut self, c: char) -> bool {
        if let Some(t) = self.rest.strip_prefix(c) {
            self.rest = t;
            true
        } else {
            false
        }
    }
    fn next(&mut self) -> Result<char> {
        let c = self.rest.chars().next().ok_or(BAD)?;
        self.rest = &self.rest[c.len_utf8()..];
        Ok(c)
    }
    fn count(&mut self) -> Result<usize> {
        let n = self.rest.bytes().take_while(u8::is_ascii_digit).count();
        let k = self.rest[..n].parse().map_err(|_| BAD)?;
        self.rest = &self.rest[n..];
        Ok(k)
    }
    fn unit(&mut self) -> Result<Test> {
        let c = self.next()?;
        let literal = if c == '\\' {
            match self.next()? {
                x @ ('s' | 'S' | 'd' | 'D' | 'w' | 'W' | 'i' | 'I' | 'c' | 'C') => {
                    return Ok(Test::Class(x));
                }
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                x if x.is_ascii_punctuation() || x == ' ' => x,
                _ => return Err(BAD),
            }
        } else {
            c
        };
        Ok(Test::Range(literal, literal))
    }
    fn atom(&mut self, f: &mut Fuel) -> Result<Atom> {
        if self.take('(') {
            let group = nested(f, |f| self.pattern(f))?;
            if !self.take(')') {
                return Err(BAD);
            }
            return Ok(Atom::Group(group));
        }
        if self.take('.') {
            return Ok(Atom::Any);
        }
        if !self.schema && self.take('^') {
            return Ok(Atom::Start);
        }
        if !self.schema && self.take('$') {
            return Ok(Atom::End);
        }
        let mut tests = List::new();
        let set = self.take('[');
        let neg = set && self.take('^');
        if !set && self.rest.starts_with(['+', '?', '*', '{', '}', ']']) {
            return Err(BAD);
        }
        loop {
            if set && self.take(']') {
                break;
            }
            let mut test = self.unit()?;
            if set && !self.rest.starts_with("-]") && self.take('-') {
                match (test, self.unit()?) {
                    (Test::Range(a, _), Test::Range(b, _)) if a <= b => test = Test::Range(a, b),
                    _ => return Err(BAD),
                }
            }
            tests.push(test, f)?;
            if !set {
                break;
            }
        }
        if tests.is_empty() {
            return Err(BAD);
        }
        Ok(Atom::Set(neg, tests))
    }
    fn pattern(&mut self, f: &mut Fuel) -> Result<Pattern> {
        let mut branches = List::new();
        loop {
            let mut branch = List::new();
            while !self.rest.is_empty() && !self.rest.starts_with(['|', ')']) {
                let atom = self.atom(f)?;
                let (min, max) = if self.take('?') {
                    (0, 1)
                } else if self.take('+') {
                    (1, usize::MAX)
                } else if self.take('*') {
                    (0, usize::MAX)
                } else if self.take('{') {
                    let min = self.count()?;
                    let max = if !self.take(',') {
                        min
                    } else if self.rest.starts_with('}') {
                        usize::MAX
                    } else {
                        self.count()?
                    };
                    if !self.take('}') || max < min {
                        return Err(BAD);
                    }
                    (min, max)
                } else {
                    (1, 1)
                };
                branch.push(Piece { atom, min, max }, f)?;
            }
            branches.push(branch, f)?;
            if !self.take('|') {
                break;
            }
        }
        Ok(Pattern(branches))
    }
}

fn check(t: &Test, c: char, icase: bool) -> bool {
    match *t {
        Test::Range(a, b) => {
            (a..=b).contains(&c)
                || icase
                    && ((a..=b).contains(&c.to_ascii_lowercase())
                        || (a..=b).contains(&c.to_ascii_uppercase()))
        }
        Test::Class(k) => {
            let yes = match k.to_ascii_lowercase() {
                's' => space(c),
                'd' => c.is_ascii_digit(),
                'i' => c.is_alphabetic() || c == '_' || c == ':',
                'c' => c.is_alphanumeric() || "_.:-".contains(c),
                _ => c.is_alphanumeric(),
            };
            yes != k.is_ascii_uppercase()
        }
    }
}
struct Input<'a> {
    s: &'a str,
    icase: bool,
    dot: bool,
    multi: bool,
}
impl Atom {
    fn advance(
        &self,
        input: &Input<'_>,
        pos: usize,
        out: &mut List<usize>,
        f: &mut Fuel,
    ) -> Result<()> {
        f.step(1)?;
        let tail = &input.s[pos..];
        let ch = tail.chars().next();
        let next = match self {
            Self::Group(p) => return nested(f, |f| p.ends(input, pos, out, f)),
            Self::Start if pos == 0 || input.multi && input.s[..pos].ends_with('\n') => pos,
            Self::End if tail.is_empty() || input.multi && tail.starts_with('\n') => pos,
            Self::Any if ch.is_some_and(|c| input.dot || !matches!(c, '\n' | '\r')) => {
                pos + ch.map_or(0, char::len_utf8)
            }
            Self::Set(neg, tests) => {
                let Some(c) = ch else { return Ok(()) };
                f.step(tests.len())?;
                if *neg == tests.iter().any(|t| check(t, c, input.icase)) {
                    return Ok(());
                }
                pos + c.len_utf8()
            }
            _ => return Ok(()),
        };
        out.push(next, f)?;
        Ok(())
    }
}
fn unique(v: List<usize>, f: &mut Fuel) -> Result<alloc::vec::Vec<usize>> {
    let mut v = v.into_vec();
    f.step(v.len().saturating_mul(1 + v.len().max(1).ilog2() as usize))?;
    v.sort_unstable();
    v.dedup();
    Ok(v)
}
impl Pattern {
    pub fn compile(s: &str, schema: bool, f: &mut Fuel) -> Result<Self> {
        f.step(s.len())?;
        let mut parser = Parser { rest: s, schema };
        let p = parser.pattern(f)?;
        if !parser.rest.is_empty() {
            return Err(BAD);
        }
        Ok(p)
    }
    fn ends(
        &self,
        input: &Input<'_>,
        start: usize,
        out: &mut List<usize>,
        f: &mut Fuel,
    ) -> Result<()> {
        for branch in self.0.iter() {
            let mut init = List::new();
            init.push(start, f)?;
            let mut active = init.into_vec();
            for piece in branch.iter() {
                let mut hits = List::new();
                if piece.min == 0 {
                    hits.extend_from_slice(&active, f)?
                }
                for n in 1..=piece.max {
                    let mut next = List::new();
                    for &pos in &active {
                        piece.atom.advance(input, pos, &mut next, f)?
                    }
                    let next = unique(next, f)?;
                    if next.is_empty() {
                        break;
                    }
                    if n >= piece.min || next == active {
                        hits.extend_from_slice(&next, f)?
                    }
                    if next == active {
                        break;
                    }
                    active = next;
                }
                active = unique(hits, f)?;
                if active.is_empty() {
                    break;
                }
            }
            out.extend_from_slice(&active, f)?;
        }
        Ok(())
    }
    pub fn full(&self, s: &str, f: &mut Fuel) -> Result<bool> {
        let mut ends = List::new();
        self.ends(
            &Input {
                s,
                icase: false,
                dot: false,
                multi: false,
            },
            0,
            &mut ends,
            f,
        )?;
        Ok(ends.contains(&s.len()))
    }
    pub fn find(
        &self,
        s: &str,
        from: usize,
        flags: &str,
        f: &mut Fuel,
    ) -> Result<Option<(usize, usize)>> {
        if flags.chars().any(|c| !"ism".contains(c)) {
            return Err(BAD);
        }
        let input = Input {
            s,
            icase: flags.contains('i'),
            dot: flags.contains('s'),
            multi: flags.contains('m'),
        };
        for i in s[from..]
            .char_indices()
            .map(|(i, _)| from + i)
            .chain(core::iter::once(s.len()))
        {
            let mut ends = List::new();
            self.ends(&input, i, &mut ends, f)?;
            if let Some(&end) = ends.iter().max() {
                return Ok(Some((i, end)));
            }
        }
        Ok(None)
    }
}
