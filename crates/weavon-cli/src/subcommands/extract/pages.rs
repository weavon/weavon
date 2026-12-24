use crate::BoxError;
use crate::Result;
use std::cell::Cell;
use std::io::{BufWriter, ErrorKind, Write};
use std::path::Path;

use weavon::ast::json::JsonWriter;
use weavon::{Context, Error, FormatId, Password};
use weavon_cos::PageRange;
use weavon_pages::PageNumber;
use weavon_understand::{NdjsonWriter, UnderstandOptions, understand_page};

use super::outputs::{Overlay, RecordFile, Rollback};
use super::{Args, note};
use crate::JsonMode;

pub(super) struct Request<'a> {
    stream: bool,
    pages: Option<&'a str>,
    overlay: Option<&'a str>,
    other_option: Option<&'a str>,
    json: JsonMode,
}

impl<'a> Request<'a> {
    pub(super) fn new(json: JsonMode) -> Self {
        Request {
            stream: false,
            pages: None,
            overlay: None,
            other_option: None,
            json,
        }
    }

    pub(super) fn take(
        &mut self,
        name: &'a str,
        value: Option<&'a str>,
        args: &mut Args<'a>,
    ) -> Result<bool> {
        match name {
            "--stream" => {
                args.flag(name, value)?;
                self.stream = true;
            }
            "--pages" => self.pages = Some(args.text(name, value)?),
            "--overlay" => self.overlay = Some(args.text(name, value)?),
            "-o" | "--output" | "-f" | "--from" | "--password-env" | "--timeout" => {
                return Ok(false);
            }
            "--format" if self.json == JsonMode::Output && names(value, FormatId::Json) => {
                return Ok(false);
            }
            _ => {
                self.other_option.get_or_insert(name);
                return Ok(false);
            }
        }
        Ok(true)
    }

    pub(super) fn check(
        &self,
        input: &str,
        output: Option<&str>,
        from: Option<&str>,
    ) -> Result<bool> {
        let name = match (self.stream, self.overlay, self.pages) {
            (true, ..) => "--stream",
            (false, Some(_), _) => "--overlay",
            (false, None, Some(_)) => {
                return Err(crate::opt_err("Use --pages with --stream or --overlay."));
            }
            (false, None, None) => return Ok(false),
        };
        if let Some(other) = self.other_option {
            return Err(crate::opt_err_fmt(format_args!(
                "Use {name} without {other}."
            )));
        }
        if input == "-"
            || crate::convert::is_http_url(input)
            || from.is_some()
                && !names(
                    from.and_then(|from| from.split(['+', '-']).next()),
                    FormatId::Pdf,
                )
        {
            return Err(crate::opt_err_fmt(format_args!(
                "Use {name} with the path of a PDF file."
            )));
        }
        if output.is_some() && !self.stream {
            return Err(crate::opt_err(
                "Use -o with --stream. --overlay takes the path of the SVG files.",
            ));
        }
        Ok(true)
    }

    pub(super) fn run(
        &self,
        input: &str,
        output: Option<&str>,
        password: &Password,
        context: &Context,
    ) -> Result<()> {
        let range = match self.pages {
            Some(list) => list.parse().map_err(|error| page_list(list, &error))?,
            None => PageRange::all(),
        };
        NdjsonWriter::new(std::io::sink(), input)?;
        let mut overlay = self.overlay.map(Overlay::new).transpose()?;
        let mut file_out = output
            .filter(|path| *path != "-")
            .map(RecordFile::new)
            .transpose()?;
        let file = weavon::byte_source::FileByteSource::open(Path::new(input))
            .map_err(|error| crate::native::hints::native_io_error(input, &error))?;
        let mut reader = weavon_pdf::stream_pdf_pages(&file, password, context)?;
        if reader.page_count() == 0 {
            return Err(Error::Parse("The PDF has no pages.".into()).into());
        }
        let numbers: Vec<PageNumber> = range
            .resolve(reader.page_count())
            .map_err(|error| page_list(self.pages.unwrap_or_default(), &error))?
            .into_iter()
            .filter_map(|index| u32::try_from(index + 1).ok().and_then(PageNumber::new))
            .collect();
        if let Some(overlay) = &mut overlay {
            overlay.plan(&numbers, output)?;
        }
        reader.select(&numbers)?;

        let closed = Cell::new(false);
        let mut rollback = Rollback::default();
        let mut records = None;
        let mut options = UnderstandOptions::default();
        options.keep_headers_footers = true;
        while let Some(page) = reader.next() {
            let page = page?;
            let found = understand_page(&page, Some(&reader.summary()), &options, context)?;
            if self.stream {
                let records = match &mut records {
                    Some(records) => records,
                    None => {
                        let out: Box<dyn Write> = match &mut file_out {
                            Some(file) => Box::new(file.create(&mut rollback)?),
                            None => {
                                crate::memory::end_watch_before_output();
                                Box::new(std::io::stdout().lock())
                            }
                        };
                        let pipe = Pipe {
                            out,
                            closed: &closed,
                        };
                        records.insert(NdjsonWriter::new(BufWriter::new(pipe), input)?)
                    }
                };
                records.write_page(&found, None)?;
            }
            if let Some(overlay) = &overlay {
                overlay.write(input, &page, &found, &mut rollback)?;
            } else if closed.get() {
                break;
            }
        }
        if let Some(records) = records {
            let name = output.unwrap_or("<stdout>");
            records
                .into_inner()
                .flush()
                .map_err(|error| crate::io_error(name, "withFile", &error))?;
        }
        if !self.json.enabled() && !reader.diagnostics().is_empty() {
            let text = weavon::render_human(reader.diagnostics(), context.source_map(), false);
            note(text.trim_end());
        }
        if let Some(overlay) = overlay.filter(|_| !self.stream) {
            let count = numbers.len();
            if self.json == JsonMode::Output {
                crate::write_stdout(summary(&overlay, &numbers).as_str().as_bytes())?;
            } else if !self.json.enabled() {
                let files = if count == 1 { "file" } else { "files" };
                note(&format!("Wrote {count} SVG {files} to {}.", overlay.path));
            }
        }
        if let Some(file) = file_out {
            file.publish()?;
        }
        rollback.cancel();
        Ok(())
    }
}

fn summary(overlay: &Overlay<'_>, numbers: &[PageNumber]) -> JsonWriter {
    let mut json = JsonWriter::new();
    json.object(|w| {
        w.field_str("schema", "weavon.extract.overlay")
            .field_str("schema_version", "1.0")
            .field_usize("pages", numbers.len())
            .field("files", |w| {
                w.array(|w| {
                    for &number in numbers {
                        w.item_str(&overlay.file(number).to_string_lossy());
                    }
                });
            });
    });
    json.raw("\n");
    json
}

fn names(format: Option<&str>, id: FormatId) -> bool {
    format.and_then(FormatId::from_name) == Some(id)
}

fn page_list(list: &str, error: &weavon_cos::PageRangeError) -> BoxError {
    crate::opt_err_fmt(format_args!(
        "weavon extract: --pages '{list}' is not valid because {error}."
    ))
}

struct Pipe<'a> {
    out: Box<dyn Write>,
    closed: &'a Cell<bool>,
}

impl Pipe<'_> {
    fn keep<T>(&self, result: std::io::Result<T>, closed: T) -> std::io::Result<T> {
        match result {
            Err(error) if error.kind() == ErrorKind::BrokenPipe => {
                self.closed.set(true);
                Ok(closed)
            }
            result => result,
        }
    }
}

impl Write for Pipe<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.closed.get() {
            return Ok(bytes.len());
        }
        let written = self.out.write(bytes);
        self.keep(written, bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        let flushed = self.out.flush();
        self.keep(flushed, ())
    }
}
