//! PDF functions of one input (ISO 32000-1, 7.10): sampled, exponential,
//! stitching and PostScript calculator functions. The tint transform of a
//! `/Separation` colour space is such a function.

use super::*;

/// The most outputs of a function.
const MAX_OUTPUTS: usize = 32;
/// The most functions in the tree of one function.
const MAX_PARTS: usize = 64;
/// The most samples of a sampled function, for all outputs.
const MAX_SAMPLES: usize = 1 << 16;
/// The most instructions of a calculator function.
const MAX_PROGRAM: usize = 4096;
/// The deepest nesting of the procedures of a calculator function.
const MAX_NESTING: usize = 16;
/// The deepest operand stack of a calculator function (ISO 32000-1,
/// Annex C).
const MAX_STACK: usize = 100;
/// The most evaluation steps for all functions of a document.
const MAX_STEPS: usize = 1 << 24;

/// The functions of a document by object number, and the evaluation steps
/// that are left.
pub(super) struct Functions {
    loaded: Vec<(u32, Option<Rc<Function>>)>,
    pub(super) steps_left: usize,
}

impl Default for Functions {
    fn default() -> Self {
        Self {
            loaded: Vec::new(),
            steps_left: MAX_STEPS,
        }
    }
}

impl Functions {
    /// Loads a function. `None` for a function that the reader cannot use.
    pub(super) fn load(
        &mut self,
        document: &mut Document<'_>,
        object: &Object,
    ) -> Result<Option<Rc<Function>>> {
        let mut parts_left = MAX_PARTS;
        self.load_part(document, object, &mut parts_left)
    }

    fn load_part(
        &mut self,
        document: &mut Document<'_>,
        object: &Object,
        parts_left: &mut usize,
    ) -> Result<Option<Rc<Function>>> {
        let Some(left) = parts_left.checked_sub(1) else {
            return Ok(None);
        };
        *parts_left = left;
        let id = object.ref_id();
        let index = id.map(|id| self.loaded.binary_search_by_key(&id, |&(k, _)| k));
        if let Some(Ok(index)) = index {
            return Ok(self.loaded.get(index).and_then(|(_, f)| f.clone()));
        }
        let object = document.resolve(object)?;
        let function = self.parse(document, &object, parts_left)?.map(Rc::new);
        if let Some(id) = id
            && let Err(index) = self.loaded.binary_search_by_key(&id, |&(k, _)| k)
        {
            self.loaded.insert(index, (id, function.clone()));
        }
        Ok(function)
    }

    fn parse(
        &mut self,
        document: &mut Document<'_>,
        object: &Object,
        parts_left: &mut usize,
    ) -> Result<Option<Function>> {
        let (dict, stream) = match object {
            Object::Stream(stream) => (&*stream.dict, Some(stream)),
            other => match other.as_dict() {
                Some(dict) => (dict, None),
                None => return Ok(None),
            },
        };
        let numbers = |key| -> Option<Vec<f64>> {
            dict.get(key)?
                .as_array()?
                .iter()
                .map(Object::as_f64)
                .collect()
        };
        let Some(domain) = numbers("Domain").and_then(|domain| pair(&domain)) else {
            return Ok(None);
        };
        let range = numbers("Range").unwrap_or_default();
        if range.len() % 2 != 0 || range.len() > 2 * MAX_OUTPUTS {
            return Ok(None);
        }
        let outputs = range.len() / 2;
        let kind = match (dict.get("FunctionType").and_then(Object::as_i64), stream) {
            (Some(0), Some(stream)) => {
                let size = match dict.get("Size").and_then(Object::as_array) {
                    Some([size]) => size.as_i64().and_then(|size| usize::try_from(size).ok()),
                    _ => None,
                };
                let bits = dict
                    .get("BitsPerSample")
                    .and_then(Object::as_i64)
                    .and_then(|bits| u32::try_from(bits).ok());
                let (Some(size @ 1..), Some(bits @ (1 | 2 | 4 | 8 | 12 | 16 | 24 | 32))) =
                    (size, bits)
                else {
                    return Ok(None);
                };
                if outputs == 0 || size.saturating_mul(outputs) > MAX_SAMPLES {
                    return Ok(None);
                }
                let Ok(samples) = document.decode_stream(stream)? else {
                    return Ok(None);
                };
                if samples.len().saturating_mul(8) < size * outputs * bits as usize {
                    return Ok(None);
                }
                let last = (size - 1) as f64;
                Kind::Sampled {
                    size,
                    bits,
                    encode: numbers("Encode")
                        .and_then(|encode| pair(&encode))
                        .unwrap_or([0.0, last]),
                    decode: numbers("Decode")
                        .filter(|decode| decode.len() == range.len())
                        .unwrap_or_else(|| range.clone()),
                    samples,
                }
            }
            (Some(2), _) => {
                let c0 = numbers("C0").unwrap_or_else(|| vec![0.0]);
                let c1 = numbers("C1").unwrap_or_else(|| vec![1.0]);
                let Some(n) = dict.get("N").and_then(Object::as_f64) else {
                    return Ok(None);
                };
                if c0.len() != c1.len() || c0.len() > MAX_OUTPUTS {
                    return Ok(None);
                }
                Kind::Exponential { c0, c1, n }
            }
            (Some(3), _) => {
                let Object::Array(items) = document.lookup(dict, "Functions")? else {
                    return Ok(None);
                };
                let bounds = numbers("Bounds").unwrap_or_default();
                let encode = numbers("Encode").unwrap_or_default();
                if items.is_empty()
                    || bounds.len() + 1 != items.len()
                    || encode.len() != 2 * items.len()
                {
                    return Ok(None);
                }
                let mut parts = Vec::with_capacity(items.len());
                for item in items.iter() {
                    let Some(part) = self.load_part(document, item, parts_left)? else {
                        return Ok(None);
                    };
                    parts.push(part);
                }
                Kind::Stitching {
                    parts,
                    bounds,
                    encode,
                }
            }
            (Some(4), Some(stream)) if outputs > 0 => {
                let Ok(text) = document.decode_stream(stream)? else {
                    return Ok(None);
                };
                let mut words = split_words(&text);
                if words.next() != Some(b"{".as_slice()) {
                    return Ok(None);
                }
                match procedure(&mut words, 0) {
                    Some(program) => Kind::Calculator(program),
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        };
        Ok(Some(Function {
            domain,
            range,
            kind,
        }))
    }
}

/// A function of one input.
pub(super) struct Function {
    domain: [f64; 2],
    /// The lowest and the highest value of each output. Empty when the
    /// function has no `/Range`.
    range: Vec<f64>,
    kind: Kind,
}

enum Kind {
    Sampled {
        size: usize,
        bits: u32,
        encode: [f64; 2],
        decode: Vec<f64>,
        samples: Vec<u8>,
    },
    Exponential {
        c0: Vec<f64>,
        c1: Vec<f64>,
        n: f64,
    },
    Stitching {
        parts: Vec<Rc<Function>>,
        bounds: Vec<f64>,
        encode: Vec<f64>,
    },
    Calculator(Vec<Instruction>),
}

impl Function {
    /// The outputs for the input `x`. `None` when the function fails or no
    /// step is left.
    pub(super) fn eval(&self, x: f64, steps_left: &mut usize) -> Option<Vec<f64>> {
        let [low, high] = self.domain;
        let x = x.max(low).min(high);
        let mut out: Vec<f64> = match &self.kind {
            Kind::Sampled {
                size,
                bits,
                encode,
                decode,
                samples,
            } => {
                let outputs = self.range.len() / 2;
                let last = size - 1;
                let at = interpolate(x, self.domain, *encode)
                    .max(0.0)
                    .min(last as f64);
                let below = at.floor();
                let (first, part) = (below as usize, at - below);
                let next = (first + 1).min(last);
                let most = ((1u64 << bits) - 1) as f64;
                (0..outputs)
                    .map(|output| {
                        let a = sample(samples, first * outputs + output, *bits)?;
                        let b = sample(samples, next * outputs + output, *bits)?;
                        let decode = [*decode.get(2 * output)?, *decode.get(2 * output + 1)?];
                        Some(interpolate(a + part * (b - a), [0.0, most], decode))
                    })
                    .collect::<Option<_>>()?
            }
            Kind::Exponential { c0, c1, n } => {
                let power = x.powf(*n);
                c0.iter()
                    .zip(c1)
                    .map(|(a, b)| a + power * (b - a))
                    .collect()
            }
            Kind::Stitching {
                parts,
                bounds,
                encode,
            } => {
                let index = bounds.iter().take_while(|&&bound| x >= bound).count();
                let from = index
                    .checked_sub(1)
                    .and_then(|before| bounds.get(before))
                    .map_or(low, |&bound| bound);
                let to = bounds.get(index).map_or(high, |&bound| bound);
                let encode = [*encode.get(2 * index)?, *encode.get(2 * index + 1)?];
                let x = interpolate(x, [from, to], encode);
                parts.get(index)?.eval(x, steps_left)?
            }
            Kind::Calculator(program) => {
                run(program, x, steps_left).filter(|out| out.len() == self.range.len() / 2)?
            }
        };
        *steps_left = steps_left.checked_sub(out.len().max(1))?;
        for (value, [low, high]) in out.iter_mut().zip(self.range.as_chunks().0) {
            *value = value.max(*low).min(*high);
        }
        Some(out)
    }
}

/// The two numbers of a slice of two numbers.
fn pair(values: &[f64]) -> Option<[f64; 2]> {
    values.try_into().ok()
}

/// Maps `x` from the interval `from` to the interval `to`. An empty
/// interval `from` gives the start of `to`.
fn interpolate(x: f64, [x0, x1]: [f64; 2], [y0, y1]: [f64; 2]) -> f64 {
    let part = (x - x0) / (x1 - x0);
    if part.is_finite() {
        y0 + part * (y1 - y0)
    } else {
        y0
    }
}

/// Sample number `index` of `bits` bits, the first bit the highest.
fn sample(samples: &[u8], index: usize, bits: u32) -> Option<f64> {
    let bits = bits as usize;
    let start = index.checked_mul(bits)?;
    let bytes = samples.get(start / 8..start.checked_add(bits)?.div_ceil(8))?;
    let window = bytes
        .iter()
        .fold(0u64, |window, &byte| window << 8 | u64::from(byte));
    let shift = bytes.len() * 8 - start % 8 - bits;
    Some((window >> shift & ((1u64 << bits) - 1)) as f64)
}

// PostScript calculator functions (ISO 32000-1, 7.10.5).

#[derive(Clone, Copy, PartialEq)]
enum Value {
    Number(f64),
    Bool(bool),
}

enum Instruction {
    Push(Value),
    Apply(Operator),
    /// Takes a boolean and skips the next instructions when it is false.
    SkipUnless(usize),
    Skip(usize),
}

#[derive(Clone, Copy)]
enum Operator {
    Unary(fn(f64) -> f64),
    Binary(fn(f64, f64) -> f64),
    Compare(fn(f64, f64) -> bool),
    /// `eq` with `true`, `ne` with `false`.
    Equal(bool),
    /// An operator on two booleans, or on the bits of two integers.
    Logic(fn(bool, bool) -> bool, fn(i64, i64) -> i64),
    Not,
    Dup,
    Exch,
    Pop,
    Copy,
    Index,
    Roll,
}

const OPERATORS: &[(&str, Operator)] = &[
    ("abs", Operator::Unary(f64::abs)),
    ("ceiling", Operator::Unary(f64::ceil)),
    ("cos", Operator::Unary(|x| x.to_radians().cos())),
    ("cvi", Operator::Unary(f64::trunc)),
    ("cvr", Operator::Unary(|x| x)),
    ("floor", Operator::Unary(f64::floor)),
    ("ln", Operator::Unary(f64::ln)),
    ("log", Operator::Unary(f64::log10)),
    ("neg", Operator::Unary(|x| -x)),
    ("round", Operator::Unary(|x| (x + 0.5).floor())),
    ("sin", Operator::Unary(|x| x.to_radians().sin())),
    ("sqrt", Operator::Unary(f64::sqrt)),
    ("truncate", Operator::Unary(f64::trunc)),
    ("add", Operator::Binary(|a, b| a + b)),
    (
        "atan",
        Operator::Binary(|a, b| a.atan2(b).to_degrees().rem_euclid(360.0)),
    ),
    ("bitshift", Operator::Binary(shift)),
    ("div", Operator::Binary(|a, b| a / b)),
    ("exp", Operator::Binary(f64::powf)),
    (
        "idiv",
        Operator::Binary(|a, b| (a.trunc() / b.trunc()).trunc()),
    ),
    ("mod", Operator::Binary(|a, b| a.trunc() % b.trunc())),
    ("mul", Operator::Binary(|a, b| a * b)),
    ("sub", Operator::Binary(|a, b| a - b)),
    ("ge", Operator::Compare(|a, b| a >= b)),
    ("gt", Operator::Compare(|a, b| a > b)),
    ("le", Operator::Compare(|a, b| a <= b)),
    ("lt", Operator::Compare(|a, b| a < b)),
    ("eq", Operator::Equal(true)),
    ("ne", Operator::Equal(false)),
    ("and", Operator::Logic(|a, b| a & b, |a, b| a & b)),
    ("or", Operator::Logic(|a, b| a | b, |a, b| a | b)),
    ("xor", Operator::Logic(|a, b| a ^ b, |a, b| a ^ b)),
    ("not", Operator::Not),
    ("dup", Operator::Dup),
    ("exch", Operator::Exch),
    ("pop", Operator::Pop),
    ("copy", Operator::Copy),
    ("index", Operator::Index),
    ("roll", Operator::Roll),
];

/// `a` shifted left by `b` bits, or right for a negative `b`.
fn shift(a: f64, b: f64) -> f64 {
    let (a, bits) = (a as i64, (b as i64).unsigned_abs().min(63) as u32);
    (if b >= 0.0 { a << bits } else { a >> bits }) as f64
}

/// The words of a program: `{`, `}`, numbers and operators.
fn split_words(text: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = text;
    std::iter::from_fn(move || {
        let start = rest.iter().position(|&byte| !is_white(byte))?;
        let word = rest.get(start..)?;
        let len = match word.first() {
            Some(b'{' | b'}') => 1,
            _ => word
                .iter()
                .position(|&byte| is_white(byte) || matches!(byte, b'{' | b'}'))
                .unwrap_or(word.len()),
        };
        let (word, tail) = word.split_at_checked(len)?;
        rest = tail;
        Some(word)
    })
}

/// Compiles the procedure after its `{`, to the closing `}`. An `if` or
/// `ifelse` takes the procedures just before it. `None` for a program that
/// the reader cannot use.
fn procedure<'a>(
    words: &mut impl Iterator<Item = &'a [u8]>,
    nesting: usize,
) -> Option<Vec<Instruction>> {
    if nesting > MAX_NESTING {
        return None;
    }
    let mut out = Vec::new();
    let mut procedures: Vec<Vec<Instruction>> = Vec::new();
    loop {
        match words.next()? {
            b"}" => return procedures.is_empty().then_some(out),
            b"{" => procedures.push(procedure(words, nesting + 1)?),
            b"if" => {
                let [then] = std::mem::take(&mut procedures).try_into().ok()?;
                out.push(Instruction::SkipUnless(then.len()));
                out.extend(then);
            }
            b"ifelse" => {
                let [then, otherwise] = std::mem::take(&mut procedures).try_into().ok()?;
                out.push(Instruction::SkipUnless(then.len() + 1));
                out.extend(then);
                out.push(Instruction::Skip(otherwise.len()));
                out.extend(otherwise);
            }
            _ if !procedures.is_empty() => return None,
            word => {
                let word = std::str::from_utf8(word).ok()?;
                out.push(match word {
                    "true" => Instruction::Push(Value::Bool(true)),
                    "false" => Instruction::Push(Value::Bool(false)),
                    _ => match OPERATORS.iter().find(|(name, _)| *name == word) {
                        Some(&(_, operator)) => Instruction::Apply(operator),
                        None => {
                            let number = word.parse::<f64>().ok().filter(|n| n.is_finite())?;
                            Instruction::Push(Value::Number(number))
                        }
                    },
                });
            }
        }
        if out.len() > MAX_PROGRAM {
            return None;
        }
    }
}

/// Runs a program on the input `x`. Each instruction takes one step.
fn run(program: &[Instruction], x: f64, steps_left: &mut usize) -> Option<Vec<f64>> {
    let mut stack = vec![Value::Number(x)];
    let mut next = 0;
    while let Some(instruction) = program.get(next) {
        *steps_left = steps_left.checked_sub(1)?;
        next += 1;
        match instruction {
            Instruction::Push(value) => stack.push(*value),
            Instruction::Apply(operator) => apply(*operator, &mut stack, steps_left)?,
            Instruction::SkipUnless(count) => {
                if stack.pop()? == Value::Bool(false) {
                    next += count;
                }
            }
            Instruction::Skip(count) => next += count,
        }
        if stack.len() > MAX_STACK {
            return None;
        }
    }
    stack
        .into_iter()
        .map(|value| match value {
            Value::Number(number) => Some(number),
            Value::Bool(_) => None,
        })
        .collect()
}

fn apply(operator: Operator, stack: &mut Vec<Value>, steps_left: &mut usize) -> Option<()> {
    let number = |value| match value {
        Value::Number(number) => Some(number),
        Value::Bool(_) => None,
    };
    let count = |value| {
        number(value)
            .filter(|n| *n >= 0.0 && n.fract() == 0.0)
            .map(|n| n as usize)
    };
    let value = match operator {
        Operator::Unary(f) => Value::Number(f(number(stack.pop()?)?)),
        Operator::Binary(f) => {
            let b = number(stack.pop()?)?;
            Value::Number(f(number(stack.pop()?)?, b))
        }
        Operator::Compare(f) => {
            let b = number(stack.pop()?)?;
            Value::Bool(f(number(stack.pop()?)?, b))
        }
        Operator::Equal(same) => Value::Bool((stack.pop()? == stack.pop()?) == same),
        Operator::Logic(on_bools, on_bits) => match (stack.pop()?, stack.pop()?) {
            (Value::Bool(b), Value::Bool(a)) => Value::Bool(on_bools(a, b)),
            (Value::Number(b), Value::Number(a)) => {
                Value::Number(on_bits(a as i64, b as i64) as f64)
            }
            _ => return None,
        },
        Operator::Not => match stack.pop()? {
            Value::Bool(a) => Value::Bool(!a),
            Value::Number(a) => Value::Number(!(a as i64) as f64),
        },
        Operator::Dup => *stack.last()?,
        Operator::Exch => {
            let b = stack.pop()?;
            let a = stack.pop()?;
            stack.extend([b, a]);
            return Some(());
        }
        Operator::Pop => return stack.pop().map(drop),
        Operator::Copy => {
            let n = count(stack.pop()?)?;
            let from = stack.len().checked_sub(n)?;
            *steps_left = steps_left.checked_sub(n)?;
            stack.extend_from_within(from..);
            return Some(());
        }
        Operator::Index => {
            let n = count(stack.pop()?)?;
            *stack.get(stack.len().checked_sub(n.checked_add(1)?)?)?
        }
        Operator::Roll => {
            let j = number(stack.pop()?)?;
            let n = count(stack.pop()?)?;
            let from = stack.len().checked_sub(n)?;
            *steps_left = steps_left.checked_sub(n)?;
            if n > 0 && j.fract() == 0.0 {
                let turn = (j as i64).rem_euclid(n as i64) as usize;
                stack.get_mut(from..)?.rotate_right(turn);
            }
            return Some(());
        }
    };
    if let Value::Number(number) = value
        && !number.is_finite()
    {
        return None;
    }
    stack.push(value);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn calculate(program: &str, x: f64, mut steps: usize) -> Option<Vec<f64>> {
        let mut words = split_words(program.as_bytes());
        assert_eq!(words.next(), Some(b"{".as_slice()));
        run(&procedure(&mut words, 0)?, x, &mut steps)
    }

    #[test]
    fn calculator_operators_follow_postscript() {
        let cases: [(&str, f64, &[f64]); 6] = [
            ("{ 2 mul 1 add }", 3.0, &[7.0]),
            ("{ 1 2 3 3 1 roll }", 0.0, &[0.0, 3.0, 1.0, 2.0]),
            (
                "{ 5 6 2 copy 1 index }",
                0.0,
                &[0.0, 5.0, 6.0, 5.0, 6.0, 5.0],
            ),
            (
                "{ 7 2 idiv 7 2 mod 1 3 bitshift }",
                0.0,
                &[0.0, 3.0, 1.0, 8.0],
            ),
            ("{ 0 1 atan 90 sin }", 0.0, &[0.0, 0.0, 1.0]),
            ("{ 0.5 lt { 1 } if }", 0.2, &[1.0]),
        ];
        for (program, x, out) in cases {
            assert_eq!(
                calculate(program, x, MAX_STEPS).as_deref(),
                Some(out),
                "{program}"
            );
        }
        assert_eq!(
            calculate("{ 0.5 lt { 1 } if }", 0.8, MAX_STEPS),
            Some(vec![])
        );
    }

    #[test]
    fn a_failed_calculator_gives_no_outputs() {
        for program in [
            "{ 0 div }",
            "{ pop pop }",
            "{ 1 { 2 } }",
            "{ foo }",
            "{ 1 { 2 } 3 if }",
            "{ dup gt }",
        ] {
            assert_eq!(calculate(program, 1.0, MAX_STEPS), None, "{program}");
        }
        assert_eq!(calculate("{ 1 add 2 mul }", 1.0, 3), None);
    }
}
