//! The file of a format: the state of an engine after a program such as
//! `latex.ltx`.
//!
//! A file has a magic number, a digest of the version, a digest of the
//! contents, and the contents. [`Stored`] writes and reads each value of the
//! contents, and [`Reader`] knows all that a value can refer to. So a value
//! that the engine cannot use is an error of the load. A size can be each number
//! with 32 bits, because the sums of the sizes in a run wrap as in TeX.

#![allow(
    unexpected_cfgs,
    reason = "the Kani verifier sets the configuration `kani`"
)]

use std::collections::HashSet;

use weavon_core::Host;
use weavon_core::shared::{sha256, sha256_parts};

use crate::budget::{Meter, MeteredVec};
use crate::engine::{Config, Engine};
use crate::error::{Halt, Limit};
use crate::fonts::{Font, MAX_FONTS};
use crate::mouth::Encoding;
use crate::primitives::{PageInt, Primitive};
use crate::token::Name;

const MAGIC: [u8; 8] = *b"WVTEXFMT";

/// A change of the contents that the names of the primitives do not show
/// needs a new number.
const REVISION: u8 = 3;

const DIGEST: usize = 32;
const HEADER: usize = MAGIC.len() + 2 * DIGEST;

/// The reason why the engine cannot save or load a format.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormatError {
    /// The run did not end, it ended in a group, or it made a part of a PDF file,
    /// for example a page, an object, a color stack or an entry of `\pdfinfo`.
    NotComplete,
    /// The data are not a format of this version of the engine.
    WrongVersion,
    /// The contents are not the contents that the engine saved.
    Damaged,
    /// The format does not fit in the limits.
    Halt(Halt),
}

impl From<Halt> for FormatError {
    fn from(halt: Halt) -> Self {
        FormatError::Halt(halt)
    }
}

impl std::fmt::Display for FormatError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FormatError::NotComplete => f.write_str(
                "the TeX run did not end outside each group, or it made a part of a PDF file",
            ),
            FormatError::WrongVersion => {
                f.write_str("the data are not a TeX format of this version")
            }
            FormatError::Damaged => f.write_str("the TeX format is damaged"),
            FormatError::Halt(halt) => halt.fmt(f),
        }
    }
}

impl std::error::Error for FormatError {}

pub(crate) type Formatted<T> = Result<T, FormatError>;

/// Returns [`FormatError::Damaged`] for a value that the engine did not save.
pub(crate) fn require(correct: bool) -> Formatted<()> {
    if correct {
        Ok(())
    } else {
        Err(FormatError::Damaged)
    }
}

pub(crate) trait Stored: Sized {
    fn save(&self, out: &mut Writer) -> Formatted<()>;

    fn load(input: &mut Reader<'_>) -> Formatted<Self>;
}

/// The digest of all that gives the numbers in a format their meaning.
fn version() -> [u8; DIGEST] {
    let mut names = String::from(env!("CARGO_PKG_VERSION"));
    let _ = Primitive::try_each(|name, _| {
        names.push('\n');
        names.push_str(name);
        Ok::<(), Halt>(())
    });
    sha256_parts(&[&[REVISION], names.as_bytes()])
}

fn unseal(file: &[u8]) -> Formatted<&[u8]> {
    let rest = file.strip_prefix(&MAGIC).ok_or(FormatError::WrongVersion)?;
    let (found, rest) = rest
        .split_first_chunk::<DIGEST>()
        .ok_or(FormatError::Damaged)?;
    if *found != version() {
        return Err(FormatError::WrongVersion);
    }
    let (digest, contents) = rest
        .split_first_chunk::<DIGEST>()
        .ok_or(FormatError::Damaged)?;
    require(*digest == sha256(contents))?;
    Ok(contents)
}

#[derive(Debug)]
pub(crate) struct Writer(MeteredVec<u8>);

impl Writer {
    fn new(meter: &Meter) -> Formatted<Self> {
        let mut out = Writer(MeteredVec::new(meter));
        out.raw(&MAGIC)?;
        out.raw(&version())?;
        out.raw(&[0; DIGEST])?;
        Ok(out)
    }

    fn seal(self) -> Vec<u8> {
        let mut file = self.0.into_vec();
        let digest = sha256(&file[HEADER..]);
        file[HEADER - DIGEST..HEADER].copy_from_slice(&digest);
        file
    }

    pub(crate) fn raw(&mut self, bytes: &[u8]) -> Formatted<()> {
        Ok(self.0.extend_from_slice(bytes)?)
    }

    pub(crate) fn count(&mut self, count: usize) -> Formatted<()> {
        match u32::try_from(count) {
            Ok(count) => count.save(self),
            Err(_) => Err(FormatError::Halt(Halt::Limit(Limit::LiveBytes))),
        }
    }

    pub(crate) fn text(&mut self, bytes: &[u8]) -> Formatted<()> {
        self.count(bytes.len())?;
        self.raw(bytes)
    }
}

#[derive(Debug)]
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
    pub(crate) meter: Meter,
    pub(crate) names: usize,
    pub(crate) fonts: usize,
    /// The number of lists that the next list can have in each other.
    pub(crate) levels: usize,
}

impl<'a> Reader<'a> {
    fn new(contents: &'a [u8], meter: &Meter, levels: usize) -> Self {
        Reader {
            rest: contents,
            meter: meter.clone(),
            names: 0,
            fonts: 0,
            levels,
        }
    }

    pub(crate) fn raw(&mut self, count: usize) -> Formatted<&'a [u8]> {
        let parts = self.rest.split_at_checked(count);
        let (bytes, rest) = parts.ok_or(FormatError::Damaged)?;
        self.rest = rest;
        Ok(bytes)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Formatted<[u8; N]> {
        let parts = self.rest.split_first_chunk();
        let (bytes, rest) = parts.ok_or(FormatError::Damaged)?;
        self.rest = rest;
        Ok(*bytes)
    }

    /// Reads the number of the next items. Each item has one byte or more, so
    /// the number cannot be larger than the number of bytes that come.
    pub(crate) fn count(&mut self) -> Formatted<usize> {
        let count = u32::load(self)? as usize;
        require(count <= self.rest.len())?;
        Ok(count)
    }

    pub(crate) fn bytes(&mut self) -> Formatted<&'a [u8]> {
        let count = self.count()?;
        self.raw(count)
    }

    pub(crate) fn text(&mut self) -> Formatted<&'a str> {
        std::str::from_utf8(self.bytes()?).map_err(|_| FormatError::Damaged)
    }

    fn finish(self) -> Formatted<()> {
        require(self.rest.is_empty())
    }
}

/// One step of the budget pays for one word of a format.
const BYTES_PER_STEP: usize = size_of::<u32>();

impl<'h> Engine<'h> {
    /// Saves the macros, the registers, the parameters, the fonts, the
    /// hyphenation and the random numbers of an engine after a run.
    /// [`load_format`](Engine::load_format) continues from this state.
    ///
    /// The result depends only on the input of the run and on this version of
    /// the crate. It does not have the pages, the messages, the written files
    /// and the date of the run.
    ///
    /// # Errors
    ///
    /// Returns [`FormatError::NotComplete`] when the run did not end, when a
    /// group is open or when the run made a part of a PDF file, and
    /// [`FormatError::Halt`] when the format does not fit in the limits.
    ///
    /// # Example
    ///
    /// ```
    /// use weavon_core::PureHost;
    /// use weavon_tex::{Config, Engine};
    ///
    /// let mut host = PureHost::default();
    /// let mut engine = Engine::new(&mut host, Config::default())?;
    /// engine.push_text("format", r"\catcode`\{=1 \catcode`\}=2 \def\name{TeX}\dump")?;
    /// engine.run_text()?;
    /// let format = engine.save_format()?;
    ///
    /// let mut host = PureHost::default();
    /// let mut engine = Engine::load_format(&mut host, Config::default(), &format)?;
    /// engine.push_text("document", r"\name")?;
    /// assert_eq!(engine.run_text()?, "TeX");
    /// # Ok::<(), Box<dyn std::error::Error>>(())
    /// ```
    pub fn save_format(&mut self) -> Result<Vec<u8>, FormatError> {
        let is_complete = self.ended && self.groups.is_empty() && self.nest.is_empty();
        if !is_complete {
            return Err(FormatError::NotComplete);
        }
        let mut out = Writer::new(&self.meter)?;
        self.pdf.save(&mut out)?;
        self.config.encoding.save(&mut out)?;
        self.names.save(&mut out)?;
        out.count(self.fonts.len())?;
        for font in &*self.fonts {
            font.save(&mut out)?;
        }
        self.meanings.save(&mut out)?;
        self.vars.save(&mut out)?;
        self.shapes.save(&mut out)?;
        self.page_ints[PageInt::InteractionMode as usize].save(&mut out)?;
        self.hyphenation.save(&mut out)?;
        let file = out.seal();
        self.charge(file.len() / BYTES_PER_STEP)?;
        Ok(file)
    }

    /// Makes an engine with the state that
    /// [`save_format`](Engine::save_format) saved. The format sets
    /// [`Config::encoding`], and `host` gives the date.
    ///
    /// # Errors
    ///
    /// Returns an error when the data are not a format that this version of
    /// the crate saved, or when the state does not fit in the limits.
    pub fn load_format(
        host: &'h mut dyn Host,
        config: Config,
        file: &[u8],
    ) -> Result<Self, FormatError> {
        let contents = unseal(file)?;
        let mut engine = Engine::new(host, config)?;
        engine.charge(contents.len() / BYTES_PER_STEP)?;
        let levels = engine.config.limits.box_nesting;
        let mut input = Reader::new(contents, &engine.meter, levels);
        engine.pdf.load(&mut input)?;
        engine.config.encoding = Encoding::load(&mut input)?;
        input.names = engine.names.load(&mut input)?;
        input.fonts = input.count()?;
        require((1..=MAX_FONTS).contains(&input.fonts))?;
        engine.fonts.truncate(0);
        let mut identifiers = HashSet::new();
        for number in 0..input.fonts {
            let font = Font::load(&mut input, number)?;
            let name = font.identifier;
            require(
                name == Name::INACCESSIBLE
                    || engine.names.is_hidden(name) && identifiers.insert(name),
            )?;
            engine.fonts.push(font)?;
        }
        engine.meanings.load(&mut input, |_, _, _| true)?;
        engine.vars.load(&mut input)?;
        engine.shapes.load(&mut input, |_, _, _| true)?;
        let mode = i32::load(&mut input)?;
        require((0..=3).contains(&mode))?;
        engine.page_ints[PageInt::InteractionMode as usize] = mode;
        engine.hyphenation.load(&mut input)?;
        input.finish()?;
        engine.set_clock()?;
        Ok(engine)
    }
}

#[cfg(test)]
mod tests {
    use std::rc::Rc;

    use super::*;

    #[test]
    fn a_text_of_a_format_needs_room_for_its_copy() {
        let load = |live_bytes| {
            let meter = Meter::new(live_bytes, Limit::LiveBytes);
            Rc::<str>::load(&mut Reader::new(b"\x04\0\0\0text", &meter, 0))
        };
        assert_eq!(load(4), Ok("text".into()));
        assert_eq!(load(3), Err(Halt::Limit(Limit::LiveBytes).into()));
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    #[kani::proof]
    #[kani::unwind(10)]
    fn a_count_is_never_larger_than_the_rest() {
        let bytes: [u8; 8] = kani::any();
        let len = kani::any();
        kani::assume(len <= bytes.len());
        let meter = Meter::new(0, Limit::LiveBytes);
        let mut input = Reader::new(&bytes[..len], &meter, 0);
        match input.count() {
            Ok(count) => {
                assert!(len >= 4 && count <= len - 4);
                assert!(input.raw(count).is_ok_and(|items| items.len() == count));
                assert!(input.rest.len() == len - 4 - count);
            }
            Err(error) => {
                assert!(error == FormatError::Damaged);
            }
        }
    }
}
