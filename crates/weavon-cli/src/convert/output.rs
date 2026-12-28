//! The writer of a conversion, the log and the output files.

use super::*;
use weavon::os_path::decode;

use crate::staged::{StagedFile, TEMPORARY, replaced_permissions};

/// The start of the message for an output that is a link, a folder or a device.
pub(super) const OUTPUT_NEEDS: &str = "An output needs";

/// Pandoc writes the log after the conversion (so it reads its inputs first)
/// and before the output; a failure for warnings writes no output. In
/// native mode, a structured warning or error, for example
/// `W_PDF_GLYPH_MISSING`, also fails `--fail-if-warnings`.
pub(super) fn finalize_log_and_warnings(settings: &Settings, context: &Context) -> Result<()> {
    if let Some(path) = &settings.log_file {
        write_log(path, context.log())?;
    }
    let logged_warning = context
        .log()
        .iter()
        .any(|message| message.level() <= Verbosity::Warning);
    let structured_warning = settings.native.mode.is_native()
        && context.diagnostics().iter().any(|diagnostic| {
            matches!(
                diagnostic.severity,
                weavon::Severity::Warning | weavon::Severity::Error
            )
        });
    if settings.fail_if_warnings && (logged_warning || structured_warning) {
        return Err(Error::FailOnWarning.into());
    }
    Ok(())
}

/// Creates missing parent directories of `path` matching Haskell's
/// `createDirectoryIfMissing True` on the normalized parent path (I-CLI-29).
pub(super) fn create_parent_dirs(path: &str) -> Result<()> {
    let Some(parent) = Path::new(path).parent() else {
        return Ok(());
    };
    let raw = parent.to_string_lossy();
    if raw.is_empty() {
        return Ok(());
    }
    let normalized = crate::defaults::collapse_separators(&raw);
    if normalized.is_empty() || normalized == "." || normalized == "/" {
        return Ok(());
    }
    create_dir_if_missing(&normalized)
}

fn create_dir_if_missing(dir: &str) -> Result<()> {
    let path = decode(dir);
    if path.is_dir() {
        return Ok(());
    }
    match std::fs::create_dir(&path) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = Path::new(dir).parent() {
                let parent_str = parent.to_string_lossy();
                if !parent_str.is_empty() && parent_str != dir {
                    create_dir_if_missing(&parent_str)?;
                    return Ok(std::fs::create_dir(&path).or_else(|retry_error| {
                        if path.is_dir() {
                            Ok(())
                        } else {
                            Err(io_error(dir, "createDirectory", &retry_error))
                        }
                    })?);
                }
            }
            Err(io_error(dir, "createDirectory", &error).into())
        }
        Err(_) if path.is_dir() => Ok(()),
        Err(error) => Err(io_error(dir, "createDirectory", &error).into()),
    }
}

/// Writes the output to a file or to standard output.
pub(super) fn write_output(
    mode: weavon::CompatMode,
    output: Option<&str>,
    bytes: &[u8],
) -> Result<()> {
    match output {
        // The output file is written also in sandbox mode, so it bypasses the host.
        Some(path) => {
            crate::memory::end_watch_before_output();
            let target = decode(path);
            crate::memory::child::record_output(&target);
            create_parent_dirs(path)?;
            std::fs::write(target, bytes).map_err(|error| write_error(path, "withFile", &error))
        }
        None if mode.is_native() => Ok(crate::write_stdout(bytes)?),
        None => {
            crate::memory::end_watch_before_output();
            let mut stdout = std::io::stdout().lock();
            let written = stdout.write_all(bytes).and_then(|()| stdout.flush());
            stdout_result(mode, written, bytes.len())
        }
    }
}

/// <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> keeps a shorter output in a buffer, and does not report a failed
/// write of that buffer at its end.
const PANDOC_BUFFER_BYTES: usize = 8 << 10;

/// The result of a write of `len` bytes of output to standard output. Only
/// compat mode reports a closed pipe.
fn stdout_result(mode: weavon::CompatMode, written: std::io::Result<()>, len: usize) -> Result<()> {
    match written {
        Err(error)
            if error.kind() == std::io::ErrorKind::BrokenPipe
                && !mode.is_native()
                && len >= PANDOC_BUFFER_BYTES =>
        {
            Err(crate::io_err(
                "<stdout>: hPutBuf: resource vanished (Broken pipe)",
            ))
        }
        written => crate::stdout_result(written),
    }
}

/// Returns `true` when `path` has the extension `.zip` (any case).
pub(super) fn is_zip_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("zip"))
}

/// The error for an output folder that the program could not make.
fn new_folder_error(dir: &str, error: &std::io::Error) -> BoxError {
    if error.kind() == std::io::ErrorKind::AlreadyExists && decode(dir).is_dir() {
        app_err!("Output directory '{}' already exists.", dir)
    } else {
        io_error(dir, "createDirectory", error).into()
    }
}

/// Writes the files of the `chunkedhtml` archive `zip` into the new folder
/// `dir`, as Pandoc does. An existing `dir` is an error, so no file is
/// replaced. An entry with an absolute path or a `..` part is an error.
#[cold]
#[inline(never)]
pub(super) fn write_chunked_html_dir(dir: &str, zip: &[u8]) -> Result<()> {
    use weavon_archive::zip::{Archive, ArchiveLimits};
    crate::memory::end_watch_before_output();
    let folder = decode(dir);
    crate::memory::child::record_output(&folder);
    create_parent_dirs(dir)?;
    std::fs::create_dir(&folder).map_err(|error| new_folder_error(dir, &error))?;
    let archive_error = |error: weavon_archive::zip::ArchiveError| {
        crate::io_err(&weavon_data::concat3(dir, ": ", &error.to_string()))
    };
    let mut archive = Archive::open(zip, ArchiveLimits::default()).map_err(archive_error)?;
    let names: Vec<String> = archive
        .entry_names()
        .into_iter()
        .map(str::to_owned)
        .collect_vec();
    for name in names {
        if name.ends_with('/') {
            continue;
        }
        let safe = !name.is_empty()
            && !name.starts_with('/')
            && !name.contains(['\\', ':'])
            && name
                .split('/')
                .all(|part| !weavon::ast::is_name!(part, "" | "." | ".."));
        if !safe {
            return Err(io_err!(
                "{}: unsafe path in the chunkedhtml archive: {}",
                dir,
                name
            ));
        }
        let path = folder.join(&name);
        let shown = path.to_string_lossy().into_owned();
        crate::memory::child::record_output(&path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| io_error(&parent.to_string_lossy(), "createDirectory", &error))?;
        }
        let contents = archive
            .read(&name)
            .map_err(archive_error)?
            .unwrap_or_default();
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .and_then(|mut file| file.write_all(&contents))
            .map_err(|error| write_error(&shown, "withFile", &error))?;
    }
    Ok(())
}

/// Opens standard output without the line buffer of `Stdout`, which looks for
/// a line end in all the bytes of each write. JSON output is one long line.
#[cfg(unix)]
fn stdout_stream() -> std::io::Result<std::fs::File> {
    use std::os::fd::AsFd as _;
    let stdout = std::io::stdout().as_fd().try_clone_to_owned()?;
    Ok(stdout.into())
}

#[cfg(not(unix))]
fn stdout_stream() -> std::io::Result<std::io::StdoutLock<'static>> {
    Ok(std::io::stdout().lock())
}

/// Streams Pandoc JSON directly into a 64 KiB buffered writer without
/// materializing the full JSON string while the `Pandoc` AST is still live.
pub(super) fn stream_json_output(
    mode: weavon::CompatMode,
    doc: &Pandoc,
    output: Option<&str>,
    standalone: bool,
    eol: Eol,
) -> Result<()> {
    let trailer: &[u8] = if standalone {
        b""
    } else if eol.is_crlf() {
        b"\r\n"
    } else {
        b"\n"
    };
    crate::memory::end_watch_before_output();
    match output {
        Some(path) => {
            let target = decode(path);
            crate::memory::child::record_output(&target);
            create_parent_dirs(path)?;
            let file = std::fs::File::create(target)
                .map_err(|error| write_error(path, "withFile", &error))?;
            stream_json(doc, trailer, file).map_err(|error| write_error(path, "withFile", &error))
        }
        None => {
            let output = match stdout_stream() {
                Ok(output) => output,
                Err(error) => return crate::stdout_result(Err(error)),
            };
            let mut stdout = Counted {
                output,
                accepted: 0,
                offered: 0,
            };
            let written = stream_json(doc, trailer, &mut stdout);
            stdout_result(mode, written, stdout.offered)
        }
    }
}

/// Counts the bytes that `output` accepted. `offered` also has the bytes of the
/// last write, which can fail.
struct Counted<W> {
    output: W,
    accepted: usize,
    offered: usize,
}

impl<W: std::io::Write> std::io::Write for Counted<W> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.offered = self.accepted.saturating_add(bytes.len());
        let taken = self.output.write(bytes)?;
        self.accepted = self.accepted.saturating_add(taken);
        Ok(taken)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.output.flush()
    }
}

fn stream_json(doc: &Pandoc, trailer: &[u8], output: impl std::io::Write) -> std::io::Result<()> {
    let mut writer = BufWriter::with_capacity(64 << 10, output);
    weavon::ast::json::to_json_writer(doc, &mut writer)?;
    writer.write_all(trailer)?;
    writer.flush()
}

/// The writer of a conversion: a built-in writer, or a custom writer
/// script with its kind and the extension names that it sees.
pub(super) enum OutputWriter {
    Builtin(weavon::Writer),
    Script(crate::lua::CustomScript, ScriptKind, Vec<weavon::ast::Text>),
}

impl OutputWriter {
    /// `true` when the writer uses the template text. A custom writer gets
    /// the template in its options.
    pub(super) fn renders_template(&self) -> bool {
        match self {
            OutputWriter::Builtin(writer) => writer.renders_template(),
            OutputWriter::Script(..) => true,
        }
    }

    pub(super) fn lays_out_what_it_drops(&self) -> bool {
        matches!(self, OutputWriter::Builtin(_))
    }

    pub(super) fn write(
        &mut self,
        doc: &Pandoc,
        options: &WriterOptions,
        context: &mut Context,
    ) -> Result<Output> {
        match self {
            OutputWriter::Builtin(writer) => Ok(writer.write(doc, options, context)?),
            OutputWriter::Script(script, kind, names) => {
                script.write(*kind, doc, options, names, context)
            }
        }
    }
}

pub(crate) fn replace_atomically(output: &Path, bytes: &[u8]) -> Result<()> {
    stage(output, bytes)?.publish()
}

fn stage(output: &Path, bytes: &[u8]) -> Result<StagedFile> {
    let replaced = replaced_permissions(output, OUTPUT_NEEDS)?;
    StagedFile::write(TEMPORARY, output, replaced, bytes)
}

pub(super) struct StagedMedia {
    dir: String,
    path: String,
    bytes: Vec<u8>,
}

pub(super) fn write_media(
    staged: Option<&mut Vec<StagedMedia>>,
    dir: &str,
    path: &str,
    bytes: Vec<u8>,
    context: &mut Context,
) -> std::io::Result<()> {
    if let Some(staged) = staged {
        staged.push(StagedMedia {
            dir: dir.to_owned(),
            path: path.to_owned(),
            bytes,
        });
        return Ok(());
    }
    crate::memory::child::record_output(&Path::new(dir).join(path));
    context.host().write_media_file(dir, path, &bytes)
}

pub(super) fn envelope(
    converted: Converted,
    facts: Option<Facts>,
    inputs: &[String],
) -> Result<Converted> {
    let meta = facts
        .ok_or_else(|| opt_err!("weavon: --envelope needs the conversion of an input."))?
        .into_meta();
    let source = match inputs {
        [input] if input != "-" => Some(input.as_str()),
        _ => None,
    };
    let wrap = |converted| {
        let text = match converted {
            Converted::Bytes(bytes) | Converted::Ansi(bytes) => String::from_utf8(bytes).ok(),
            _ => None,
        };
        let text = text.ok_or_else(|| {
            opt_err!("weavon: --envelope needs text output, and this output is not UTF-8 text.")
        })?;
        Ok(Converted::Bytes(
            crate::envelope::wrap(&text, &meta, source, false)?.into_bytes(),
        ))
    };
    match converted {
        Converted::Targets { mut outputs, media } => {
            for (_, output) in &mut outputs {
                *output = wrap(std::mem::replace(output, Converted::Streamed))?;
            }
            Ok(Converted::Targets { outputs, media })
        }
        converted => wrap(converted),
    }
}

pub(super) fn commit(
    outputs: Vec<(String, Converted)>,
    media: Vec<StagedMedia>,
    context: &mut Context,
) -> Result<()> {
    crate::memory::end_watch_before_output();
    let mut staged = Vec::with_capacity(outputs.len());
    let mut folders = Vec::new();
    for (path, converted) in outputs {
        let target = decode(&path);
        crate::memory::child::record_output(&target);
        match converted {
            Converted::ChunkedHtml(zip) if !is_zip_path(&path) => folders.push((path, zip)),
            Converted::Bytes(bytes) | Converted::Ansi(bytes) | Converted::ChunkedHtml(bytes) => {
                staged.push(stage(&target, &bytes)?);
            }
            Converted::Streamed | Converted::Targets { .. } => {}
        }
    }
    if let Some((dir, _)) = folders
        .iter()
        .find(|(dir, _)| std::fs::symlink_metadata(decode(dir)).is_ok())
    {
        let exists = std::io::ErrorKind::AlreadyExists.into();
        return Err(new_folder_error(dir, &exists));
    }
    for StagedMedia { dir, path, bytes } in media {
        write_media(None, &dir, &path, bytes, context)
            .map_err(|error| write_error(&path, "withBinaryFile", &error))?;
    }
    for (dir, zip) in &folders {
        write_chunked_html_dir(dir, zip)?;
    }
    for mut file in staged {
        file.publish()?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_output_is_replaced_by_a_rename() {
        let dir = std::env::temp_dir().join(format!("weavon-replace-{}", std::process::id()));
        let output = dir.join("sub/out.html");
        replace_atomically(&output, b"one").unwrap();
        replace_atomically(&output, b"two").unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), b"two");
        let names: Vec<_> = std::fs::read_dir(dir.join("sub"))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with("._"))
            .collect();
        assert_eq!(names, ["out.html"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
