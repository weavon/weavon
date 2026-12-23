use std::rc::Rc;

use crate::command::Operand;
use crate::engine::{Cmd, Engine, Frame, Run, Scanning};
use crate::error::{Halt, Limit, Problem};
use crate::list::Mode;
use crate::mouth::{Lexed, Origin, Source};
use crate::primitives::{Command, ToksParam};
use crate::token::{Cat, Macro, Name, Op, Prefixes, Token, TokenList, Word};

const MAX_STREAM: i32 = 15;

/// The stream of `\write18`, which starts a program in a TeX that permits it.
/// This engine starts no program.
const SHELL_STREAM: i32 = 18;

pub(crate) const BYTES_PER_STEP: usize = 64;

pub(crate) type ReadStream = Box<Source>;

impl Engine<'_> {
    /// Starts a job with a format that the engine loaded before: it sets
    /// `\jobname`, runs the tokens of `\everyjob` and then reads `text`, which
    /// has the encoding of [`Config::encoding`](crate::Config::encoding).
    ///
    /// # Errors
    ///
    /// Returns an error when the input has too many levels.
    pub fn start_job(&mut self, name: &str, text: impl AsRef<[u8]>) -> Result<(), Halt> {
        self.config.job_name = name.to_owned();
        self.ended = false;
        self.push_text(name, text)?;
        self.push_list(self.vars.toks(ToksParam::EveryJob))
    }

    /// Reads a file name, which ends at a space or at a command. The name can
    /// be in braces or in quotation marks.
    pub(crate) fn scan_file_name(&mut self) -> Run<String> {
        let mut next = self.next_after_filler()?;
        if let Some(token) = next
            && token.is(Cat::BeginGroup)
        {
            self.back(token)?;
            let mut name = self.scan_string()?;
            name.retain(|ch| ch != '"');
            return Ok(self.config.encoding.to_host_text(name));
        }
        let base = self.scratch.len();
        let mut quoted = false;
        loop {
            match next.map(|token| self.cmd(token)) {
                Some(Cmd::Char('"', _)) => quoted = !quoted,
                Some(Cmd::Char(' ', _)) if !quoted => break,
                Some(Cmd::Char(ch, _)) => self.push_scratch(Token::other(ch))?,
                _ => {
                    self.back_some(next)?;
                    break;
                }
            }
            next = self.next_expanded()?;
        }
        let name = self.take_text(base);
        Ok(self.config.encoding.to_host_text(name))
    }

    /// Finds a file: first a file that this run wrote, then a file of the
    /// host. The name with `.tex` comes before the name as it is.
    pub(crate) fn open_file(&mut self, name: &str) -> Run<Option<Source>> {
        let mut names = Vec::new();
        if !name.ends_with(".tex") {
            names.push(format!("{name}.tex"));
        }
        names.push(name.to_owned());
        for name in names {
            let short = name.strip_prefix("./").unwrap_or(&name);
            let written = self.written.get(short).map(|bytes| Rc::from(&bytes[..]));
            let bytes = match written {
                Some(bytes) => Some(bytes),
                None => self.read_host_file(&name)?,
            };
            let Some(bytes) = bytes else { continue };
            self.charge(bytes.len() / BYTES_PER_STEP)?;
            return self
                .source(&name, Origin::File, bytes, self.config.encoding)
                .map(Some);
        }
        Ok(None)
    }

    fn read_host_file(&mut self, name: &str) -> Run<Option<Rc<[u8]>>> {
        let mut found = self.ask_host(name)?;
        let folders = match name.starts_with('/') {
            true => 0,
            false => self.config.search_path.len(),
        };
        for folder in 0..folders {
            if found.is_some() {
                break;
            }
            let path = format!("{}/{name}", self.config.search_path[folder]);
            found = self.ask_host(&path)?;
        }
        Ok(found)
    }

    fn ask_host(&mut self, path: &str) -> Run<Option<Rc<[u8]>>> {
        self.charge(1 + path.len() / BYTES_PER_STEP)?;
        let limit = Some(self.config.limits.file_bytes);
        let bytes = self.host.read_regular_file(path, limit);
        Ok(bytes.ok().map(Rc::from))
    }

    pub(crate) fn run_input(&mut self) -> Run<()> {
        let outer = std::mem::replace(&mut self.scanning, Scanning::Normal);
        let name = self.scan_file_name()?;
        self.scanning = outer;
        match self.open_file(&name)? {
            Some(source) => self.push_frame(Frame::Source(Box::new(source))),
            None => self.report(Problem::FileNotFound, name),
        }
    }

    /// Runs `\openin`. A file that does not exist leaves the stream closed,
    /// and `\ifeof` tells the program so.
    pub(crate) fn open_input(&mut self) -> Run<()> {
        let stream = self.scan_range(MAX_STREAM, Problem::BadCode)? as i32;
        self.skip_equals()?;
        let name = self.scan_file_name()?;
        match self.open_file(&name)? {
            Some(source) => self.read_streams.insert(stream, Box::new(source)),
            None => self.read_streams.remove(&stream),
        };
        Ok(())
    }

    pub(crate) fn at_end_of_stream(&self, stream: i32) -> bool {
        !self.read_streams.contains_key(&stream)
    }

    /// Reads one line of a stream, and more lines while a group is open. The
    /// result is a macro with no parameter. With `raw`, each character has the
    /// category 12, and a space has the category 10.
    pub(crate) fn read_line(&mut self, stream: i32, raw: bool) -> Run<Macro> {
        let base = self.scratch.len();
        let end = self.end_line_char();
        let mut depth = 0;
        let mut open = self.read_streams.remove(&stream);
        if open.is_none() {
            self.report(Problem::NoTerminal, stream.to_string())?;
        }
        while let Some(mut source) = open.take() {
            let size = source.next_line(end);
            self.charge(size.unwrap_or(1))?;
            if size.is_none() {
                source.line.load(std::iter::empty(), end);
                if depth > 0 {
                    self.report(Problem::EndInScan, "read")?;
                }
            }
            if raw {
                for ch in source.line.rest() {
                    self.push_scratch(Token::of_text(ch))?;
                }
            }
            loop {
                match source.line.next(&self.vars, &mut self.names)? {
                    Lexed::EndOfLine => break,
                    Lexed::Invalid(ch) => {
                        self.report(Problem::InvalidCharacter, ch.escape_unicode().to_string())?;
                    }
                    Lexed::Token(token) => {
                        if token.is(Cat::BeginGroup) {
                            depth += 1;
                        } else if token.is(Cat::EndGroup) {
                            if depth == 0 {
                                // A right brace with no left brace ends the line.
                                source.line.rest().for_each(drop);
                                break;
                            }
                            depth -= 1;
                        }
                        self.push_scratch(token)?;
                    }
                }
            }
            if size.is_some() {
                if depth == 0 {
                    self.read_streams.insert(stream, source);
                } else {
                    open = Some(source);
                }
            }
        }
        let code = self.scratch.drain(base..);
        let code = code.map(|token| Word::new(Op::Token(token))).collect();
        Macro::new(Prefixes::default(), 0, code, &self.meter)
    }

    /// Runs a [`Command::Write`], a [`Command::OpenOut`] or a
    /// [`Command::CloseOut`] whose time has come. A page builder calls this
    /// function when it ships the page of the command. `\immediate` calls it
    /// at once. A different command does nothing.
    ///
    /// # Errors
    ///
    /// Returns an error when the run reaches a limit.
    pub fn run_deferred(&mut self, command: Command, operand: Operand) -> Result<(), Halt> {
        match (command, operand) {
            (Command::Write, Operand::Text(stream, text)) => self.write_text(stream, text),
            (Command::OpenOut, Operand::File(stream, mut name)) => {
                if !name
                    .rsplit('/')
                    .next()
                    .is_some_and(|file| file.contains('.'))
                {
                    name.push_str(".tex");
                }
                let name = name.strip_prefix("./").unwrap_or(&name).to_owned();
                self.add_output(name.len() + size_of::<String>())?;
                self.written.insert(name.clone(), Vec::new());
                self.write_streams.insert(stream, name);
                Ok(())
            }
            (Command::CloseOut, Operand::Int(stream)) => {
                self.write_streams.remove(&stream);
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// Expands the text of a `\write` and adds it to the file of the stream,
    /// or to the messages when the stream has no file.
    fn write_text(&mut self, stream: i32, text: TokenList) -> Run<()> {
        self.back(Token::name(Name::END_WRITE))?;
        self.back(Token::char('}', Cat::EndGroup))?;
        self.push_list(text)?;
        self.back(Token::char('{', Cat::BeginGroup))?;
        let outer = self.list;
        self.list = outer.start(Mode::Write);
        let list = self.scan_text(true)?;
        self.list = outer;
        let mut balanced = true;
        while let Some(token) = self.fetch()?
            && token != Token::name(Name::END_WRITE)
        {
            balanced = false;
        }
        if !balanced {
            self.report(Problem::BadWrite, "")?;
        }
        if stream == SHELL_STREAM {
            return self.report(Problem::NotAllowed, "write18");
        }
        let mut text = self.output_text(list.tokens())?;
        let Some(name) = self.write_streams.get(&stream).cloned() else {
            return self.add_message(text);
        };
        self.charge(1 + name.len() / BYTES_PER_STEP)?;
        text.push('\n');
        self.add_output(text.len())?;
        if let Some(file) = self.written.get_mut(&name) {
            file.extend(self.config.encoding.to_file_bytes(text));
        }
        Ok(())
    }

    pub(crate) fn add_output(&mut self, bytes: usize) -> Run<()> {
        self.output_bytes += bytes;
        if self.output_bytes > self.config.limits.output_bytes {
            return Err(Halt::Limit(Limit::OutputBytes));
        }
        Ok(())
    }

    pub(crate) fn add_message(&mut self, text: String) -> Run<()> {
        self.add_output(text.len() + size_of::<String>())?;
        self.messages.push(self.config.encoding.to_host_text(text));
        Ok(())
    }
}
