#![allow(
    unexpected_cfgs,
    reason = "the Kani verifier sets the configuration `kani`"
)]

use std::collections::HashMap;
use std::rc::Rc;

use crate::budget::{Lease, Meter};
use crate::error::{Halt, Limit};
use crate::format::{Formatted, Reader, Stored, Writer, require};

/// A category code of the TeXbook, chapter 7.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Cat {
    /// Category 0, which starts a control sequence.
    Escape,
    /// Category 1, which starts a group.
    BeginGroup,
    /// Category 2, which ends a group.
    EndGroup,
    /// Category 3.
    MathShift,
    /// Category 4.
    AlignmentTab,
    /// Category 5.
    EndOfLine,
    /// Category 6, the parameter character of macros.
    Parameter,
    /// Category 7.
    Superscript,
    /// Category 8.
    Subscript,
    /// Category 9.
    Ignored,
    /// Category 10.
    Space,
    /// Category 11.
    Letter,
    /// Category 12.
    Other,
    /// Category 13, a character that is a control sequence.
    Active,
    /// Category 14.
    Comment,
    /// Category 15.
    Invalid,
}

const CATS: [Cat; 16] = [
    Cat::Escape,
    Cat::BeginGroup,
    Cat::EndGroup,
    Cat::MathShift,
    Cat::AlignmentTab,
    Cat::EndOfLine,
    Cat::Parameter,
    Cat::Superscript,
    Cat::Subscript,
    Cat::Ignored,
    Cat::Space,
    Cat::Letter,
    Cat::Other,
    Cat::Active,
    Cat::Comment,
    Cat::Invalid,
];

impl Cat {
    pub(crate) fn from_bits(code: u32) -> Cat {
        CATS[(code & 15) as usize]
    }

    pub(crate) fn of_token(code: u8) -> Option<Cat> {
        CATS.get(usize::from(code)).copied().filter(|cat| {
            !matches!(
                cat,
                Cat::Escape
                    | Cat::EndOfLine
                    | Cat::Ignored
                    | Cat::Active
                    | Cat::Comment
                    | Cat::Invalid
            )
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct Name(u32);

impl Name {
    pub(crate) const FROZEN_RELAX: Name = Name(0);
    pub(crate) const INACCESSIBLE: Name = Name(1);
    const PAR: Name = Name(2);
    pub(crate) const FROZEN_FI: Name = Name(3);
    pub(crate) const END_WRITE: Name = Name(4);
    pub(crate) const END_TEMPLATE: Name = Name(5);
    pub(crate) const END_CELL: Name = Name(6);
    pub(crate) const FROZEN_CR: Name = Name(7);
    pub(crate) const FROZEN_RIGHT: Name = Name(8);
    pub(crate) const FROZEN_END_GROUP: Name = Name(9);

    pub(crate) fn index(self) -> usize {
        self.0 as usize
    }
}

const CONTROL: u32 = 1 << 31;
const OPERATION: u32 = 1 << 30;
const FROZEN: u32 = 1 << 29;
const CAT_SHIFT: u32 = 21;
const CHAR_MASK: u32 = (1 << CAT_SHIFT) - 1;
const NAME_MASK: u32 = (1 << 29) - 1;

/// One token: a character with its category, or a control sequence.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Token(u32);

impl Token {
    pub(crate) const SPACE: Token = Token::char(' ', Cat::Space);
    pub(crate) const RELAX: Token = Token::name(Name::FROZEN_RELAX);
    pub(crate) const FI: Token = Token::name(Name::FROZEN_FI);
    pub(crate) const RIGHT_BRACE: Token = Token::char('}', Cat::EndGroup);

    pub(crate) const fn char(ch: char, cat: Cat) -> Token {
        Token((cat as u32) << CAT_SHIFT | ch as u32)
    }

    pub(crate) const fn other(ch: char) -> Token {
        Token::char(ch, Cat::Other)
    }

    pub(crate) const fn name(name: Name) -> Token {
        Token(CONTROL | name.0)
    }

    pub(crate) fn bits(self) -> u32 {
        self.0
    }

    /// Returns the token with these [`bits`](Token::bits), or `None` when no
    /// token of a list has them. `names` is the number of names.
    pub(crate) fn from_bits(bits: u32, names: usize) -> Option<Token> {
        let token = Token(bits);
        let same = match token.as_char() {
            Some((ch, cat)) => Token::char(ch, Cat::of_token(cat as u8)?),
            None => Token::name(token.as_name().filter(|name| name.index() < names)?),
        };
        (token == same).then_some(token)
    }

    /// The token of a character of a string that TeX makes, for example for
    /// `\string`. A space has category 10, and each other character has 12.
    pub(crate) fn of_text(ch: char) -> Token {
        if ch == ' ' {
            Token::SPACE
        } else {
            Token::other(ch)
        }
    }

    /// Returns the character and its category, or `None` for a control
    /// sequence and an active character.
    pub(crate) fn as_char(self) -> Option<(char, Cat)> {
        if self.0 & CONTROL != 0 {
            return None;
        }
        let ch = char::from_u32(self.0 & CHAR_MASK)?;
        Some((ch, Cat::from_bits(self.0 >> CAT_SHIFT)))
    }

    pub(crate) fn as_name(self) -> Option<Name> {
        (self.0 & CONTROL != 0).then_some(Name(self.0 & NAME_MASK))
    }

    pub(crate) fn is(self, cat: Cat) -> bool {
        self.0 & (CONTROL | (15 << CAT_SHIFT)) == (cat as u32) << CAT_SHIFT
    }

    /// The token after `\noexpand`: its next use has the meaning of `\relax`.
    pub(crate) fn frozen(self) -> Token {
        Token(self.0 | FROZEN)
    }

    pub(crate) fn is_frozen(self) -> bool {
        self.0 & FROZEN != 0
    }

    pub(crate) fn plain(self) -> Token {
        Token(self.0 & !FROZEN)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Spelling {
    Control(Rc<str>),
    Active(char),
    /// A name that no program can define. `\the` gives such a name for a font,
    /// with the text of the name in the last definition of the font.
    /// `\pdfprimitive` gives such a name for a primitive.
    Hidden(Rc<str>),
}

const NAME_OVERHEAD: usize = 96;

#[derive(Debug)]
pub(crate) struct Names {
    spellings: Vec<Spelling>,
    controls: HashMap<Rc<str>, Name>,
    actives: HashMap<char, Name>,
    pub(crate) par: Name,
    limit: usize,
    meter: Meter,
}

impl Names {
    pub(crate) fn new(limit: usize, meter: Meter) -> Self {
        let mut names = Names {
            spellings: vec![
                Spelling::Control("relax".into()),
                Spelling::Control("inaccessible".into()),
            ],
            controls: HashMap::new(),
            actives: HashMap::new(),
            par: Name::PAR,
            limit,
            meter,
        };
        let par: Rc<str> = "par".into();
        names.spellings.push(Spelling::Control(par.clone()));
        for text in [
            "fi",
            "endwrite",
            "endtemplate",
            "endtemplate",
            "cr",
            "right",
            "endgroup",
        ] {
            names.spellings.push(Spelling::Control(text.into()));
        }
        names.controls.insert(par, Name::PAR);
        names
    }

    pub(crate) fn find(&self, text: &str) -> Option<Name> {
        self.controls.get(text).copied()
    }

    pub(crate) fn intern(&mut self, text: &str) -> Result<Name, Halt> {
        if let Some(name) = self.find(text) {
            return Ok(name);
        }
        self.add_control(text.into())
    }

    fn add_control(&mut self, text: Rc<str>) -> Result<Name, Halt> {
        let name = self.add(Spelling::Control(text.clone()))?;
        self.controls.insert(text, name);
        Ok(name)
    }

    pub(crate) fn active(&mut self, ch: char) -> Result<Name, Halt> {
        if let Some(name) = self.actives.get(&ch) {
            return Ok(*name);
        }
        let name = self.add(Spelling::Active(ch))?;
        self.actives.insert(ch, name);
        Ok(name)
    }

    pub(crate) fn add_font(&mut self) -> Result<Name, Halt> {
        self.add_hidden("inaccessible")
    }

    pub(crate) fn add_hidden(&mut self, text: &str) -> Result<Name, Halt> {
        self.add(Spelling::Hidden(text.into()))
    }

    /// Gives the name of a font the text of the name `defined`, in the form that
    /// TeX shows for an active character and for an empty name.
    pub(crate) fn set_font_text(&mut self, font: Name, defined: Name) {
        let text = match self.spelling(defined) {
            Spelling::Control(text) if text.is_empty() => "FONT".into(),
            Spelling::Control(text) | Spelling::Hidden(text) => text.clone(),
            Spelling::Active(ch) => format!("FONT{ch}").into(),
        };
        self.spellings[font.index()] = Spelling::Hidden(text);
    }

    fn add(&mut self, spelling: Spelling) -> Result<Name, Halt> {
        if self.spellings.len() >= self.limit.min(NAME_MASK as usize) {
            return Err(Halt::Limit(Limit::Names));
        }
        let text = match &spelling {
            Spelling::Control(text) | Spelling::Hidden(text) => text.len(),
            Spelling::Active(_) => 0,
        };
        self.meter.keep(text + NAME_OVERHEAD)?;
        self.spellings.push(spelling);
        Ok(Name(self.spellings.len() as u32 - 1))
    }

    pub(crate) fn spelling(&self, name: Name) -> &Spelling {
        &self.spellings[name.index()]
    }

    pub(crate) fn is_hidden(&self, name: Name) -> bool {
        matches!(self.spelling(name), Spelling::Hidden(_))
    }

    pub(crate) fn save(&self, out: &mut Writer) -> Formatted<()> {
        out.count(self.spellings.len())?;
        out.count(self.par.index())?;
        self.spellings.iter().try_for_each(|name| name.save(out))
    }

    pub(crate) fn load(&mut self, input: &mut Reader<'_>) -> Formatted<usize> {
        let count = input.count()?;
        let par = input.count()?;
        require(par < count)?;
        self.par = Name(par as u32);
        for number in 0..count {
            match (self.spellings.get_mut(number), Spelling::load(input)?) {
                (Some(Spelling::Hidden(known)), Spelling::Hidden(text)) => {
                    self.meter.keep(text.len())?;
                    *known = text;
                }
                (Some(known), spelling) => require(*known == spelling)?,
                (None, Spelling::Control(text)) => {
                    require(self.find(&text).is_none())?;
                    self.add_control(text)?;
                }
                (None, Spelling::Active(ch)) => {
                    self.active(ch)?;
                }
                (None, spelling) => {
                    self.add(spelling)?;
                }
            }
        }
        require(self.spellings.len() == count)?;
        require(!self.is_hidden(self.par))?;
        Ok(count)
    }
}

#[derive(Debug)]
struct Listed<T> {
    items: Box<[T]>,
    _lease: Lease,
}

#[derive(Debug)]
pub(crate) struct Shared<T>(Option<Rc<Listed<T>>>);

const LIST_OVERHEAD: usize = 64;

impl<T: Clone> Shared<T> {
    pub(crate) fn new(items: &[T], meter: &Meter) -> Result<Self, Halt> {
        if items.is_empty() {
            return Ok(Shared(None));
        }
        Ok(Shared(Some(Rc::new(Listed {
            _lease: meter.lease(size_of_val(items) + LIST_OVERHEAD)?,
            items: items.into(),
        }))))
    }

    pub(crate) fn items(&self) -> &[T] {
        self.0.as_ref().map_or(&[], |listed| &listed.items)
    }
}

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared(self.0.clone())
    }
}

impl<T> Default for Shared<T> {
    fn default() -> Self {
        Shared(None)
    }
}

/// A shared token list, for example the value of a `\toks` register.
#[derive(Debug, Clone, Default)]
pub(crate) struct TokenList(Shared<Token>);

impl TokenList {
    pub(crate) fn new(tokens: &[Token], meter: &Meter) -> Result<TokenList, Halt> {
        Shared::new(tokens, meter).map(TokenList)
    }

    /// The tokens of the list.
    pub(crate) fn tokens(&self) -> &[Token] {
        self.0.items()
    }
}

impl PartialEq for TokenList {
    fn eq(&self, other: &Self) -> bool {
        self.tokens() == other.tokens()
    }
}

/// The code of a macro has two parts. The match program reads the arguments of
/// a call, and the replacement program makes the tokens of the result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Op {
    Token(Token),
    Argument(usize),
    Undelimited,
    /// Reads an argument that ends at the next `n` tokens of the program.
    Delimited(usize),
    /// The definition has this character in place of `#`. A call does not use
    /// the word, but `\meaning` and `\ifx` do.
    Sign(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Word(u32);

const OP_SHIFT: u32 = 27;
const OP_MASK: u32 = 3 << OP_SHIFT;
const OP_ARGUMENT: u32 = 0;
const OP_UNDELIMITED: u32 = 1 << OP_SHIFT;
const OP_DELIMITED: u32 = 2 << OP_SHIFT;

impl Word {
    pub(crate) const MAX_DELIMITER: usize = (1 << OP_SHIFT) - 1;

    pub(crate) fn new(op: Op) -> Word {
        Word(match op {
            Op::Token(token) => token.0,
            Op::Argument(number) => OPERATION | OP_ARGUMENT | number as u32,
            Op::Undelimited => OPERATION | OP_UNDELIMITED,
            Op::Delimited(count) => OPERATION | OP_DELIMITED | count as u32,
            Op::Sign(ch) => OPERATION | OP_MASK | ch as u32,
        })
    }

    pub(crate) fn bits(self) -> u32 {
        self.0
    }

    /// Returns the word with these [`bits`](Word::bits), or `None` when no
    /// macro has such a word. `names` is the number of names.
    pub(crate) fn from_bits(bits: u32, names: usize) -> Option<Word> {
        let word = Word(bits);
        let correct = match word.op() {
            Op::Token(token) => Token::from_bits(token.0, names).is_some(),
            Op::Argument(number) if number >= 9 => false,
            op => Word::new(op) == word,
        };
        correct.then_some(word)
    }

    pub(crate) fn op(self) -> Op {
        if self.0 & (CONTROL | OPERATION) != OPERATION {
            return Op::Token(Token(self.0));
        }
        let operand = (self.0 & ((1 << OP_SHIFT) - 1)) as usize;
        match self.0 & OP_MASK {
            OP_ARGUMENT => Op::Argument(operand),
            OP_UNDELIMITED => Op::Undelimited,
            OP_DELIMITED => Op::Delimited(operand),
            _ => Op::Sign(char::from_u32(operand as u32).unwrap_or('#')),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Prefixes {
    pub(crate) long: bool,
    pub(crate) outer: bool,
    pub(crate) protected: bool,
}

#[derive(Debug)]
pub(crate) struct Macro {
    pub(crate) prefixes: Prefixes,
    pub(crate) replacement_start: usize,
    pub(crate) code: Box<[Word]>,
    _lease: Lease,
}

impl Macro {
    pub(crate) fn new(
        prefixes: Prefixes,
        replacement_start: usize,
        code: Vec<Word>,
        meter: &Meter,
    ) -> Result<Macro, Halt> {
        Ok(Macro {
            prefixes,
            replacement_start,
            _lease: meter.lease(size_of_val(&code[..]) + size_of::<Macro>())?,
            code: code.into(),
        })
    }

    /// Returns `true` when the code is a match program for nine parameters or
    /// less, and a replacement program with only these parameters.
    pub(crate) fn is_program(code: &[Word], replacement_start: usize) -> bool {
        let is_token = |word: &Word| matches!(word.op(), Op::Token(_));
        let Some((mut matching, replacement)) = code.split_at_checked(replacement_start) else {
            return false;
        };
        let mut parameters = 0;
        while let [word, rest @ ..] = matching {
            let delimiter = match word.op() {
                Op::Token(_) | Op::Sign(_) => 0,
                Op::Argument(_) => return false,
                Op::Undelimited => {
                    parameters += 1;
                    0
                }
                Op::Delimited(count) => {
                    parameters += 1;
                    count
                }
            };
            matching = match rest.split_at_checked(delimiter) {
                Some((delimiter, rest)) if delimiter.iter().all(is_token) => rest,
                _ => return false,
            };
        }
        let is_known =
            |word: &Word| matches!(word.op(), Op::Argument(number) if number < parameters);
        parameters <= 9
            && replacement
                .iter()
                .all(|word| is_token(word) || is_known(word))
    }
}

/// The rule of `\ifx` for two macros.
impl PartialEq for Macro {
    fn eq(&self, other: &Self) -> bool {
        self.prefixes == other.prefixes
            && self.replacement_start == other.replacement_start
            && self.code == other.code
    }
}

impl std::fmt::Debug for Token {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.as_char() {
            Some((ch, cat)) => write!(f, "{ch:?}:{cat:?}"),
            None => write!(f, "name {}", self.0 & NAME_MASK),
        }
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    fn any_word(names: usize) -> Word {
        let word = Word::from_bits(kani::any(), names);
        kani::assume(word.is_some());
        word.unwrap_or(Word(0))
    }

    #[kani::proof]
    fn a_word_of_a_format_refers_to_a_name_and_an_argument_that_exist() {
        let names = kani::any();
        match any_word(names).op() {
            Op::Token(token) => {
                assert!(!token.is_frozen());
                match token.as_name() {
                    Some(name) => {
                        assert!(name.index() < names);
                    }
                    None => {
                        assert!(token.as_char().is_some());
                    }
                }
            }
            Op::Argument(number) => {
                assert!(number < 9);
            }
            Op::Undelimited | Op::Delimited(_) | Op::Sign(_) => {}
        }
    }

    /// The walk is that of a macro call.
    #[kani::proof]
    #[kani::unwind(6)]
    fn a_macro_of_a_format_has_each_delimiter_and_each_argument() {
        const LEN: usize = 4;
        let code: [Word; LEN] = std::array::from_fn(|_| any_word(1));
        let start = kani::any();
        if !Macro::is_program(&code, start) {
            return;
        }
        let mut parameters = 0;
        let mut at = 0;
        while at < start {
            at += 1;
            match code[at - 1].op() {
                Op::Undelimited => parameters += 1,
                Op::Delimited(count) => {
                    assert!(count <= start - at);
                    at += count;
                    parameters += 1;
                }
                _ => {}
            }
        }
        assert!(parameters <= 9);
        for word in &code[start..] {
            assert!(!matches!(word.op(), Op::Argument(number) if number >= parameters));
        }
    }
}
