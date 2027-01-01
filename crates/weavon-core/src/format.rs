use std::borrow::Cow;
use std::sync::Arc;

use weavon_ast::{Pandoc, Text};

use crate::byte_source::{ByteSource, collect_source};
use crate::context::Context;
use crate::error::Result;
use crate::options::{ReaderOptions, WriterOptions};

/// One named piece of text input, for example the content of one file.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Source {
    /// The source name for messages. An empty string means standard input.
    pub name: Text,
    /// The text of the source.
    pub text: Text,
}

/// The text input of a reader, in command-line order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Sources(pub Vec<Source>);

impl Sources {
    /// Makes the input from one string with no source name.
    pub fn from_text(text: impl Into<Text>) -> Self {
        Sources(vec![Source {
            name: Text::default(),
            text: text.into(),
        }])
    }

    /// Joins the sources into one string, as Pandoc does.
    ///
    /// A source that is not empty and does not end with a newline gets one.
    /// One more newline separates each source from the next one. Thus the
    /// last paragraph of a file does not continue in the next file.
    pub fn concat(&self) -> Text {
        let mut total_len = self.0.len().saturating_sub(1);
        for source in &self.0 {
            total_len += source.text.len();
            if !source.text.is_empty() && !source.text.ends_with('\n') {
                total_len += 1;
            }
        }
        let mut out = Text::with_capacity(total_len);
        for (index, source) in self.0.iter().enumerate() {
            if index > 0 {
                out.push('\n');
            }
            out.push_str(&source.text);
            if !source.text.is_empty() && !source.text.ends_with('\n') {
                out.push('\n');
            }
        }
        out
    }

    /// Returns the text of [`Sources::concat`], without a copy when that
    /// text is already in memory.
    ///
    /// No source, one empty source, or one source that ends with a newline
    /// gives a borrowed string. Other input gives the joined copy.
    ///
    /// ```
    /// use std::borrow::Cow;
    /// use weavon_core::Sources;
    ///
    /// let one = Sources::from_text("a\n");
    /// assert!(matches!(one.as_cow(), Cow::Borrowed("a\n")));
    /// let open = Sources::from_text("a");
    /// assert_eq!(open.as_cow(), "a\n");
    /// ```
    pub fn as_cow(&self) -> Cow<'_, str> {
        match self.0.as_slice() {
            [] => Cow::Borrowed(""),
            [source] if source.text.is_empty() || source.text.ends_with('\n') => {
                Cow::Borrowed(source.text.as_str())
            }
            _ => Cow::Owned(self.concat().into()),
        }
    }
}

/// A reader for a text format.
pub trait TextReader: Send + Sync {
    /// Parses the sources into a document.
    fn read(
        &self,
        sources: &Sources,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<Pandoc>;
}

/// A reader for a binary format, for example DOCX.
pub trait BinaryReader: Send + Sync {
    /// Parses the bytes into a document.
    fn read(&self, bytes: &[u8], options: &ReaderOptions, context: &mut Context) -> Result<Pandoc>;

    /// Parses a source at byte offsets. Readers that need contiguous input
    /// inherit a bounded copy and continue to implement only [`Self::read`].
    fn read_source(
        &self,
        source: &dyn ByteSource,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<Pandoc> {
        let bytes = collect_source(source, context)?;
        self.read(&bytes, options, context)
    }
}

/// A writer for a text format.
pub trait TextWriter: Send + Sync {
    /// Returns true if the writer renders `WriterOptions::template`.
    ///
    /// A writer that returns false gives the fragment only, so a caller must
    /// not give it a template, because the template text and the title are
    /// lost. The default is false, so that a new writer is safe until it
    /// says that it renders the template.
    fn renders_template(&self) -> bool {
        false
    }

    /// Renders the document as text.
    fn write(&self, doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text>;
}

/// A writer for a binary format, for example DOCX.
pub trait BinaryWriter: Send + Sync {
    /// Returns true if the writer renders `WriterOptions::template`.
    ///
    /// A writer that returns false gives the fragment only, so a caller must
    /// not give it a template, because the template text and the title are
    /// lost. The default is false, so that a new writer is safe until it
    /// says that it renders the template.
    fn renders_template(&self) -> bool {
        false
    }

    /// Renders the document as bytes.
    fn write(
        &self,
        doc: &Pandoc,
        options: &WriterOptions,
        context: &mut Context,
    ) -> Result<Vec<u8>>;
}

/// A reader for a text format or a binary format.
#[derive(Clone)]
pub enum Reader {
    /// A reader that takes text.
    Text(Arc<dyn TextReader>),
    /// A reader that takes bytes.
    Binary(Arc<dyn BinaryReader>),
}

/// A writer for a text format or a binary format.
#[derive(Clone)]
pub enum Writer {
    /// A writer that gives text.
    Text(Arc<dyn TextWriter>),
    /// A writer that gives bytes.
    Binary(Arc<dyn BinaryWriter>),
}

/// The output of a writer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Output {
    /// Text output.
    Text(Text),
    /// Binary output.
    Binary(Vec<u8>),
}

impl Output {
    /// Returns the output as bytes. Text is in UTF-8.
    pub fn into_bytes(self) -> Vec<u8> {
        match self {
            Output::Text(text) => text.into_string().into_bytes(),
            Output::Binary(bytes) => bytes,
        }
    }
}

impl Writer {
    /// Returns true if the writer renders `WriterOptions::template`.
    pub fn renders_template(&self) -> bool {
        match self {
            Writer::Text(writer) => writer.renders_template(),
            Writer::Binary(writer) => writer.renders_template(),
        }
    }

    /// Renders the document with the writer.
    pub fn write(
        &self,
        doc: &Pandoc,
        options: &WriterOptions,
        context: &mut Context,
    ) -> Result<Output> {
        match self {
            Writer::Text(writer) => writer.write(doc, options, context).map(Output::Text),
            Writer::Binary(writer) => writer.write(doc, options, context).map(Output::Binary),
        }
    }
}

impl<F> TextReader for F
where
    F: Fn(&Sources, &ReaderOptions, &mut Context) -> Result<Pandoc> + Send + Sync,
{
    fn read(
        &self,
        sources: &Sources,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<Pandoc> {
        self(sources, options, context)
    }
}

impl<F> TextWriter for F
where
    F: Fn(&Pandoc, &WriterOptions, &mut Context) -> Result<Text> + Send + Sync,
{
    fn write(&self, doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text> {
        self(doc, options, context)
    }
}

/// The function type of a text reader without captured state.
pub type TextReaderFn = fn(&Sources, &ReaderOptions, &mut Context) -> Result<Pandoc>;

/// The function type of a binary reader without captured state.
pub type BinaryReaderFn = fn(&[u8], &ReaderOptions, &mut Context) -> Result<Pandoc>;

/// The function type of a byte-source binary reader without captured state.
#[doc(hidden)]
pub type BinarySourceReaderFn = fn(&dyn ByteSource, &ReaderOptions, &mut Context) -> Result<Pandoc>;

/// The function type of a tagged text reader.
#[doc(hidden)]
pub type TaggedTextReaderFn = fn(u8, &Sources, &ReaderOptions, &mut Context) -> Result<Pandoc>;

/// The function type of a text writer without captured state.
pub type TextWriterFn = fn(&Pandoc, &WriterOptions, &mut Context) -> Result<Text>;

/// The function type of a tagged text writer.
#[doc(hidden)]
pub type TaggedTextWriterFn = fn(u8, &Pandoc, &WriterOptions, &mut Context) -> Result<Text>;

/// The function type of a binary writer without captured state.
pub type BinaryWriterFn = fn(&Pandoc, &WriterOptions, &mut Context) -> Result<Vec<u8>>;

struct TaggedTextReader {
    tag: u8,
    read: TaggedTextReaderFn,
}

impl TextReader for TaggedTextReader {
    fn read(
        &self,
        sources: &Sources,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<Pandoc> {
        (self.read)(self.tag, sources, options, context)
    }
}

struct FnBinaryReader {
    read: BinaryReaderFn,
    read_source: Option<BinarySourceReaderFn>,
}

impl BinaryReader for FnBinaryReader {
    fn read(&self, bytes: &[u8], options: &ReaderOptions, context: &mut Context) -> Result<Pandoc> {
        (self.read)(bytes, options, context)
    }

    fn read_source(
        &self,
        source: &dyn ByteSource,
        options: &ReaderOptions,
        context: &mut Context,
    ) -> Result<Pandoc> {
        match self.read_source {
            Some(read_source) => read_source(source, options, context),
            None => {
                let bytes = collect_source(source, context)?;
                (self.read)(&bytes, options, context)
            }
        }
    }
}

struct TaggedTextWriter {
    tag: u8,
    renders_template: bool,
    write: TaggedTextWriterFn,
}

impl TextWriter for TaggedTextWriter {
    fn renders_template(&self) -> bool {
        self.renders_template
    }

    fn write(&self, doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text> {
        (self.write)(self.tag, doc, options, context)
    }
}

struct FnBinaryWriter {
    renders_template: bool,
    write: BinaryWriterFn,
}

impl BinaryWriter for FnBinaryWriter {
    fn renders_template(&self) -> bool {
        self.renders_template
    }

    fn write(
        &self,
        doc: &Pandoc,
        options: &WriterOptions,
        context: &mut Context,
    ) -> Result<Vec<u8>> {
        (self.write)(doc, options, context)
    }
}

impl Reader {
    /// Returns a stateless function pointer as a text [`Reader`].
    #[inline(never)]
    pub fn text_fn(read: TextReaderFn) -> Self {
        Reader::Text(Arc::new(read))
    }

    /// Returns a stateless function pointer as a binary [`Reader`].
    #[inline(never)]
    pub fn binary_fn(read: BinaryReaderFn) -> Self {
        Reader::Binary(Arc::new(FnBinaryReader {
            read,
            read_source: None,
        }))
    }

    /// Returns a binary [`Reader`] with both slice and [`ByteSource`] entry points.
    #[doc(hidden)]
    #[inline(never)]
    pub fn binary_source_fn(read: BinaryReaderFn, read_source: BinarySourceReaderFn) -> Self {
        Reader::Binary(Arc::new(FnBinaryReader {
            read,
            read_source: Some(read_source),
        }))
    }

    /// Returns a tagged text [`Reader`] sharing one method table across dialects.
    #[doc(hidden)]
    #[inline(never)]
    pub fn text_tagged(tag: u8, read: TaggedTextReaderFn) -> Self {
        Reader::Text(Arc::new(TaggedTextReader { tag, read }))
    }
}

impl Writer {
    /// Returns a stateless fragment writer function as a text [`Writer`].
    #[inline(never)]
    pub fn text_fn(write: TextWriterFn) -> Self {
        Writer::Text(Arc::new(write))
    }

    /// Returns a stateless fragment writer function as a binary [`Writer`].
    #[inline(never)]
    pub fn binary_fn(write: BinaryWriterFn) -> Self {
        Writer::Binary(Arc::new(FnBinaryWriter {
            renders_template: false,
            write,
        }))
    }

    /// Returns a stateless template-capable writer function as a binary [`Writer`].
    #[doc(hidden)]
    #[inline(never)]
    pub fn binary_template_fn(write: BinaryWriterFn) -> Self {
        Writer::Binary(Arc::new(FnBinaryWriter {
            renders_template: true,
            write,
        }))
    }

    /// Returns a tagged text [`Writer`] sharing one method table across dialects.
    #[doc(hidden)]
    #[inline(never)]
    pub fn text_tagged(tag: u8, renders_template: bool, write: TaggedTextWriterFn) -> Self {
        Writer::Text(Arc::new(TaggedTextWriter {
            tag,
            renders_template,
            write,
        }))
    }
}

/// A text writer function that renders `WriterOptions::template`: its
/// `renders_template` returns true. A writer crate wraps its registration in
/// it when the writer renders the template.
///
/// Each closure type gives one more copy of the [`TextWriter`] code. A writer
/// without captured state can use [`TemplateWriter::writer`]: all such
/// writers then share the one type `TemplateWriter<TextWriterFn>`.
pub struct TemplateWriter<F = TextWriterFn>(pub F);

impl TemplateWriter {
    /// Wraps a writer function as a function pointer.
    ///
    /// ```
    /// use weavon_core::{Context, Result, TemplateWriter, TextWriter, WriterOptions};
    /// use weavon_ast::{Pandoc, Text};
    ///
    /// fn write(_: &Pandoc, _: &WriterOptions, _: &mut Context) -> Result<Text> {
    ///     Ok("text".into())
    /// }
    ///
    /// let writer = TemplateWriter::from_fn(write);
    /// assert!(writer.renders_template());
    /// ```
    pub const fn from_fn(write: TextWriterFn) -> Self {
        TemplateWriter(write)
    }

    /// Returns a writer function as a text [`Writer`]. The writer crates
    /// share this one function, so the program keeps one method table.
    #[inline(never)]
    pub fn writer(write: TextWriterFn) -> Writer {
        Writer::Text(Arc::new(Self::from_fn(write)))
    }
}

impl<F> TextWriter for TemplateWriter<F>
where
    F: Fn(&Pandoc, &WriterOptions, &mut Context) -> Result<Text> + Send + Sync,
{
    fn renders_template(&self) -> bool {
        true
    }

    fn write(&self, doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<Text> {
        (self.0)(doc, options, context)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_ast::{Block, Inline};

    #[test]
    fn a_legacy_binary_reader_checks_limits_before_reading() {
        use crate::byte_source::{BoundedByteSource, SliceSource};
        struct Legacy;
        impl BinaryReader for Legacy {
            fn read(&self, bytes: &[u8], _: &ReaderOptions, _: &mut Context) -> Result<Pandoc> {
                assert_eq!(bytes, b"book");
                Ok(Pandoc::default())
            }
        }
        let reader: &dyn BinaryReader = &Legacy;
        let options = ReaderOptions::default();
        let mut context = Context::pure();
        let source = BoundedByteSource::new(SliceSource(b"book"), 4);
        context.limits.max_input_size = 3;
        assert!(reader.read_source(&source, &options, &mut context).is_err());
        assert_eq!(source.remaining(), 4);
        context.limits.max_input_size = 4;
        let token = crate::CancelToken::new();
        token.cancel();
        context.set_cancel_token(Some(token));
        assert_eq!(
            reader.read_source(&source, &options, &mut context),
            Err(crate::Error::Cancelled)
        );
        assert_eq!(source.remaining(), 4);
        context.set_cancel_token(None);
        assert!(reader.read_source(&source, &options, &mut context).is_ok());
        assert_eq!(source.remaining(), 0);
        assert!(reader.read(b"book", &options, &mut context).is_ok());
    }

    fn sources(texts: &[&str]) -> Sources {
        Sources(
            texts
                .iter()
                .map(|text| Source {
                    name: "file".into(),
                    text: (*text).into(),
                })
                .collect(),
        )
    }

    /// Each expected text comes from `pandoc -f commonmark -t json FILES`: the
    /// first file opens a code block and does not close it, so the text of the
    /// code block shows the joined input.
    #[test]
    fn concat_joins_the_sources_as_pandoc_does() {
        let open = "```\ncode";
        for (files, joined) in [
            (vec!["```\ncode\n", "y\n"], "```\ncode\n\ny\n"),
            (vec![open, "y"], "```\ncode\n\ny\n"),
            (vec!["```\ncode\n\n\n", "y\n"], "```\ncode\n\n\n\ny\n"),
            (vec!["```\ncode\n", "", "y\n"], "```\ncode\n\n\ny\n"),
            (vec!["```\ncode\n", "\n\n", "y\n"], "```\ncode\n\n\n\n\ny\n"),
            (vec!["```\ncode\n", "y\n", "y"], "```\ncode\n\ny\n\ny\n"),
        ] {
            assert_eq!(sources(&files).concat(), joined, "{files:?}");
        }
        assert_eq!(Sources::from_text("x").concat(), "x\n");
        assert_eq!(Sources::from_text("x\n").concat(), "x\n");
        assert_eq!(Sources::default().concat(), "");
    }

    #[test]
    fn functions_work_as_readers_and_writers() {
        fn read(sources: &Sources, _: &ReaderOptions, _: &mut Context) -> Result<Pandoc> {
            Ok(Pandoc {
                meta: Default::default(),
                blocks: vec![Block::Plain(vec![Inline::Str(sources.concat())])],
            })
        }
        fn write(doc: &Pandoc, _: &WriterOptions, _: &mut Context) -> Result<Text> {
            Ok(format!("{} blocks", doc.blocks.len()).into())
        }
        let mut context = Context::pure();
        let reader = Reader::Text(Arc::new(read));
        let Reader::Text(text_reader) = &reader else {
            panic!("expected a text reader")
        };
        let doc = text_reader
            .read(
                &Sources::from_text("hi"),
                &ReaderOptions::default(),
                &mut context,
            )
            .unwrap();
        let writer = Writer::Text(Arc::new(write));
        assert!(!writer.renders_template());
        let output = writer
            .write(&doc, &WriterOptions::default(), &mut context)
            .unwrap();
        assert_eq!(output, Output::Text("1 blocks".into()));
        assert_eq!(output.into_bytes(), b"1 blocks");
        assert_eq!(Output::Binary(vec![1, 2]).into_bytes(), [1, 2]);
    }

    #[test]
    fn template_writers_report_their_capability_and_render_the_template() {
        fn write(_: &Pandoc, options: &WriterOptions, _: &mut Context) -> Result<Text> {
            Ok(weavon_ast::Text::from(
                options
                    .template
                    .as_ref()
                    .map(|template| template.render(&options.variables).render(None))
                    .unwrap_or_else(|| "fragment".to_owned()),
            ))
        }

        let writer = Writer::Text(Arc::new(TemplateWriter(write)));
        assert!(writer.renders_template());
        let mut load = |_: &str| -> std::result::Result<String, ()> { Err(()) };
        let mut options = WriterOptions {
            template: Some(
                weavon_templates::Template::compile(
                    "t",
                    "title=$title$;body=$body$",
                    128,
                    &mut load,
                )
                .unwrap(),
            ),
            ..WriterOptions::default()
        };
        options
            .variables
            .insert("title", weavon_templates::Val::text("T"));
        options
            .variables
            .insert("body", weavon_templates::Val::text("B"));
        assert_eq!(
            writer
                .write(&Pandoc::default(), &options, &mut Context::pure())
                .unwrap(),
            Output::Text("title=T;body=B".into())
        );
    }

    #[test]
    fn binary_writers_do_not_claim_template_support_by_default() {
        struct FragmentWriter;

        impl BinaryWriter for FragmentWriter {
            fn write(&self, _: &Pandoc, _: &WriterOptions, _: &mut Context) -> Result<Vec<u8>> {
                Ok(vec![1])
            }
        }

        let writer = Writer::Binary(Arc::new(FragmentWriter));
        assert!(!writer.renders_template());
        assert_eq!(
            writer
                .write(
                    &Pandoc::default(),
                    &WriterOptions::default(),
                    &mut Context::pure()
                )
                .unwrap(),
            Output::Binary(vec![1])
        );
    }

    #[test]
    fn fn_and_tagged_constructors_dispatch_and_report_template_capability() {
        use crate::byte_source::SliceSource;
        fn read_text(s: &Sources, _: &ReaderOptions, _: &mut Context) -> Result<Pandoc> {
            Ok(Pandoc {
                meta: Default::default(),
                blocks: vec![Block::Plain(vec![Inline::Str(s.concat())])],
            })
        }
        fn read_tagged(tag: u8, _: &Sources, _: &ReaderOptions, _: &mut Context) -> Result<Pandoc> {
            Ok(Pandoc {
                meta: Default::default(),
                blocks: vec![Block::Plain(vec![Inline::Str(tag.to_string().into())])],
            })
        }
        fn read_bin(bytes: &[u8], _: &ReaderOptions, _: &mut Context) -> Result<Pandoc> {
            Ok(Pandoc {
                meta: Default::default(),
                blocks: vec![Block::Plain(vec![Inline::Str(
                    bytes.len().to_string().into(),
                )])],
            })
        }
        fn read_src(src: &dyn ByteSource, _: &ReaderOptions, _: &mut Context) -> Result<Pandoc> {
            Ok(Pandoc {
                meta: Default::default(),
                blocks: vec![Block::Plain(vec![Inline::Str(
                    (src.len() + 100).to_string().into(),
                )])],
            })
        }
        fn write_text(_: &Pandoc, _: &WriterOptions, _: &mut Context) -> Result<Text> {
            Ok("plain".into())
        }
        fn write_tagged(tag: u8, _: &Pandoc, _: &WriterOptions, _: &mut Context) -> Result<Text> {
            Ok(format!("tag:{tag}").into())
        }
        fn write_bin(_: &Pandoc, _: &WriterOptions, _: &mut Context) -> Result<Vec<u8>> {
            Ok(vec![42])
        }

        let mut ctx = Context::pure();
        let ro = ReaderOptions::default();
        let wo = WriterOptions::default();

        let Reader::Text(r) = Reader::text_fn(read_text) else {
            panic!("expected text reader")
        };
        assert_eq!(
            r.read(&Sources::from_text("ok"), &ro, &mut ctx)
                .unwrap()
                .blocks
                .len(),
            1
        );

        let Reader::Text(rt) = Reader::text_tagged(7, read_tagged) else {
            panic!("expected tagged text reader")
        };
        assert_eq!(
            rt.read(&Sources::default(), &ro, &mut ctx).unwrap().blocks,
            vec![Block::Plain(vec![Inline::Str("7".into())])]
        );

        let Reader::Binary(rb) = Reader::binary_fn(read_bin) else {
            panic!("expected binary reader")
        };
        assert_eq!(
            rb.read_source(&SliceSource(b"abc"), &ro, &mut ctx)
                .unwrap()
                .blocks,
            vec![Block::Plain(vec![Inline::Str("3".into())])]
        );

        let Reader::Binary(rbs) = Reader::binary_source_fn(read_bin, read_src) else {
            panic!("expected source binary reader")
        };
        assert_eq!(
            rbs.read_source(&SliceSource(b"abc"), &ro, &mut ctx)
                .unwrap()
                .blocks,
            vec![Block::Plain(vec![Inline::Str("103".into())])]
        );

        let wt = Writer::text_fn(write_text);
        assert!(!wt.renders_template());
        assert_eq!(
            wt.write(&Pandoc::default(), &wo, &mut ctx).unwrap(),
            Output::Text("plain".into())
        );

        let wtag = Writer::text_tagged(9, true, write_tagged);
        assert!(wtag.renders_template());
        assert_eq!(
            wtag.write(&Pandoc::default(), &wo, &mut ctx).unwrap(),
            Output::Text("tag:9".into())
        );

        let wb = Writer::binary_fn(write_bin);
        assert!(!wb.renders_template());
        let wbt = Writer::binary_template_fn(write_bin);
        assert!(wbt.renders_template());
        assert_eq!(
            wbt.write(&Pandoc::default(), &wo, &mut ctx).unwrap(),
            Output::Binary(vec![42])
        );
    }
}
