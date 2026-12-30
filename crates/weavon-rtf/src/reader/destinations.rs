use std::collections::HashMap;

use crate::CrateResult as Result;
use weavon_archive::media::sha1_hex;
use weavon_ast::slicing::SliceExt as _;
use weavon_ast::{Attr, Inline, MetaValue, Target};
use weavon_core::MediaItem;
use weavon_core::shared::IntoText as _;

use super::{
    Level, Output, Paragraph, Parser, State, Style, destination, format_enabled, format_flag,
};
use crate::lexer::{CodePage, Token, Word};

impl Parser<'_> {
    #[allow(
        clippy::too_many_arguments,
        reason = "the recursive walk passes the token range, the state, the output and the link to each group level"
    )]
    pub(super) fn group(
        &mut self,
        tokens: &[Token<'_>],
        name: Word,
        start: usize,
        end: usize,
        state: State,
        output: &mut Output,
        link: Option<&str>,
    ) -> Result<bool> {
        let at = self.budget.trace.at;
        match name {
            Word::Fonttbl => self.fonts(tokens, start, end),
            Word::Stylesheet => self.stylesheet(tokens, start, end),
            Word::Listtable => {
                for (start, end) in named(tokens, start, end, Word::List) {
                    if let Some(id) = number(tokens, start, end, Word::Listid) {
                        let levels = named(tokens, start, end, Word::Listlevel)
                            .map(|(start, end)| Level {
                                kind: number(tokens, start, end, Word::Levelnfc).unwrap_or(23),
                                start: number(tokens, start, end, Word::Levelstartat).unwrap_or(1),
                            })
                            .collect();
                        self.definitions.lists.set(id, levels);
                    }
                }
            }
            Word::Listoverridetable => {
                let native = self.context.compat_mode().is_native();
                for (start, end) in named(tokens, start, end, Word::Listoverride) {
                    if let (Some(id), Some(list)) = (
                        number(tokens, start, end, Word::Ls),
                        number(tokens, start, end, Word::Listid)
                            // Pandoc finds the list when it reads the override.
                            .filter(|list| native || self.definitions.lists.get(*list).is_some()),
                    ) {
                        let start = named(tokens, start, end, Word::Lfolevel).next().and_then(
                            |(start, end)| number(tokens, start, end, Word::Levelstartat),
                        );
                        self.definitions.overrides.set(id, (list, start));
                        self.definitions.legacy.remove(id);
                    }
                }
            }
            Word::Pn => {
                if let Some(id) = number(tokens, start, end, Word::Ls) {
                    let mut kind = 0;
                    for token in direct(tokens, start, end) {
                        kind = match token {
                            Token::Word(Word::Pnlvlblt, _) => 23,
                            Token::Word(Word::Pnucrm, _) => 1,
                            Token::Word(Word::Pnlcrm, _) => 2,
                            Token::Word(Word::Pnucltr, _) => 3,
                            Token::Word(Word::Pnlcltr, _) => 4,
                            _ => kind,
                        };
                    }
                    let first = number(tokens, start, end, Word::Pnstart).unwrap_or(1);
                    // Word does not give this group a level of its own.
                    let native = self.context.compat_mode().is_native();
                    let level = number(tokens, start, end, Word::Ilvl).filter(|_| !native);
                    let level = self.depth(level.unwrap_or_default())?;
                    let levels = self.definitions.legacy.entry_or_default(id);
                    let props = Level { kind, start: first };
                    if let Some((_, slot)) = levels.iter_mut().find(|(k, _)| *k == level) {
                        *slot = props;
                    } else {
                        levels.push((level, props));
                    }
                }
            }
            Word::Listtext => {
                self.paragraph(output, link)?;
                output.marker = Some(at);
            }
            Word::Info => self.info(tokens, start, end, state)?,
            Word::Generator => self.metadata(name, tokens, start, end, state)?,
            Word::Bkmkstart | Word::Bkmkend => {
                let id = self.destination_text(tokens, start, end, state)?;
                let compat = self.context.compat_mode().is_compat();
                let open = if compat {
                    &output.runs.anchor
                } else {
                    &output.bookmark
                };
                if name == Word::Bkmkstart || open.as_ref() == Some(&id) {
                    let id = (name == Word::Bkmkstart).then_some(id);
                    if compat {
                        output.runs.flush(link);
                        output.runs.anchor = id;
                    } else {
                        output.bookmark_part(link);
                        output.bookmark = id;
                    }
                }
            }
            Word::Footnote => {
                output.high_surrogate = None;
                if state.hidden {
                    return Ok(true);
                }
                let state_in_note = State {
                    para: Paragraph::default(),
                    cell_note: (state.para.table > 0 || state.cell_note)
                        && self.context.compat_mode().is_native()
                        && !has_cells(tokens, start, end),
                    ..state
                };
                let mut start = start;
                if matches!(tokens.get(start), Some(Token::Word(Word::Chftn, _))) {
                    start += 1;
                    if matches!(tokens.get(start), Some(Token::Symbol('~'))) {
                        start += 1;
                    }
                }
                let depth = self.budget.depth;
                self.budget.depth = depth
                    .checked_sub(1)
                    .ok_or_else(|| crate::app_err("RTF notes are nested too deeply."))?;
                let result = self.blocks(tokens, start, end, state_in_note, false);
                self.budget.depth = depth;
                let (blocks, note_depth) = result?;
                // The last run determines the paragraph's list or table.
                // Include the note depth when the paragraph enters that container.
                output.inline_depth = output.inline_depth.max(note_depth + 1);
                output.para = state.para;
                output.runs.note_run(state.para.level, 0);
                output.runs.at = at;
                output.runs.inline(Inline::Note(blocks), 0, link);
            }
            Word::Field => {
                if !state.html_rtf {
                    self.field(tokens, start, end, state, output)?;
                }
            }
            Word::Pict => {
                if let Some(image) = self.picture(tokens, start, end)? {
                    self.inline(output, state, image, link);
                }
            }
            Word::Shape => {
                let mut cursor = start;
                while cursor < end {
                    if let Token::Open(close) = tokens[cursor] {
                        let (name, start, _) = destination(tokens, cursor + 1, close);
                        if name == Word::Pict {
                            if let Some(image) = self.picture(tokens, start, close)? {
                                self.inline(output, state, image, link);
                            }
                            cursor = close;
                        } else if name == Word::Shptxt {
                            self.walk(tokens, start, close, state, output, link, false)?;
                            cursor = close;
                        } else if name == Word::Shprslt {
                            cursor = close;
                        }
                    }
                    cursor += 1;
                }
            }
            Word::Nesttableprops => {
                self.walk(tokens, start, end, state, output, link, false)?;
            }
            Word::Ignored | Word::Fldinst | Word::Opaque => {}
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn stylesheet(&mut self, tokens: &[Token<'_>], start: usize, end: usize) {
        for (name, start, end) in groups(tokens, start, end) {
            let id = match tokens.get(start.wrapping_sub(1)) {
                Some(Token::Word(Word::S, Some(id))) => *id,
                _ if name == Word::OtherStyle => 0,
                _ => continue,
            };
            let mut style = Style::default();
            for token in direct(tokens, start, end) {
                if let Token::Word(name, number) = token {
                    let value = number.unwrap_or(1);
                    let flag = format_flag(name);
                    style.mask |= flag;
                    style.flags &= !flag;
                    if format_enabled(name, value) {
                        style.flags |= flag;
                    }
                    match name {
                        Word::Sbasedon => style.base = number,
                        Word::Outlinelevel => style.outline = number,
                        Word::Itap => style.table = number,
                        Word::Caps => style.uppercase = Some(value != 0),
                        Word::V => style.hidden = Some(value != 0),
                        Word::F => style.font = number,
                        Word::Ls => style.list = number,
                        Word::Ilvl => style.list_level = number,
                        _ => {}
                    }
                }
            }
            // The last text token contains the style name. Earlier tokens can
            // contain part of the name when it has an escape.
            if let Some(Token::Text(name)) = tokens.get(end.wrapping_sub(1))
                && name.ends_with(';')
            {
                let prefix_end = end - 1;
                let mut prefix = prefix_end;
                while prefix > start
                    && matches!(
                        tokens[prefix - 1],
                        Token::Text(_)
                            | Token::Hex(_)
                            | Token::Word(Word::U | Word::Uc, _)
                            | Token::Symbol(_)
                    )
                {
                    prefix -= 1;
                }
                if prefix < prefix_end {
                    style.prefix = Some((prefix, prefix_end));
                }
            }
            self.definitions.styles.set(id, style);
        }
        self.definitions.resolved = Table::default();
    }

    fn info(&mut self, tokens: &[Token<'_>], start: usize, end: usize, state: State) -> Result<()> {
        for (name, start, end) in groups(tokens, start, end) {
            if name.field().is_some() {
                self.metadata(name, tokens, start, end, state)?;
            } else if name == Word::Upr
                && let Some((start, end)) = named(tokens, start, end, Word::Ud).next()
            {
                let mut state = state;
                if let Some(fallback) = number(tokens, start, end, Word::Uc) {
                    state.fallback = usize::try_from(fallback).unwrap_or_default();
                }
                self.info(tokens, start, end, state)?;
            }
        }
        Ok(())
    }

    fn fonts(&mut self, tokens: &[Token<'_>], start: usize, end: usize) {
        let native = self.context.compat_mode().is_native();
        let mut parts = groups(tokens, start, end);
        parts.push((Word::Other, start, end));
        for (name, start, end) in parts {
            let mut id = match (name, tokens.get(start.wrapping_sub(1))) {
                (Word::F, Some(Token::Word(Word::F, id))) => *id,
                _ => None,
            };
            let mut charset = None;
            let mut code_page = None;
            for token in direct(tokens, start, end).chain([Token::Word(Word::F, None)]) {
                match token {
                    Token::Word(Word::F, font) => {
                        if native
                            && let Some(id) = id
                            && let Some(page) = code_page
                                .or_else(|| charset.and_then(windows_charset_page))
                                .and_then(CodePage::windows)
                        {
                            self.definitions.font_pages.set(id, page);
                        }
                        id = font;
                        charset = None;
                        code_page = None;
                    }
                    Token::Word(Word::Fcharset, value) => charset = value,
                    Token::Word(Word::Cpg, value) => code_page = value,
                    Token::Word(Word::Fmodern, _) => {
                        if let Some(id) = id {
                            self.definitions.fonts.set(id, ());
                        }
                    }
                    _ => {}
                }
            }
        }
    }

    fn metadata(
        &mut self,
        name: Word,
        tokens: &[Token<'_>],
        start: usize,
        end: usize,
        state: State,
    ) -> Result<()> {
        let inlines = self.content(tokens, start, end, state)?;
        if let Some(name) = name.field() {
            self.meta.insert(name, MetaValue::MetaInlines(inlines));
        }
        Ok(())
    }

    fn destination_text(
        &mut self,
        tokens: &[Token<'_>],
        start: usize,
        end: usize,
        state: State,
    ) -> Result<String> {
        let inlines = self.content(tokens, start, end, state)?;
        Ok((weavon_core::shared::stringify(&inlines)).into_string())
    }

    fn content(
        &mut self,
        tokens: &[Token<'_>],
        start: usize,
        end: usize,
        state: State,
    ) -> Result<Vec<Inline>> {
        let mut output = Box::<Output>::default();
        let recorder = self.budget.trace.recorder.take();
        let result = self.walk(tokens, start, end, state, &mut output, None, false);
        self.budget.trace.recorder = recorder;
        result?;
        Ok(output.inlines(None).0)
    }

    fn field(
        &mut self,
        tokens: &[Token<'_>],
        start: usize,
        end: usize,
        state: State,
        output: &mut Output,
    ) -> Result<()> {
        let Some(Token::Open(instruction_end)) =
            tokens.get(start..end).unwrap_or_default().first().copied()
        else {
            return Ok(());
        };
        let (Word::Fldinst, instruction, true) = destination(tokens, start + 1, instruction_end)
        else {
            return Ok(());
        };
        let (instruction_tokens, grouped) = match tokens.get(instruction) {
            Some(Token::Open(close)) if instruction < instruction_end => (
                tokens.get(instruction + 1..*close).unwrap_or_default(),
                true,
            ),
            _ => (
                tokens.get(instruction..instruction_end).unwrap_or_default(),
                false,
            ),
        };
        let url = hyperlink(instruction_tokens, grouped);
        let url = url.as_deref();
        if let Some((first, close)) = named(tokens, instruction_end + 1, end, Word::Fldrslt).next()
        {
            if url.is_some() {
                output.runs.flush(None);
            }
            self.walk(tokens, first, close, state, output, url, false)?;
            if url.is_some() {
                output.runs.set_style(self.style(state), url);
                output.runs.flush(url);
            }
        }
        Ok(())
    }

    fn picture(
        &mut self,
        tokens: &[Token<'_>],
        start: usize,
        end: usize,
    ) -> Result<Option<Inline>> {
        let limit = self.context.limits.max_resource_size;
        let mut format = None;
        let mut width = None;
        let mut height = None;
        let mut binary = false;
        let mut hex = start..start;
        let mut index = start;
        while index < end {
            match tokens.copy_at(index) {
                Token::Open(close) => index = close,
                Token::Word(Word::Pngblip, _) => format = Some(("png", "image/png")),
                Token::Word(Word::Jpegblip, _) => format = Some(("jpg", "image/jpeg")),
                Token::Word(Word::Emfblip, _) => format = Some(("emf", "image/emf")),
                Token::Word(Word::Picwgoal, Some(value)) => width = Some(value),
                Token::Word(Word::Pichgoal, Some(value)) => height = Some(value),
                Token::Binary(text) => binary |= !text.is_empty(),
                Token::Text(_) => {
                    if hex.end != index {
                        hex.start = index;
                    }
                    hex.end = index + 1;
                }
                _ => {}
            }
            index += 1;
        }
        let Some((ext, mime)) = format else {
            return Ok(None);
        };
        let mut media = Vec::new();
        if binary {
            for token in direct(tokens, start, end) {
                if let Token::Binary(text) = token {
                    for character in text.chars() {
                        picture_byte(&mut media, limit, character as u8)?;
                    }
                }
            }
        } else {
            let mut digit = None;
            for token in tokens.at(hex) {
                if let Token::Text(text) = token {
                    for character in text.chars() {
                        if let Some(first) = digit.take() {
                            picture_byte(&mut media, limit, picture_pair(first, Some(character)))?;
                        } else {
                            digit = Some(character);
                        }
                    }
                }
            }
            if let Some(first) = digit {
                picture_byte(&mut media, limit, picture_pair(first, None))?;
            }
        }
        let mut attr = Attr::default();
        for (key, value) in [("width", width), ("height", height)] {
            if let Some(value) = value {
                let inches = value as f64 / 1440.0;
                attr.attributes.push((
                    weavon_core::shared::text_from(key),
                    format!("{inches:?}in").into_text(),
                ));
            }
        }
        let path = weavon_data::concat3(&sha1_hex(&media), ".", ext);
        let item = MediaItem {
            mime_type: weavon_core::shared::text_from(mime),
            contents: media,
        };
        self.media.push((path.clone(), item));
        Ok(Some(Inline::image(
            attr,
            vec![Inline::Str(weavon_core::shared::text_from("image"))],
            Target::new(path, ""),
        )))
    }
}

fn hyperlink(tokens: &[Token<'_>], grouped: bool) -> Option<String> {
    let mut tokens = tokens.iter();
    let text = tokens.find_map(|token| match token {
        Token::Text(text) => Some(*text),
        _ => None,
    })?;
    let rest = text.trim_start().strip_prefix("HYPERLINK")?;
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim_start();
    if rest.is_empty()
        && grouped
        && let (Some(Token::Symbol('\\')), Some(Token::Text(local))) =
            (tokens.next(), tokens.next())
        && let Some(mark) = local
            .strip_prefix('l')
            .filter(|mark| mark.starts_with(char::is_whitespace))
    {
        return Some(weavon_data::concat2("#", field_target(mark.trim_start())));
    }
    Some(field_target(rest).to_owned())
}

fn field_target(text: &str) -> &str {
    if let Some(quoted) = text.strip_prefix('"') {
        quoted.split('"').next().unwrap_or_default()
    } else {
        let text = text.trim_start();
        let end = text.find(char::is_whitespace).unwrap_or(text.len());
        weavon_core::shared::str_to(text, end)
    }
}

fn picture_byte(bytes: &mut Vec<u8>, limit: u64, byte: u8) -> Result<()> {
    if bytes.len() as u64 >= limit {
        return Err(crate::app_err("The RTF picture size limit was exceeded.").into());
    }
    bytes.push(byte);
    Ok(())
}

fn picture_pair(first: char, second: Option<char>) -> u8 {
    match (
        first.to_digit(16),
        second.map(|character| character.to_digit(16)),
    ) {
        (Some(high), Some(Some(low))) => (16 * high + low) as u8,
        (Some(value), None) => value as u8,
        _ => 0,
    }
}

fn groups(tokens: &[Token<'_>], mut start: usize, end: usize) -> Vec<(Word, usize, usize)> {
    let mut groups = Vec::new();
    while start < end {
        let token = tokens.copy_at(start);
        start += 1;
        if let Token::Open(close) = token {
            let (name, first, _) = destination(tokens, start, close);
            groups.push((name, first, close));
            start = close + 1;
        }
    }
    groups
}

fn named(
    tokens: &[Token<'_>],
    start: usize,
    end: usize,
    wanted: Word,
) -> impl Iterator<Item = (usize, usize)> {
    let groups = groups(tokens, start, end).into_iter();
    groups.filter_map(move |(name, start, end)| (name == wanted).then_some((start, end)))
}

pub(super) fn has_cells(tokens: &[Token<'_>], start: usize, end: usize) -> bool {
    direct(tokens, start, end)
        .any(|token| matches!(token, Token::Word(Word::Cell | Word::Nestcell, _)))
}

fn direct<'a>(
    tokens: &[Token<'a>],
    mut start: usize,
    end: usize,
) -> impl Iterator<Item = Token<'a>> {
    std::iter::from_fn(move || {
        while start < end {
            let token = tokens.copy_at(start);
            start += 1;
            match token {
                Token::Open(close) => start = close + 1,
                token => return Some(token),
            }
        }
        None
    })
}

fn windows_charset_page(charset: i64) -> Option<i64> {
    Some(match charset {
        238 => 1250,
        204 => 1251,
        161 => 1253,
        162 => 1254,
        177 => 1255,
        178 => 1256,
        186 => 1257,
        163 => 1258,
        _ => return None,
    })
}

fn number(tokens: &[Token<'_>], start: usize, end: usize, name: Word) -> Option<i64> {
    direct(tokens, start, end).find_map(|token| match token {
        Token::Word(word, value) if word == name => value,
        _ => None,
    })
}

pub(super) struct Table<V> {
    index: HashMap<u64, usize>,
    values: Vec<V>,
}

impl<V> Default for Table<V> {
    fn default() -> Self {
        Self {
            index: HashMap::new(),
            values: Vec::new(),
        }
    }
}

#[inline(never)]
fn lookup_id(index: &HashMap<u64, usize>, id: i64) -> Option<usize> {
    index.get(&id.cast_unsigned()).copied()
}

#[inline(never)]
fn set_id(index: &mut HashMap<u64, usize>, id: i64, slot: usize) {
    index.insert(id.cast_unsigned(), slot);
}

#[inline(never)]
fn remove_id(index: &mut HashMap<u64, usize>, id: i64) {
    index.remove(&id.cast_unsigned());
}

impl<V> Table<V> {
    pub(super) fn set(&mut self, id: i64, value: V) {
        set_id(&mut self.index, id, self.values.len());
        self.values.push(value);
    }

    pub(super) fn get(&self, id: i64) -> Option<&V> {
        self.values.get(lookup_id(&self.index, id)?)
    }

    pub(super) fn remove(&mut self, id: i64) {
        remove_id(&mut self.index, id);
    }

    pub(super) fn entry_or_default(&mut self, id: i64) -> &mut V
    where
        V: Default,
    {
        if let Some(slot) = lookup_id(&self.index, id) {
            return &mut self.values[slot];
        }
        let slot = self.values.len();
        set_id(&mut self.index, id, slot);
        self.values.push(V::default());
        &mut self.values[slot]
    }
}
