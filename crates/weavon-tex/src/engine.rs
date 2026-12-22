use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;
use std::num::NonZeroU64;
use std::rc::Rc;

use weavon_core::shared::civil_date;
use weavon_core::{Context, Host, Timestamp};

use crate::align::Alignment;
use crate::budget::{Budget, Limits, Meter, MeteredVec};
use crate::canvas::TextColor;
use crate::conditional::Cond;
use crate::error::{ClippedDetail, Diagnostic, Halt, Limit, Problem};
use crate::files::ReadStream;
use crate::fonts::{Font, NULL_FONT};
use crate::hyphen::Hyphenation;
use crate::list::{Group, GroupData, GroupKind, Level, Mode};
use crate::matching::LastMatch;
use crate::mouth::{Encoding, Lexed, Origin, Source};
use crate::node::{BoxRef, Nodes};
use crate::pack::BadBox;
use crate::page::PageBuilder;
use crate::primitives::{
    Action, Command, Expand, IntParam, PageInt, Primitive, Shape, Test, ToksParam,
};
use crate::ship::{Page, Point};
use crate::store::{Meters, Store, Value, Var, Vars};
use crate::token::{Cat, Macro, Name, Names, Op, Shared, Spelling, Token, TokenList};

pub(crate) type Run<T> = Result<T, Halt>;

/// The settings of an [`Engine`].
#[derive(Debug, Clone)]
pub struct Config {
    /// The text of `\jobname`.
    pub job_name: String,
    /// The directories in which `\input` and `\openin` look for a file, after
    /// the name as it is.
    pub search_path: Vec<String>,
    /// The way that the engine turns file bytes into characters.
    pub encoding: Encoding,
    /// The limits of the run.
    pub limits: Limits,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            job_name: "texput".to_owned(),
            search_path: Vec::new(),
            encoding: Encoding::default(),
            limits: Limits::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cmd {
    Undefined,
    /// A token after `\noexpand`. It acts as `\relax`, but `\ifx` finds a
    /// difference between the two.
    Frozen,
    Char(char, Cat),
    Primitive(Primitive),
    CharDef(char),
    MathCharDef(i32),
    Var(Var),
    Font(u32),
    Macro,
    /// The end of the template of an alignment cell. It expands to
    /// [`Cmd::EndCell`].
    EndTemplate,
    EndCell,
}

impl Cmd {
    pub(crate) fn is_relax(self) -> bool {
        matches!(
            self,
            Cmd::Frozen | Cmd::Primitive(Primitive::Action(Action::Relax))
        )
    }
}

#[derive(Debug, Clone)]
pub(crate) enum Meaning {
    Cmd(Cmd),
    Macro(Rc<Macro>),
}

/// What the engine does with the tokens that it reads. An outer macro or the
/// end of a file is an error in each state but `Normal`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scanning {
    Normal,
    Skipping(Test),
    Defining(Token),
    Matching(Token, Paragraph),
    Absorbing,
    /// The preamble of the alignment command of the token.
    Aligning(Token),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Paragraph {
    Allowed,
    Problem,
    Inserted,
}

#[derive(Debug)]
pub(crate) enum Frame {
    /// The last `count` tokens of [`Engine::pending`].
    Pending {
        count: usize,
    },
    Tokens {
        list: TokenList,
        at: usize,
        end: usize,
    },
    /// `ends` has the end of each argument in `arguments`.
    Call {
        code: Rc<Macro>,
        at: usize,
        arguments: TokenList,
        ends: [u32; 9],
    },
    /// The part of the template of an alignment entry before its text.
    Template {
        list: TokenList,
        at: usize,
    },
    Source(Box<Source>),
}

pub(crate) type ShapeValues = Shared<i32>;

/// A TeX and e-TeX engine.
///
/// The engine reads TeX input, expands macros, runs assignments and builds
/// boxes, paragraphs, formulas, alignments and pages. It gives each page that
/// the program ships to the caller as a [`Page`].
pub struct Engine<'h> {
    pub(crate) host: &'h mut dyn Host,
    pub(crate) config: Config,
    start: Timestamp,
    pub(crate) budget: Budget,
    next_deadline_check: u64,
    pub(crate) meter: Meter,
    saved_values: Meter,
    pub(crate) names: Names,
    pub(crate) meanings: Store<Meaning>,
    pub(crate) vars: Vars,
    pub(crate) shapes: Store<ShapeValues>,
    /// The values of `\deadcycles`, `\insertpenalties` and
    /// `\interactionmode`, by [`PageInt`].
    pub(crate) page_ints: [i32; 5],
    pub(crate) fonts: MeteredVec<Font>,
    pub(crate) fixed_mag: Option<i32>,
    pub(crate) frames: Vec<Frame>,
    /// The last token is the next one.
    pub(crate) pending: Vec<Token>,
    /// Token lists that are not complete. Each scan owns the tokens after the
    /// length at its start.
    pub(crate) scratch: Vec<Token>,
    pub(crate) scanning: Scanning,
    pub(crate) nesting: usize,
    pub(crate) deepest: usize,
    pub(crate) in_csname: usize,
    pub(crate) conds: Vec<Cond>,
    pub(crate) groups: Vec<Group>,
    /// The list that commands add to, and the lists around it.
    pub(crate) list: Level,
    pub(crate) nest: Vec<Level>,
    /// An expanded token that the main loop runs next.
    pub(crate) again: Option<Token>,
    pub(crate) after_assignment: Option<Token>,
    pub(crate) after_group: Vec<Token>,
    pub(crate) set_box_allowed: bool,
    /// The number of open braces in the text of an alignment cell. A tab at
    /// zero ends the cell.
    pub(crate) align_state: i32,
    pub(crate) alignments: Vec<Alignment>,
    pub(crate) hyphenation: Hyphenation,
    pub(crate) page: PageBuilder,
    pub(crate) shipped: VecDeque<Page>,
    pub(crate) text_color: TextColor,
    pub(crate) last_match: LastMatch,
    /// The place of the last `\pdfsavepos`, from the lower left corner of the
    /// page.
    pub(crate) last_position: Point,
    /// The value of `\badness`.
    pub(crate) last_badness: i32,
    /// The first input line of the paragraph or the alignment that the engine
    /// packs.
    pub(crate) pack_line: Option<u32>,
    /// The last line of the last paragraph.
    pub(crate) last_line: Option<BoxRef>,
    pub(crate) bad_boxes: Vec<BadBox>,
    /// The characters that commands add, for [`Engine::run_text`].
    pub(crate) transcript: Option<String>,
    pub(crate) read_streams: BTreeMap<i32, ReadStream>,
    pub(crate) write_streams: BTreeMap<i32, String>,
    pub(crate) written: BTreeMap<String, Vec<u8>>,
    pub(crate) output_bytes: usize,
    pub(crate) messages: Vec<String>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) ended: bool,
}

impl<'h> Engine<'h> {
    /// Makes an engine that knows only the primitives, as INITEX does. It
    /// reads files through `host` only.
    ///
    /// # Errors
    ///
    /// Returns an error when [`Limits::names`] or [`Limits::live_bytes`] is
    /// too small for the primitives.
    pub fn new(host: &'h mut dyn Host, config: Config) -> Result<Self, Halt> {
        let limits = config.limits;
        let meter = Meter::new(limits.live_bytes, Limit::LiveBytes);
        let saved_values = Meter::new(limits.saved_values, Limit::SavedValues);
        let meters = Meters {
            bytes: meter.clone(),
            saved_values: saved_values.clone(),
        };
        let mut fonts = MeteredVec::new(&meter);
        fonts.push(Font::null(&meter)?)?;
        let mut start = host.current_time();
        start.utc_offset_minutes = start
            .utc_offset_minutes
            .clamp(-MAX_UTC_OFFSET_MINUTES, MAX_UTC_OFFSET_MINUTES);
        let mut engine = Engine {
            start,
            host,
            config,
            budget: Budget::new(limits.steps),
            next_deadline_check: u64::MAX,
            names: Names::new(limits.names, meter.clone()),
            list: Level::new(Mode::Vertical, &meter),
            hyphenation: Hyphenation::new(&meter),
            page: PageBuilder::new(&meter),
            text_color: TextColor::new(&meter),
            last_match: LastMatch::none(&meter),
            last_position: Point::default(),
            meter,
            saved_values,
            meanings: Store::new(1, |_, _| Meaning::Cmd(Cmd::Undefined), &meters),
            vars: Vars::new(&meters),
            shapes: Store::new(5, |_, _| Shared::default(), &meters),
            page_ints: [0; 5],
            fonts,
            fixed_mag: None,
            frames: Vec::new(),
            pending: Vec::new(),
            scratch: Vec::new(),
            scanning: Scanning::Normal,
            nesting: 0,
            deepest: 0,
            in_csname: 0,
            conds: Vec::new(),
            groups: Vec::new(),
            nest: Vec::new(),
            again: None,
            after_assignment: None,
            after_group: Vec::new(),
            set_box_allowed: true,
            align_state: NO_CELL,
            alignments: Vec::new(),
            shipped: VecDeque::new(),
            last_badness: 0,
            pack_line: None,
            last_line: None,
            bad_boxes: Vec::new(),
            transcript: None,
            read_streams: BTreeMap::new(),
            write_streams: BTreeMap::new(),
            written: BTreeMap::new(),
            output_bytes: 0,
            messages: Vec::new(),
            diagnostics: Vec::new(),
            ended: false,
        };
        Primitive::try_each(|name, primitive| {
            let name = engine.names.intern(name)?;
            engine.define(name, Cmd::Primitive(primitive), true)
        })?;
        let null_font = engine.names.intern("nullfont")?;
        engine.define(null_font, Cmd::Font(NULL_FONT), true)?;
        engine.fonts[NULL_FONT as usize].identifier = Token::name(null_font);
        let relax = Primitive::Action(Action::Relax);
        engine.define(Name::FROZEN_RELAX, Cmd::Primitive(relax), true)?;
        for (name, primitive) in [
            (Name::FROZEN_FI, Primitive::Expand(Expand::Fi)),
            (Name::FROZEN_CR, Primitive::Command(Command::Cr)),
            (Name::FROZEN_RIGHT, Primitive::Command(Command::Right)),
            (Name::FROZEN_END_GROUP, Primitive::Action(Action::EndGroup)),
        ] {
            engine.define(name, Cmd::Primitive(primitive), true)?;
        }
        engine.define(Name::END_TEMPLATE, Cmd::EndTemplate, true)?;
        engine.define(Name::END_CELL, Cmd::EndCell, true)?;
        engine.page_ints[PageInt::InteractionMode as usize] = 1;
        engine.set_clock()?;
        Ok(engine)
    }

    pub(crate) fn set_clock(&mut self) -> Run<()> {
        let ((year, month, day), second) = local_time(self.start);
        for (param, value) in [
            (IntParam::Time, (second / 60) as i32),
            (IntParam::Day, i32::from(day)),
            (IntParam::Month, i32::from(month)),
            (IntParam::Year, i32::try_from(year).unwrap_or(0)),
        ] {
            self.vars.set(param.into(), Value::Int(value), true)?;
        }
        Ok(())
    }

    pub(crate) fn creation_date(&self) -> String {
        let ((year, month, day), second) = local_time(self.start);
        let (hour, minute) = (second / 3600, second / 60 % 60);
        let second = second % 60;
        let mut date = format!("D:{year:04}{month:02}{day:02}{hour:02}{minute:02}{second:02}");
        let offset = self.start.utc_offset_minutes;
        if offset == 0 {
            date.push('Z');
        } else {
            let sign = if offset < 0 { '-' } else { '+' };
            let (hours, minutes) = (offset.abs() / 60, offset.abs() % 60);
            date.push_str(&format!("{sign}{hours:02}'{minutes:02}'"));
        }
        date
    }

    /// Adds `text` to the input, in the encoding of [`Config::encoding`]. The
    /// engine reads it before the input that it did not read yet.
    ///
    /// # Errors
    ///
    /// Returns an error when the input has too many levels.
    pub fn push_text(&mut self, name: &str, text: impl AsRef<[u8]>) -> Result<(), Halt> {
        let text = text.as_ref().into();
        let source = self.source(name, Origin::File, text, self.config.encoding)?;
        self.next_deadline_check = u64::MAX;
        self.push_frame(Frame::Source(Box::new(source)))
    }

    /// The steps that the run took.
    pub fn steps(&self) -> u64 {
        self.config.limits.steps - self.budget.left()
    }

    /// The largest number of expansions that waited for a different
    /// expansion.
    pub fn deepest_nesting(&self) -> usize {
        self.deepest
    }

    /// The bytes that count for [`Limits::live_bytes`] now.
    pub fn live_bytes(&self) -> usize {
        self.meter.used()
    }

    /// The texts of `\message`, `\show` and `\write` to the terminal or the
    /// log, in the order of the run.
    pub fn messages(&self) -> &[String] {
        &self.messages
    }

    /// The problems that the run reported, in the order of the run.
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    /// The boxes whose contents do not agree with their size, in the order of
    /// the run. The engine keeps as many of them as [`Limits::problems`].
    pub fn bad_boxes(&self) -> &[BadBox] {
        &self.bad_boxes
    }

    /// The files that `\write` made, by name. The engine writes no file to the
    /// host.
    pub fn written(&self) -> &BTreeMap<String, Vec<u8>> {
        &self.written
    }

    pub(crate) fn charge(&mut self, cost: usize) -> Run<()> {
        let cost = NonZeroU64::new(cost as u64).unwrap_or(NonZeroU64::MIN);
        let before = self.budget.left();
        self.budget.spend(cost)?;
        let after = self.budget.left();
        debug_assert!(after < before, "each step makes the budget smaller");
        if after <= self.next_deadline_check {
            const DEADLINE_INTERVAL: u64 = 1 << 16;
            self.next_deadline_check = after.saturating_sub(DEADLINE_INTERVAL);
            if Context::check_deadline_at(self.config.limits.deadline).is_err() {
                return Err(Halt::Limit(Limit::Deadline));
            }
        }
        Ok(())
    }

    pub(crate) fn nested<T>(&mut self, body: impl FnOnce(&mut Self) -> Run<T>) -> Run<T> {
        self.nesting += 1;
        self.deepest = self.deepest.max(self.nesting);
        if self.nesting > self.config.limits.nesting {
            return Err(Halt::Limit(Limit::Nesting));
        }
        let result = body(self);
        self.nesting -= 1;
        result
    }

    pub(crate) fn report(&mut self, problem: Problem, detail: impl AsRef<str>) -> Run<()> {
        let mut text = ClippedDetail::new();
        let _ = text.write_str(detail.as_ref());
        self.add_diagnostic(problem, text)
    }

    pub(crate) fn report_token(&mut self, problem: Problem, token: Option<Token>) -> Run<()> {
        let mut detail = ClippedDetail::new();
        if let Some(token) = token {
            let _ = self.write_token(&mut detail, token);
        }
        self.add_diagnostic(problem, detail)
    }

    pub(crate) fn add_diagnostic(&mut self, problem: Problem, detail: ClippedDetail) -> Run<()> {
        self.charge(detail.len())?;
        if self.diagnostics.len() >= self.config.limits.problems {
            return Err(Halt::Limit(Limit::Problems));
        }
        let file = self
            .sources()
            .find(|source| source.origin == Origin::File)
            .map(|source| (source.name.clone(), source.number));
        let (file, line) = file.unwrap_or_else(|| ("".into(), 0));
        self.diagnostics.push(Diagnostic {
            problem,
            detail: self.config.encoding.to_host_text(detail.into_text()),
            file,
            line,
        });
        Ok(())
    }

    pub(crate) fn sources(&self) -> impl Iterator<Item = &Source> {
        self.frames.iter().rev().filter_map(|frame| match frame {
            Frame::Source(source) => Some(&**source),
            _ => None,
        })
    }

    /// Forgets the frames at the top that have no more tokens, and returns the
    /// number of frames that stay.
    pub(crate) fn open_frames(&mut self) -> usize {
        while let Some(top) = self.frames.last()
            && match top {
                Frame::Pending { count } => *count == 0,
                Frame::Tokens { at, end, .. } => at == end,
                Frame::Call { code, at, .. } => *at == code.code.len(),
                Frame::Template { .. } | Frame::Source(_) => false,
            }
        {
            self.frames.pop();
        }
        self.frames.len()
    }

    pub(crate) fn push_frame(&mut self, frame: Frame) -> Run<()> {
        if self.open_frames() >= self.config.limits.input_depth {
            return Err(Halt::Limit(Limit::InputDepth));
        }
        self.frames.push(frame);
        Ok(())
    }

    /// Forgets the template before the text of an entry when it has no more
    /// tokens. The braces of the entry count from here on.
    pub(crate) fn end_template(&mut self) {
        self.open_frames();
        while let Some(Frame::Template { list, at }) = self.frames.last()
            && *at == list.tokens().len()
        {
            self.frames.pop();
            self.align_state = 0;
            self.open_frames();
        }
    }

    /// Gives a token back, so that the next read returns it. A token that a
    /// command gives back loses the effect of `\noexpand`.
    pub(crate) fn back(&mut self, token: Token) -> Run<()> {
        self.end_template();
        self.align_state = self.align_state.wrapping_sub(brace_change(token));
        self.push_pending(token.plain())
    }

    /// Adds a token to the input that no command read before.
    pub(crate) fn push_pending(&mut self, token: Token) -> Run<()> {
        if let Some(Frame::Pending { count }) = self.frames.last_mut() {
            *count += 1;
        } else {
            self.push_frame(Frame::Pending { count: 1 })?;
        }
        self.check_pending(self.pending.len())?;
        self.pending.push(token);
        Ok(())
    }

    pub(crate) fn push_list(&mut self, list: TokenList) -> Run<()> {
        let end = list.tokens().len();
        if end == 0 {
            return Ok(());
        }
        self.push_frame(Frame::Tokens { list, at: 0, end })
    }

    pub(crate) fn push_string(&mut self, text: &str) -> Run<()> {
        self.charge(text.len())?;
        text.chars()
            .rev()
            .try_for_each(|ch| self.back(Token::of_text(ch)))
    }

    pub(crate) fn push_scratch(&mut self, token: Token) -> Run<()> {
        self.check_pending(self.scratch.len())?;
        self.scratch.push(token);
        Ok(())
    }

    pub(crate) fn take_scratch(&mut self, base: usize) -> Run<TokenList> {
        let list = TokenList::new(&self.scratch[base..], &self.meter)?;
        self.scratch.truncate(base);
        Ok(list)
    }

    pub(crate) fn check_pending(&self, len: usize) -> Run<()> {
        if len >= self.config.limits.pending_tokens {
            return Err(Halt::Limit(Limit::PendingTokens));
        }
        Ok(())
    }

    pub(crate) fn source(
        &self,
        name: &str,
        origin: Origin,
        text: Rc<[u8]>,
        encoding: Encoding,
    ) -> Run<Source> {
        Source::new(name.into(), origin, text, encoding, &self.meter)
    }

    pub(crate) fn top_source(&mut self) -> Run<Option<&mut Source>> {
        let is_source = |frame: &Frame| matches!(frame, Frame::Source(_));
        let at = self.frames.iter().rposition(is_source).unwrap_or(0);
        self.charge(self.frames.len() - at)?;
        Ok(match self.frames.get_mut(at) {
            Some(Frame::Source(source)) => Some(source),
            _ => None,
        })
    }

    /// Each token of a run comes from this function, and each turn of its loop
    /// pays for one step.
    pub(crate) fn fetch(&mut self) -> Run<Option<Token>> {
        loop {
            self.charge(1)?;
            let token = match self.frames.last_mut() {
                None => return Ok(None),
                Some(Frame::Pending { count }) => {
                    if *count == 0 {
                        self.frames.pop();
                        continue;
                    }
                    *count -= 1;
                    match self.pending.pop() {
                        Some(token) => token,
                        None => continue,
                    }
                }
                Some(Frame::Tokens { list, at, end }) => {
                    if at == end {
                        self.frames.pop();
                        continue;
                    }
                    *at += 1;
                    list.tokens()[*at - 1]
                }
                Some(Frame::Template { list, at }) => {
                    let Some(token) = list.tokens().get(*at) else {
                        self.end_template();
                        continue;
                    };
                    *at += 1;
                    *token
                }
                Some(Frame::Call {
                    code,
                    at,
                    arguments,
                    ends,
                }) => {
                    let Some(word) = code.code.get(*at) else {
                        self.frames.pop();
                        continue;
                    };
                    *at += 1;
                    match word.op() {
                        Op::Token(token) => token,
                        Op::Argument(number) => {
                            let start = match number {
                                0 => 0,
                                _ => ends[number - 1] as usize,
                            };
                            let end = ends[number] as usize;
                            if start < end {
                                let list = arguments.clone();
                                self.push_frame(Frame::Tokens {
                                    list,
                                    at: start,
                                    end,
                                })?;
                            }
                            continue;
                        }
                        Op::Undelimited | Op::Delimited(_) | Op::Sign(_) => continue,
                    }
                }
                Some(Frame::Source(source)) => {
                    match source.line.next(&self.vars, &mut self.names)? {
                        Lexed::Token(token) => token,
                        Lexed::Invalid(ch) => {
                            self.report(
                                Problem::InvalidCharacter,
                                ch.escape_unicode().to_string(),
                            )?;
                            continue;
                        }
                        Lexed::EndOfLine => {
                            if !self.next_line()? {
                                self.end_scan(None)?;
                            }
                            continue;
                        }
                    }
                }
            };
            if self.scanning != Scanning::Normal && self.is_outer(token) {
                self.end_scan(Some(token))?;
                return Ok(Some(Token::SPACE));
            }
            if self.align_state == 0 && self.ends_cell(token)? {
                continue;
            }
            self.align_state = self.align_state.wrapping_add(brace_change(token));
            return Ok(Some(token));
        }
    }

    fn end_scan(&mut self, outer: Option<Token>) -> Run<()> {
        let scanning = self.scanning;
        if scanning != Scanning::Normal {
            self.back_some(outer)?;
        }
        match scanning {
            Scanning::Normal => Ok(()),
            Scanning::Skipping(test) => {
                self.report(Problem::IncompleteConditional, test.name())?;
                self.back(Token::FI)
            }
            Scanning::Absorbing => {
                self.report(Problem::EndInScan, "")?;
                self.push_pending(Token::RIGHT_BRACE)
            }
            Scanning::Defining(name) => {
                self.report_token(Problem::EndInScan, Some(name))?;
                self.push_pending(Token::RIGHT_BRACE)
            }
            Scanning::Aligning(name) => {
                self.report_token(Problem::EndInScan, Some(name))?;
                self.push_pending(Token::RIGHT_BRACE)?;
                self.push_pending(Token::name(Name::FROZEN_CR))?;
                self.align_state = PREAMBLE;
                Ok(())
            }
            Scanning::Matching(name, _) => {
                self.report_token(Problem::EndInScan, Some(name))?;
                self.scanning = Scanning::Matching(name, Paragraph::Inserted);
                self.back(self.par_token())
            }
        }
    }

    pub(crate) fn par_token(&self) -> Token {
        Token::name(self.names.par)
    }

    fn next_line(&mut self) -> Run<bool> {
        let end = self.end_line_char();
        let Some(Frame::Source(source)) = self.frames.last_mut() else {
            return Ok(false);
        };
        if !source.ended
            && let Some(size) = source.next_line(end)
        {
            self.charge(size)?;
            return Ok(true);
        }
        if !source.everyeof_done {
            source.everyeof_done = true;
            source.ended = true;
            let list = self.vars.toks(ToksParam::EveryEof);
            if !list.tokens().is_empty() {
                self.push_list(list)?;
                return Ok(true);
            }
        }
        self.frames.pop();
        Ok(false)
    }

    pub(crate) fn end_line_char(&self) -> Option<char> {
        self.char_param(IntParam::EndLineChar)
    }

    pub(crate) fn char_param(&self, param: IntParam) -> Option<char> {
        let code = u32::try_from(self.vars.int(param)).ok()?;
        char::from_u32(code)
    }

    fn is_outer(&self, token: Token) -> bool {
        matches!(self.macro_of(token), Some(code) if code.prefixes.outer)
            || token == Token::name(Name::END_WRITE)
            || token == Token::name(Name::END_TEMPLATE)
    }

    pub(crate) fn macro_of(&self, token: Token) -> Option<&Rc<Macro>> {
        match self.meanings.assigned(0, token.as_name()?.index())? {
            Meaning::Macro(code) if !token.is_frozen() => Some(code),
            _ => None,
        }
    }

    pub(crate) fn meaning(&self, token: Token) -> Meaning {
        match token.as_name() {
            Some(name) if !token.is_frozen() => self.meanings.get(0, name.index()),
            _ => Meaning::Cmd(self.cmd(token)),
        }
    }

    pub(crate) fn cmd(&self, token: Token) -> Cmd {
        if let Some((ch, cat)) = token.as_char() {
            return Cmd::Char(ch, cat);
        }
        if token.is_frozen() {
            return Cmd::Frozen;
        }
        let index = token.as_name().map_or(0, Name::index);
        match self.meanings.assigned(0, index) {
            Some(Meaning::Cmd(cmd)) => *cmd,
            Some(Meaning::Macro(_)) => Cmd::Macro,
            None => Cmd::Undefined,
        }
    }

    pub(crate) fn define(&mut self, name: Name, cmd: Cmd, global: bool) -> Run<()> {
        self.meanings
            .set(0, name.index(), Meaning::Cmd(cmd), global)
    }

    pub(crate) fn enter_group(&mut self, kind: GroupKind, data: GroupData) -> Run<()> {
        if self.groups.len() >= self.config.limits.open_blocks {
            return Err(Halt::Limit(Limit::OpenBlocks));
        }
        self.groups.push(Group {
            kind,
            after_group_start: self.after_group.len(),
            data,
        });
        self.meanings.enter();
        self.vars.enter();
        self.shapes.enter();
        Ok(())
    }

    pub(crate) fn leave_group(&mut self) -> Run<Option<Group>> {
        let Some(group) = self.groups.pop() else {
            return Ok(None);
        };
        let saved = self.saved_values.used();
        self.meanings.leave();
        self.vars.leave();
        self.shapes.leave();
        self.charge(saved - self.saved_values.used())?;
        while self.after_group.len() > group.after_group_start
            && let Some(token) = self.after_group.pop()
        {
            self.back(token)?;
        }
        Ok(Some(group))
    }

    /// Starts a new list in the current list.
    pub(crate) fn push_level(&mut self, mode: Mode) -> Run<()> {
        if self.nest.len() >= self.config.limits.open_blocks {
            return Err(Halt::Limit(Limit::OpenBlocks));
        }
        let mut level = Level::new(mode, &self.meter);
        level.line = self.line_number()?;
        self.nest.push(std::mem::replace(&mut self.list, level));
        Ok(())
    }

    /// Ends the current list and returns its nodes.
    pub(crate) fn pop_level(&mut self) -> Nodes {
        let around = self
            .nest
            .pop()
            .unwrap_or_else(|| Level::new(Mode::Vertical, &self.meter));
        std::mem::replace(&mut self.list, around).nodes
    }

    pub(crate) fn line_number(&mut self) -> Run<u32> {
        Ok(self.top_source()?.map_or(0, |source| source.number))
    }

    /// Records a character for [`Engine::run_text`].
    pub(crate) fn record_text(&mut self, ch: char) -> Run<()> {
        if self.transcript.is_some() {
            self.add_output(ch.len_utf8())?;
        }
        if let Some(text) = &mut self.transcript {
            text.push(ch);
        }
        Ok(())
    }

    pub(crate) fn spelling(&self, name: Name) -> &Spelling {
        self.names.spelling(name)
    }

    pub(crate) fn shape(&self, shape: Shape) -> ShapeValues {
        self.shapes.get(0, shape as usize)
    }
}

/// The value of [`Engine::align_state`] outside a cell. No number of braces in
/// a program brings it to zero.
pub(crate) const NO_CELL: i32 = 1_000_000;
/// The value of [`Engine::align_state`] in the preamble of an alignment.
pub(crate) const PREAMBLE: i32 = -1_000_000;

fn brace_change(token: Token) -> i32 {
    if token.is(Cat::BeginGroup) {
        1
    } else if token.is(Cat::EndGroup) {
        -1
    } else {
        0
    }
}

const MAX_UTC_OFFSET_MINUTES: i32 = 24 * 60 - 1;

/// The year of `\pdfcreationdate` has four digits.
const MAX_YEAR: i64 = 9_999;

fn local_time(time: Timestamp) -> ((i64, u8, u8), i64) {
    const DAY: i64 = 86_400;
    let offset = i64::from(time.utc_offset_minutes) * 60;
    let seconds = time.unix_seconds.saturating_add(offset);
    let (year, month, day) = civil_date(seconds.div_euclid(DAY));
    let year = year.clamp(0, MAX_YEAR);
    ((year, month, day), seconds.rem_euclid(DAY))
}
