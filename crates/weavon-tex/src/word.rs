//! The characters of a horizontal list, with the ligatures and the kerns that
//! the program of a font makes.

use crate::engine::{Cmd, Engine, Run};
use crate::fonts::FontDimen;
use crate::list::Mode;
use crate::node::{Discretionary, GlueKind, Glyph, KernKind, Language, Ligature, Node, Whatsit};
use crate::pack::BoxSpec;
use crate::primitives::{Command, GlueParam, IntParam, Primitive};
use crate::scaled::{Glue, Scaled};
use crate::store::Scalars;
use crate::tfm::{LigatureOp, Pair};
use crate::token::{Cat, Shared, Token};

/// A character that waits at the right of the cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waiting {
    Input(u8),
    /// A character that a ligature command made, with the input character that
    /// it replaces.
    Made(u8, Option<u8>),
    /// A character code that no font can have.
    Missing(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    /// Read the next character.
    Look,
    /// Apply the font program to the characters at the cursor.
    Join(Option<u8>),
    /// Move the cursor over the character that waits.
    Move,
    /// The character that waits is the last part of a ligature.
    Absorb,
}

#[derive(Debug)]
struct Word {
    font: u16,
    /// The character at the left of the cursor. `None` is the left boundary.
    left: Option<u8>,
    /// The index of the first node that belongs to `left`.
    start: usize,
    is_ligature: bool,
    left_hit: bool,
    right_hit: bool,
    boundary: Option<u8>,
    /// The last character that waits is the next one.
    waiting: Vec<Waiting>,
}

impl Engine<'_> {
    /// Runs a command that adds a character, or `\noboundary`, in a horizontal
    /// list. Then it reads the characters after it, up to the first token that
    /// is not a character.
    pub(crate) fn run_word(&mut self, token: Token) -> Run<()> {
        let mut token = token;
        let mut has_left_boundary = true;
        if self.cmd(token) == Cmd::Primitive(Primitive::Command(Command::NoBoundary)) {
            let Some(next) = self.next_expanded()? else {
                return Ok(());
            };
            if !self.starts_character(next) {
                self.again = Some(next);
                return Ok(());
            }
            token = next;
            has_left_boundary = false;
        }
        let Some(first) = self.read_character(token)? else {
            return Ok(());
        };
        if self.list.mode == Mode::Horizontal {
            self.fix_language()?;
        }
        let font = self.current_font() as u16;
        let metrics = &self.font(font).metrics;
        let has_left_boundary = has_left_boundary && metrics.program_of(None).is_some();
        let mut word = Word {
            font,
            left: None,
            start: self.list.nodes.len(),
            is_ligature: false,
            left_hit: false,
            right_hit: false,
            boundary: metrics.boundary,
            waiting: vec![waiting_of(first)],
        };
        let mut step = match u8::try_from(first as u32) {
            Ok(code) if has_left_boundary => Step::Join(Some(code)),
            _ => Step::Move,
        };
        loop {
            self.charge(1)?;
            step = match step {
                Step::Look => {
                    let next = self.next_expanded()?;
                    match next {
                        Some(next) if self.starts_character(next) => {
                            let Some(ch) = self.read_character(next)? else {
                                return Ok(());
                            };
                            word.waiting.push(waiting_of(ch));
                            let code = u8::try_from(ch as u32).ok();
                            let false_boundary = self.font(font).metrics.false_boundary;
                            Step::Join(code.filter(|_| code != false_boundary))
                        }
                        _ => {
                            let command = next.map(|next| self.cmd(next));
                            let no_boundary = Primitive::Command(Command::NoBoundary);
                            if command == Some(Cmd::Primitive(no_boundary)) {
                                word.boundary = None;
                            }
                            self.again = next;
                            Step::Join(word.boundary)
                        }
                    }
                }
                Step::Join(right) => self.join(&mut word, right)?,
                Step::Move => {
                    word.start = self.list.nodes.len();
                    match word.waiting.last() {
                        None => return Ok(()),
                        Some(Waiting::Input(code) | Waiting::Made(code, _)) => {
                            word.left = Some(*code);
                            Step::Absorb
                        }
                        Some(Waiting::Missing(code)) => {
                            let code = *code;
                            return self.report_missing_char(font, code);
                        }
                    }
                }
                Step::Absorb => match word.waiting.pop() {
                    Some(Waiting::Made(_, original)) => {
                        word.is_ligature = true;
                        if let Some(code) = original {
                            self.push_glyph(font, code)?;
                        }
                        match word.waiting.last() {
                            Some(Waiting::Input(code) | Waiting::Made(code, _)) => {
                                Step::Join(Some(*code))
                            }
                            _ if original.is_some() => Step::Look,
                            _ => Step::Join(word.boundary),
                        }
                    }
                    Some(Waiting::Input(code)) => {
                        if !self.font(font).metrics.exists(code) {
                            return self.report_missing_char(font, u32::from(code));
                        }
                        self.push_glyph(font, code)?;
                        Step::Look
                    }
                    Some(Waiting::Missing(_)) | None => return Ok(()),
                },
            };
        }
    }

    /// Applies one command of the font program to the pair at the cursor.
    fn join(&mut self, word: &mut Word, right: Option<u8>) -> Run<Step> {
        let Some(right) = right else {
            self.finish_character(word, word.right_hit)?;
            return Ok(Step::Move);
        };
        let (pair, read) = self.font(word.font).metrics.pair(word.left, right);
        self.charge(read)?;
        let op = match pair {
            Some(Pair::Ligature(op)) => op,
            _ => {
                self.finish_character(word, word.right_hit)?;
                if let Some(Pair::Kern(size)) = pair {
                    self.list.nodes.push(Node::Kern(size, KernKind::Font))?;
                }
                return Ok(Step::Move);
            }
        };
        if word.left.is_none() {
            word.left_hit = true;
        } else if word.waiting.is_empty() {
            word.right_hit = true;
        }
        let LigatureOp {
            code,
            keeps_left,
            keeps_right,
            moves,
        } = op;
        let mut next = right;
        match (keeps_left, keeps_right, moves) {
            (false, true, 0 | 1) => {
                word.left = Some(code);
                word.is_ligature = true;
            }
            (true, false, 0 | 1) => {
                next = code;
                match word.waiting.pop() {
                    None => {
                        word.boundary = None;
                        word.waiting.push(Waiting::Made(code, None));
                    }
                    Some(Waiting::Input(original)) => {
                        word.waiting.push(Waiting::Made(code, Some(original)));
                    }
                    Some(Waiting::Made(_, original)) => {
                        word.waiting.push(Waiting::Made(code, original));
                    }
                    Some(Waiting::Missing(_)) => {}
                }
            }
            (true, true, 0) => {
                next = code;
                self.check_pending(word.waiting.len())?;
                word.waiting.push(Waiting::Made(code, None));
            }
            (true, true, 1 | 2) => {
                self.finish_character(word, false)?;
                word.start = self.list.nodes.len();
                word.left = Some(code);
                word.is_ligature = true;
            }
            _ => {
                word.left = Some(code);
                word.is_ligature = true;
                if word.waiting.is_empty() {
                    self.finish_character(word, word.right_hit)?;
                    return Ok(Step::Move);
                }
                return Ok(Step::Absorb);
            }
        }
        let is_before_the_new_character = keeps_left && keeps_right && moves == 1;
        if moves == 0 || is_before_the_new_character {
            return Ok(Step::Join(Some(next)));
        }
        self.finish_character(word, word.right_hit)?;
        Ok(Step::Move)
    }

    /// Completes the character at the left of the cursor.
    fn finish_character(&mut self, word: &mut Word, right_hit: bool) -> Run<()> {
        let Some(left) = word.left else {
            return Ok(());
        };
        let hyphen = self.font(word.font).hyphen_char;
        let ends_with_hyphen = self.list.nodes.len() > word.start
            && matches!(self.list.nodes.last(), Some(Node::Char(glyph)) if i32::from(glyph.code) == hyphen);
        if word.is_ligature {
            let original: Vec<u8> = self.list.nodes[word.start..]
                .iter()
                .filter_map(|node| match node {
                    Node::Char(glyph) => Some(glyph.code),
                    _ => None,
                })
                .collect();
            let right_boundary = right_hit && word.waiting.is_empty();
            let ligature = self.new_ligature(
                Glyph {
                    font: word.font,
                    code: left,
                },
                &original,
                word.left_hit,
                right_boundary,
            )?;
            self.list.nodes.truncate(word.start);
            self.list.nodes.push(ligature)?;
            word.left_hit = false;
            word.right_hit &= !right_boundary;
            word.is_ligature = false;
        }
        if ends_with_hyphen && self.list.mode == Mode::Horizontal {
            let parts = self.hold(Discretionary {
                pre: Default::default(),
                post: Default::default(),
                replace: 0,
            })?;
            self.list.nodes.push(Node::Discretionary(parts))?;
        }
        Ok(())
    }

    pub(crate) fn new_ligature(
        &self,
        glyph: Glyph,
        original: &[u8],
        left_boundary: bool,
        right_boundary: bool,
    ) -> Run<Node> {
        Ok(Node::Ligature(self.hold(Ligature {
            glyph,
            original: Shared::new(original, &self.meter)?,
            left_boundary,
            right_boundary,
        })?))
    }

    fn push_glyph(&mut self, font: u16, code: u8) -> Run<()> {
        self.list.nodes.push(Node::Char(Glyph { font, code }))
    }

    fn starts_character(&self, token: Token) -> bool {
        matches!(
            self.cmd(token),
            Cmd::Char(_, Cat::Letter | Cat::Other)
                | Cmd::CharDef(_)
                | Cmd::Primitive(Primitive::Command(Command::Char))
        )
    }

    /// Reads the character of a token for which
    /// [`starts_character`](Self::starts_character) is `true`.
    fn read_character(&mut self, token: Token) -> Run<Option<char>> {
        let ch = match self.cmd(token) {
            Cmd::Char(ch, _) | Cmd::CharDef(ch) => ch,
            Cmd::Primitive(Primitive::Command(Command::Char)) => self.scan_char_code()?,
            _ => return Ok(None),
        };
        let code = self.vars.scalar(Scalars::SpaceFactorCode, ch as u32);
        self.list.add_character(code);
        self.record_text(ch)?;
        Ok(Some(ch))
    }

    /// Makes a character node. A character that the font does not have gives a
    /// message only.
    pub(crate) fn new_glyph(&mut self, font: u16, code: u8) -> Run<Option<Node>> {
        if self.font(font).metrics.exists(code) {
            return Ok(Some(Node::Char(Glyph { font, code })));
        }
        self.report_missing_char(font, u32::from(code))?;
        Ok(None)
    }

    pub(crate) fn language_with(&self, number: i32) -> Language {
        let minimum = |param| self.vars.int(param).clamp(1, 63) as u8;
        Language {
            number: u8::try_from(number).unwrap_or(0),
            left_min: minimum(IntParam::LeftHyphenMin),
            right_min: minimum(IntParam::RightHyphenMin),
        }
    }

    /// Adds a note for the hyphenation when `\language` changed in the
    /// paragraph.
    fn fix_language(&mut self) -> Run<()> {
        let language = self.language_with(self.vars.int(IntParam::Language));
        if language.number == self.list.language.number {
            return Ok(());
        }
        self.list.language = language;
        self.append_whatsit(Whatsit::Language(language))
    }

    /// Adds the glue of a space. With `adjusts`, the space factor changes it.
    pub(crate) fn append_space(&mut self, adjusts: bool) -> Run<()> {
        self.record_text(' ')?;
        let factor = match self.list.mode.is_horizontal() && adjusts {
            true => self.list.space_factor,
            false => 1000,
        };
        let sentence = self.vars.glue(GlueParam::XSpaceSkip);
        if factor >= 2000 && !sentence.is_zero() {
            let node = Node::param(sentence, GlueParam::XSpaceSkip);
            return self.list.nodes.push(node);
        }
        let space = self.vars.glue(GlueParam::SpaceSkip);
        let font = self.font(self.current_font() as u16);
        let glue = if space.is_zero() { font.space() } else { space };
        if factor == 1000 {
            let node = match space.is_zero() {
                true => Node::Glue(glue, GlueKind::Normal),
                false => Node::param(glue, GlueParam::SpaceSkip),
            };
            return self.list.nodes.push(node);
        }
        let extra = match factor {
            2000.. => font.text_dimen(FontDimen::ExtraSpace),
            _ => Scaled::ZERO,
        };
        let glue = Glue {
            width: glue.width + extra,
            stretch: glue.stretch.ratio(factor, 1000),
            shrink: glue.shrink.ratio(1000, factor),
            ..glue
        };
        self.list.nodes.push(Node::Glue(glue, GlueKind::Normal))
    }

    pub(crate) fn append_italic_correction(&mut self) -> Run<()> {
        let kern = match self.list.nodes.last() {
            _ if self.list.mode.is_math() => Node::Kern(Scaled::ZERO, KernKind::Font),
            Some(Node::Char(glyph)) => {
                Node::Kern(self.char_info(*glyph).italic, KernKind::Explicit)
            }
            Some(Node::Ligature(ligature)) => {
                Node::Kern(self.char_info(ligature.glyph).italic, KernKind::Explicit)
            }
            _ => return Ok(()),
        };
        self.list.nodes.push(kern)
    }

    /// Runs `\accent`. The TeXbook gives the position of the accent in
    /// chapter 9.
    pub(crate) fn append_accent(&mut self) -> Run<()> {
        let ch = self.scan_char_code()?;
        let font = self.current_font() as u16;
        let Some(accent) = self.new_text_glyph(font, ch)? else {
            return Ok(());
        };
        let x_height = self.font(font).text_dimen(FontDimen::XHeight);
        let accent_slant = self.slant(font);
        self.run_assignments()?;
        let font = self.current_font() as u16;
        let next = self.next_after_filler()?;
        let base = match next {
            Some(next) if self.starts_character(next) => match self.read_character(next)? {
                Some(ch) => self.new_text_glyph(font, ch)?,
                None => None,
            },
            next => {
                self.back_some(next)?;
                None
            }
        };
        let width = |engine: &Self, node: &Node| match node {
            Node::Char(glyph) => engine.char_info(*glyph),
            _ => crate::tfm::CharInfo::NONE,
        };
        let Some(base) = base else {
            self.list.space_factor = 1000;
            return self.list.nodes.push(accent);
        };
        let accent_width = width(self, &accent).width;
        let info = width(self, &base);
        let slant = self.slant(font);
        let accent = if info.height == x_height {
            accent
        } else {
            let mut nodes = self.nodes();
            nodes.push(accent)?;
            let mut boxed = self.hpack(nodes, BoxSpec::Natural)?;
            boxed.shift = x_height - info.height;
            Node::Box(self.boxed(boxed)?)
        };
        let middle = f64::from((info.width - accent_width).0) / 2.0;
        let rise = f64::from(info.height.0) * slant - f64::from(x_height.0) * accent_slant;
        let before = Scaled((middle + rise).round() as i32);
        let after = -accent_width - before;
        self.list.nodes.extend([
            Node::Kern(before, KernKind::Accent),
            accent,
            Node::Kern(after, KernKind::Accent),
            base,
        ])?;
        self.list.space_factor = 1000;
        Ok(())
    }

    fn slant(&self, font: u16) -> f64 {
        f64::from(self.font(font).text_dimen(FontDimen::Slant).0) / 65_536.0
    }

    fn new_text_glyph(&mut self, font: u16, ch: char) -> Run<Option<Node>> {
        match u8::try_from(ch as u32) {
            Ok(code) => self.new_glyph(font, code),
            Err(_) => {
                self.report_missing_char(font, ch as u32)?;
                Ok(None)
            }
        }
    }

    /// Runs the assignments between `\accent` and its character, or after a
    /// display.
    pub(crate) fn run_assignments(&mut self) -> Run<()> {
        while let Some(token) = self.next_after_filler()? {
            let cmd = self.cmd(token);
            let set_box = cmd == Cmd::Primitive(Primitive::Command(Command::SetBox));
            if !set_box && !Self::starts_assignment(cmd) {
                return self.back(token);
            }
            self.set_box_allowed = false;
            self.run_assignment(token)?;
            self.set_box_allowed = true;
        }
        Ok(())
    }
}

fn waiting_of(ch: char) -> Waiting {
    match u8::try_from(ch as u32) {
        Ok(code) => Waiting::Input(code),
        Err(_) => Waiting::Missing(ch as u32),
    }
}
