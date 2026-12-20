use std::cell::Cell;
use std::fs::OpenOptions;
use std::io::{BufWriter, ErrorKind, Write};
use std::path::{MAIN_SEPARATOR, Path, PathBuf};

use weavon::{Context, Error, FormatId, Password, Result};
use weavon_cos::PageRange;
use weavon_pages::{OverlayOptions, Page, PageNumber, render_overlay_svg};
use weavon_understand::{NdjsonWriter, PageUnderstanding, UnderstandOptions, understand_page};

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
            || from.is_some() && !names(from, FormatId::Pdf)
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
        let mut overlay = self.overlay.map(Overlay::new).transpose()?;
        let file = weavon::byte_source::FileByteSource::open(Path::new(input))
            .map_err(|error| crate::native::hints::native_io_error(input, &error))?;
        let mut reader = weavon_pdf::stream_pdf_pages(&file, password, context)?;
        if reader.page_count() == 0 {
            return Err(Error::Pdf("The PDF has no pages.".into()));
        }
        let numbers: Vec<PageNumber> = range
            .resolve(reader.page_count())
            .map_err(|error| page_list(self.pages.unwrap_or_default(), &error))?
            .into_iter()
            .filter_map(|index| u32::try_from(index + 1).ok().and_then(PageNumber::new))
            .collect();
        if let Some(overlay) = &mut overlay {
            overlay.plan(&numbers)?;
        }
        reader.select(&numbers)?;

        let closed = Cell::new(false);
        let mut records = None;
        let mut options = UnderstandOptions::default();
        options.keep_headers_footers = true;
        while let Some(page) = reader.next() {
            let page = page?;
            let found = understand_page(&page, Some(&reader.summary()), &options, context)?;
            if self.stream {
                let records = match &mut records {
                    Some(records) => records,
                    None => records.insert(NdjsonWriter::new(
                        BufWriter::new(Pipe::open(output, &closed)?),
                        input,
                    )?),
                };
                records.write_page(&found, None)?;
            }
            if let Some(overlay) = &overlay {
                overlay.write(input, &page, &found)?;
            } else if closed.get() {
                break;
            }
        }
        if let Some(records) = records {
            let name = output.unwrap_or("<stdout>");
            records
                .into_inner()
                .flush()
                .map_err(|error| weavon::error::io_error(name, "withFile", &error))?;
        }
        if !self.json.enabled() {
            if !reader.diagnostics().is_empty() {
                let text = weavon::render_human(reader.diagnostics(), context.source_map(), false);
                note(text.trim_end());
            }
            if let Some(overlay) = overlay.filter(|_| !self.stream) {
                let count = numbers.len();
                let files = if count == 1 { "file" } else { "files" };
                note(&format!("Wrote {count} SVG {files} to {}.", overlay.path));
            }
        }
        Ok(())
    }
}

fn names(format: Option<&str>, id: FormatId) -> bool {
    format.and_then(FormatId::from_name) == Some(id)
}

fn page_list(list: &str, error: &weavon_cos::PageRangeError) -> Error {
    crate::opt_err_fmt(format_args!(
        "weavon extract: --pages '{list}' is not valid because {error}."
    ))
}

struct Pipe<'a> {
    out: Box<dyn Write>,
    closed: &'a Cell<bool>,
}

impl<'a> Pipe<'a> {
    fn open(output: Option<&str>, closed: &'a Cell<bool>) -> Result<Self> {
        let out: Box<dyn Write> = match output.filter(|path| *path != "-") {
            Some(path) => {
                make_folder(Path::new(path).parent())?;
                Box::new(
                    std::fs::File::create(path)
                        .map_err(|error| weavon::error::io_error(path, "withFile", &error))?,
                )
            }
            None => {
                crate::memory::end_watch_before_output();
                Box::new(std::io::stdout().lock())
            }
        };
        Ok(Self { out, closed })
    }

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

struct Overlay<'a> {
    path: &'a str,
    folder: bool,
    first: Option<PageNumber>,
}

impl<'a> Overlay<'a> {
    fn new(path: &'a str) -> Result<Self> {
        let extension = Path::new(path).extension();
        let is_svg = extension.is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
        let folder = path.ends_with(['/', MAIN_SEPARATOR]) || Path::new(path).is_dir();
        if path.is_empty() || path == "-" || (extension.is_some() && !is_svg && !folder) {
            return Err(crate::opt_err_fmt(format_args!(
                "--overlay takes a folder or a .svg file, not '{path}'."
            )));
        }
        Ok(Self {
            path,
            folder: folder || !is_svg,
            first: None,
        })
    }

    fn file(&self, number: PageNumber) -> PathBuf {
        let path = Path::new(self.path);
        if self.folder {
            path.join(format!("page-{}.svg", number.get()))
        } else if self.first == Some(number) {
            path.to_path_buf()
        } else {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            path.with_file_name(format!("{stem}-{}.svg", number.get()))
        }
    }

    fn plan(&mut self, numbers: &[PageNumber]) -> Result<()> {
        self.first = numbers.first().copied();
        let mut files = numbers.iter().map(|&number| self.file(number));
        match files.find(|file| file.symlink_metadata().is_ok()) {
            Some(file) => Err(exists(&file)),
            None => Ok(()),
        }
    }

    fn write(&self, input: &str, page: &Page, found: &PageUnderstanding) -> Result<()> {
        let boxes = found.overlay_boxes(input)?;
        let svg = render_overlay_svg(page, &boxes, &OverlayOptions::default())
            .map_err(|error| Error::Pdf(format!("page {}: {error}", page.number.get()).into()))?;
        let file = self.file(page.number);
        make_folder(file.parent())?;
        let failed = |error: std::io::Error| match error.kind() {
            ErrorKind::AlreadyExists => exists(&file),
            _ => weavon::error::io_error(&file.to_string_lossy(), "withFile", &error),
        };
        let mut out = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&file)
            .map_err(failed)?;
        out.write_all(svg.as_bytes()).map_err(|error| {
            let _ = std::fs::remove_file(&file);
            failed(error)
        })
    }
}

fn exists(file: &Path) -> Error {
    crate::opt_err_fmt(format_args!(
        "{} exists. Give --overlay a new name.",
        file.display()
    ))
}

fn make_folder(folder: Option<&Path>) -> Result<()> {
    match folder {
        Some(folder) if !folder.as_os_str().is_empty() => {
            std::fs::create_dir_all(folder).map_err(|error| {
                weavon::error::io_error(&folder.to_string_lossy(), "createDirectory", &error)
            })
        }
        _ => Ok(()),
    }
}
