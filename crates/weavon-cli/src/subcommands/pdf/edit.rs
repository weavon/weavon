use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use weavon::{Error, Result, byte_source::SliceSource, shared::sha256_hex};
use weavon_cos::{
    CosDoc, CosLimits, InfoKey, PageRange, Rect, Rotation, Turn, crop_pages, extract_pages,
    merge_documents, repair_document, rotate_pages, set_info,
};

use super::{MAX_BYTES, USAGE};

pub(super) enum Edit<'a> {
    Rotate(PageRange, Rotation),
    Crop(PageRange, Rect),
    Info(InfoKey, &'a str),
    Extract(PageRange),
    Reorder(PageRange),
    Merge,
    Repair,
}

enum Destination<'a> {
    Copy(PathBuf),
    Replace(&'a str),
}

struct Job<'a> {
    op: Edit<'a>,
    files: Vec<&'a str>,
    dest: Destination<'a>,
    expected: Option<&'a str>,
}

fn usage() -> Error {
    Error::Option(USAGE.into())
}

pub(super) fn pdf(error: impl std::fmt::Display) -> Error {
    Error::Pdf(error.to_string().into())
}

pub(super) fn invalid() -> Error {
    pdf("The edited PDF did not pass verification.")
}

fn parse(args: &[String]) -> Result<Job<'_>> {
    let (command, rest) = args.split_first().ok_or_else(usage)?;
    let mut args = rest.iter().map(String::as_str);
    let mut files = Vec::new();
    let mut output = None;
    let mut expected = None;
    let mut pages = None;
    let mut replace = false;
    while let Some(arg) = args.next() {
        if arg == "--" {
            files.extend(args);
            break;
        }
        let (key, inline) = arg
            .split_once('=')
            .map_or((arg, None), |(k, v)| (k, Some(v)));
        let mut value = || {
            inline
                .or_else(|| args.next())
                .filter(|v| !v.is_empty())
                .ok_or_else(usage)
        };
        match key {
            "-o" | "--output" if output.is_none() => output = Some(value()?),
            "--expect-sha256" if expected.is_none() => expected = Some(value()?),
            "--pages" if pages.is_none() => pages = Some(value()?.parse().map_err(pdf)?),
            "--in-place" if !replace && inline.is_none() => replace = true,
            _ if arg.starts_with('-') && arg.parse::<f64>().is_err() => return Err(usage()),
            _ => files.push(arg),
        }
    }
    let &file = files.first().ok_or_else(usage)?;
    let dest = match (replace, output, expected) {
        (true, None, Some(hash)) => Destination::Replace(hash),
        (true, _, _) => {
            return Err(Error::Option(
                "Use --in-place with --expect-sha256 and without -o.".into(),
            ));
        }
        (false, Some(out), _) => Destination::Copy(out.into()),
        (false, None, _) => Destination::Copy(Path::new(file).with_extension("edited.pdf")),
    };
    if pages.is_some() && !matches!(command.as_str(), "rotate" | "crop") {
        return Err(usage());
    }
    let number = |v: &str| v.parse::<f64>().map_err(|_| usage());
    let op = match (command.as_str(), &files[1..]) {
        ("rotate", [degrees]) => {
            let rotation = degrees
                .parse()
                .ok()
                .and_then(Rotation::from_degrees)
                .ok_or_else(usage)?;
            Edit::Rotate(pages.unwrap_or_else(PageRange::all), rotation)
        }
        ("crop", [x1, y1, x2, y2]) => {
            let rect =
                Rect::new(number(x1)?, number(y1)?, number(x2)?, number(y2)?).ok_or_else(usage)?;
            Edit::Crop(pages.unwrap_or_else(PageRange::all), rect)
        }
        ("set-info", [key, text]) => {
            let field = [
                InfoKey::Title,
                InfoKey::Author,
                InfoKey::Subject,
                InfoKey::Keywords,
                InfoKey::Creator,
                InfoKey::Producer,
            ]
            .into_iter()
            .find(|k| k.name().eq_ignore_ascii_case(key))
            .ok_or_else(usage)?;
            Edit::Info(field, text)
        }
        ("extract", [list]) => Edit::Extract(list.parse().map_err(pdf)?),
        ("reorder", [list]) => Edit::Reorder(list.parse().map_err(pdf)?),
        ("merge", [_, ..]) => Edit::Merge,
        ("repair", []) => Edit::Repair,
        _ => return Err(usage()),
    };
    if !matches!(op, Edit::Merge) {
        files.truncate(1);
    }
    Ok(Job {
        op,
        files,
        dest,
        expected,
    })
}

fn read(path: &Path, limit: usize) -> Result<Vec<u8>> {
    weavon::read_regular_nofollow_file(path, Some(limit))
        .map_err(|err| weavon::error::io_error(&path.to_string_lossy(), "readFile", &err))
}

fn limits(repair: bool) -> CosLimits {
    CosLimits {
        max_repair_len: if repair { MAX_BYTES as u64 } else { 0 },
        max_output_len: MAX_BYTES as u64,
        ..CosLimits::default()
    }
}

pub(super) fn run(args: &[String]) -> Result<i32> {
    let job = parse(args)?;
    let mut sources = Vec::new();
    let mut remaining = MAX_BYTES;
    for &file in &job.files {
        let bytes = read(Path::new(file), remaining)?;
        if sources.is_empty()
            && job
                .expected
                .is_some_and(|hash| !sha256_hex(&bytes).eq_ignore_ascii_case(hash))
        {
            return Err(pdf("The SHA-256 digest does not match the file."));
        }
        remaining -= bytes.len();
        sources.push(SliceSource(bytes));
    }
    let docs = sources
        .iter()
        .map(|s| CosDoc::open(s, limits(matches!(job.op, Edit::Repair))))
        .collect::<std::result::Result<Vec<_>, _>>()
        .map_err(pdf)?;
    let doc = &docs[0];
    let mut bytes = Vec::new();
    match &job.op {
        Edit::Rotate(range, rotation) => rotate_pages(doc, range, Turn::To(*rotation), &mut bytes),
        Edit::Crop(range, rect) => crop_pages(doc, range, *rect, &mut bytes),
        Edit::Info(key, text) => set_info(doc, &[(*key, Some(text))], &mut bytes),
        Edit::Extract(range) | Edit::Reorder(range) => {
            if matches!(job.op, Edit::Reorder(_)) {
                let count = doc.pages().map_err(pdf)?.len();
                if range.resolve(count).map_err(pdf)?.len() != count {
                    return Err(Error::Option("List each page once for reorder.".into()));
                }
            }
            extract_pages(doc, range, &mut bytes)
        }
        Edit::Merge => {
            merge_documents(&docs.iter().collect::<Vec<_>>(), &limits(false), &mut bytes)
        }
        Edit::Repair => repair_document(doc, &mut bytes),
    }
    .map_err(pdf)?;
    let input = Path::new(job.files[0]);
    let dest = match &job.dest {
        Destination::Copy(path) => path.as_path(),
        Destination::Replace(_) => input,
    };
    let staged = TempFile::write(dest, &bytes)?;
    let saved = read(&staged.0, bytes.len())?;
    if saved != bytes {
        return Err(invalid());
    }
    drop(bytes);
    let result = SliceSource(saved);
    let output = CosDoc::open(&result, limits(false)).map_err(pdf)?;
    super::verify::verify(&job.op, &docs, &output, &sources, &result.0)?;
    for (file, source) in job.files.iter().zip(&sources) {
        if read(Path::new(file), source.0.len())? != source.0 {
            return Err(pdf("An input file changed during the edit."));
        }
    }
    match job.dest {
        Destination::Copy(_) => fs::hard_link(&staged.0, dest).map_err(pdf)?,
        Destination::Replace(hash) => {
            let _lock = TempFile::lock(input)?;
            let undo = input.with_extension(format!("{}.undo", hash.to_ascii_lowercase()));
            let backup = TempFile::write(&undo, &sources[0].0)?;
            if read(&backup.0, sources[0].0.len())? != sources[0].0 {
                return Err(invalid());
            }
            match fs::hard_link(&backup.0, &undo) {
                Ok(()) => {}
                Err(e)
                    if e.kind() == ErrorKind::AlreadyExists
                        && read(&undo, sources[0].0.len())? == sources[0].0 => {}
                Err(e) => return Err(pdf(e)),
            }
            sync_parent(&undo)?;
            if read(input, sources[0].0.len())? != sources[0].0 {
                return Err(pdf("The source changed before replacement."));
            }
            fs::rename(&staged.0, input).map_err(pdf)?;
            sync_parent(input)?;
        }
    }
    Ok(0)
}

#[cfg(unix)]
fn sync_parent(path: &Path) -> Result<()> {
    let dir = path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::File::open(dir)
        .and_then(|dir| dir.sync_all())
        .map_err(pdf)
}

#[cfg(not(unix))]
fn sync_parent(_: &Path) -> Result<()> {
    Ok(())
}

struct TempFile(PathBuf);

impl TempFile {
    fn create(path: PathBuf) -> std::io::Result<(Self, fs::File)> {
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let file = opts.open(&path)?;
        Ok((Self(path), file))
    }

    fn write(dest: &Path, bytes: &[u8]) -> Result<Self> {
        let mut nonce = [0u8; 16];
        getrandom::fill(&mut nonce).map_err(pdf)?;
        let path = dest.with_file_name(format!(".weavon-{:032x}.tmp", u128::from_ne_bytes(nonce)));
        let (temp, mut file) = Self::create(path).map_err(pdf)?;
        file.write_all(bytes).map_err(pdf)?;
        file.sync_all().map_err(pdf)?;
        Ok(temp)
    }

    fn lock(input: &Path) -> Result<Self> {
        let mut name = OsString::from(".");
        name.push(input.file_name().ok_or_else(usage)?);
        name.push(".weavon.lock");
        let path = input.with_file_name(name);
        match Self::create(path.clone()) {
            Ok((lock, _)) => Ok(lock),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Err(pdf(format!(
                "Another in-place edit of {} is running. If no edit runs, delete {}.",
                input.display(),
                path.display()
            ))),
            Err(e) => Err(pdf(e)),
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
