//! The host of a `--sandbox` run. It permits only the files and the URLs
//! that the caller names.

use super::*;
use crate::convert::input::input_path;
use crate::lists::PushAll as _;
use std::collections::BTreeSet;
use weavon::shared::IntoText;

/// The host of `--sandbox`: it reads only the local files and command-line
/// input URLs that the command line or a defaults file names, and only when
/// the conversion needs them. Secondary remote resources (images, CSS,
/// includes) and all other system access are blocked, and permitted input URLs
/// still pass through the same network address guard as non-sandbox runs.
///
/// The font files of the embedded PDF engine are permitted only when the
/// caller names them: a `-V` or `-M` value (or a `variables` or `metadata`
/// key of a defaults file) of `mainfont`, `monofont`, `CJKmainfont` or
/// `pdf-font`, and the font packs of the user data folder. Metadata in the
/// document itself never permits a file. Only the font loader reads these
/// files ([`weavon::Host::read_font`]): an image or an include that names
/// one stays blocked.
#[derive(Debug, Default)]
pub struct SandboxHost {
    permitted: HashSet<String>,
    /// Permitted command-line input HTTP(S) URLs (with `#fragment` stripped).
    permitted_urls: HashSet<String>,
    /// Guarded network host used only for permitted command-line input URLs.
    inner: weavon::GuardedNativeHost,
    filter_host: weavon::ScopedNativeHost,
    /// The font files that the caller names. Only regular files read.
    fonts: BTreeSet<String>,
    /// The font packs of the user data folder. A pack reads only when it is
    /// a regular file in the font pack folder after all links.
    font_packs: HashSet<String>,
    extract_media: Option<String>,
    current_folder_only: bool,
    allow_external_filters: bool,
    has_wasm_filter: bool,
}

pub(crate) fn read_outside_as_missing(path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    use crate::subcommands::document::{CurrentFolder, read_beneath_current_folder};

    match read_beneath_current_folder(path, max_bytes as u64)? {
        CurrentFolder::Inside(bytes) => Ok(bytes),
        CurrentFolder::Outside => Err(std::io::ErrorKind::NotFound.into()),
    }
}

/// Returns the font files that the caller names for the embedded PDF engine:
/// the `-V` and `-M` values of [`weavon_pdf::EMBEDDED_FONT_FIELDS`] (also
/// from a defaults file) that name font files. The document metadata is not
/// in `settings`, so it never adds a file.
pub(crate) fn caller_font_files(settings: &Settings) -> BTreeSet<String> {
    fn json_texts(value: &VarJson, out: &mut Vec<String>) {
        match value {
            VarJson::String(text) => out.push(text.clone()),
            VarJson::Array(items) => items.iter().for_each(|item| json_texts(item, out)),
            _ => {}
        }
    }
    let is_font_field = |name: &str| weavon_pdf::EMBEDDED_FONT_FIELDS.contains(&name);
    let mut values = Vec::new();
    for (name, value) in &settings.variables {
        if is_font_field(name) {
            match value {
                VarValue::Text(text) => values.push(text.clone()),
                VarValue::Json(json) => json_texts(json, &mut values),
            }
        }
    }
    for (name, value) in &settings.metadata {
        if is_font_field(name) {
            match value {
                MetaValue::MetaList(items) => {
                    values.push_all(items.iter().map(weavon_pdf::embedded_font_meta_text));
                }
                MetaValue::MetaBool(_) => {}
                other => values.push(weavon_pdf::embedded_font_meta_text(other)),
            }
        }
    }
    let mut out = BTreeSet::new();
    for value in &values {
        if let Some(path) = weavon_pdf::embedded_font_path(value) {
            out.insert(path);
        }
    }
    out
}

/// Reads the font pack `path` when it is a regular file in its folder (the
/// font pack folder) after all links are resolved. A link in the font pack
/// folder to a file in another folder gives "not found".
fn read_font_pack(path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
    let folder = Path::new(path)
        .parent()
        .ok_or(std::io::ErrorKind::NotFound)?
        .canonicalize()?;
    let file = Path::new(path).canonicalize()?;
    if !file.starts_with(&folder) {
        return Err(std::io::ErrorKind::NotFound.into());
    }
    let file = file.to_str().ok_or(std::io::ErrorKind::NotFound)?;
    weavon::Host::read_regular_file(&mut weavon::NativeHost, file, Some(max_bytes))
}

impl SandboxHost {
    /// Returns a host that permits the files that the settings name: each
    /// named file and a highlighting theme file. Templates are read past
    /// this host (`TemplateFiles`).
    pub fn new(settings: &Settings, inputs: &[String], data_dir: &str) -> Self {
        let mode = settings.native.mode;
        let input_paths = inputs
            .iter()
            .map(|input| input_path(input, mode).into_owned());
        let mut permitted: HashSet<String> = settings
            .metadata_files
            .iter()
            .chain(&settings.css)
            .chain(&settings.syntax_definitions)
            .chain(settings.abbreviations.iter())
            .chain(settings.epub_metadata.iter())
            .cloned()
            .chain(sandbox_named_files(settings))
            .chain(input_paths)
            .collect();
        for include in settings
            .include_in_header
            .iter()
            .chain(&settings.include_before_body)
            .chain(&settings.include_after_body)
        {
            if let Ok(name) = resource_name(include, mode) {
                permitted.extend(resource_candidates(&name, &settings.resource_path));
            }
        }
        if settings.syntax_highlighting.ends_with(".theme") {
            permitted.insert(settings.syntax_highlighting.clone());
        }
        let extra_data_dirs = match settings.native.current_folder_only {
            true => Vec::new(),
            false => crate::pandoc_data_dirs(),
        };
        for dir in std::iter::once(data_dir).chain(extra_data_dirs.iter().map(String::as_str)) {
            permitted.extend(
                settings
                    .metadata_files
                    .iter()
                    .filter(|path| stays_in_metadata_directory(path))
                    .map(|path| data_metadata_file(path, dir)),
            );
            permitted.insert(data_abbreviations(dir));
        }
        // `--resolve-citations` names the citation lockfile: `lockfile`
        // mode reads it with no network access.
        if settings.native.mode.is_native()
            && settings.native.resolve_citations
                != weavon::citations_lock::ResolveCitationsMode::Off
        {
            permitted.insert(
                settings
                    .native
                    .citations_lockfile
                    .clone()
                    .unwrap_or_else(|| weavon::citations_lock::DEFAULT_LOCKFILE.to_owned()),
            );
        }
        let allow_external_filters = mode.is_compat();
        let mut has_wasm_filter = false;
        let path_variable = std::env::var("PATH").unwrap_or_default();
        for filter in &settings.filters {
            if let Filter::Json(path) = filter {
                let wasm = crate::filter::is_wasm(path);
                if wasm {
                    has_wasm_filter = true;
                }
                if allow_external_filters || wasm {
                    permitted.extend(crate::filter::candidates_with_extra_for_mode(
                        path,
                        data_dir,
                        &extra_data_dirs,
                        &path_variable,
                        allow_external_filters || wasm,
                    ));
                }
            }
        }
        let permitted_urls: HashSet<String> = inputs
            .iter()
            .filter(|input| super::is_http_url(input))
            .map(|url| url.split('#').next().unwrap_or(url).to_owned())
            .collect();
        SandboxHost {
            permitted,
            permitted_urls,
            inner: crate::native_host(settings, inputs),
            filter_host: weavon::ScopedNativeHost::new(),
            fonts: caller_font_files(settings),
            font_packs: weavon_pdf::embedded_font_pack_paths(data_dir)
                .into_iter()
                .collect(),
            extract_media: settings.extract_media.clone(),
            current_folder_only: settings.native.current_folder_only,
            allow_external_filters,
            has_wasm_filter,
        }
    }

    fn is_permitted(&self, path: &str) -> bool {
        self.permitted.contains(path)
            && (!self.current_folder_only
                || crate::subcommands::document::is_in_current_folder(path))
    }

    fn check_read(&self, path: &str) -> std::io::Result<()> {
        if !self.is_permitted(path) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        if cfg!(windows) && Path::new(path).is_dir() {
            return Err(std::io::ErrorKind::IsADirectory.into());
        }
        Ok(())
    }
}

impl weavon::Host for SandboxHost {
    fn is_sandboxed(&self) -> bool {
        true
    }

    /// Reads a named file, also `/dev/stdin` or a pipe with a writer, as Pandoc does.
    fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
        self.read_file_limited(path, usize::MAX)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        self.check_read(path)?;
        if self.current_folder_only {
            return read_outside_as_missing(path, max_bytes);
        }
        weavon::read_real_file_limited(path, max_bytes)
    }

    /// Reads a permitted file strictly as a regular non-symlink file, bounded
    /// by `max_bytes`, so symlinks and FIFOs cannot escape or block `--sandbox`.
    fn read_regular_file(
        &mut self,
        path: &str,
        max_bytes: Option<usize>,
    ) -> std::io::Result<Vec<u8>> {
        self.check_read(path)?;
        if self.current_folder_only {
            return read_outside_as_missing(path, max_bytes.unwrap_or(usize::MAX));
        }
        read_regular_file_nofollow(path, max_bytes)
    }

    fn open_regular_file(
        &mut self,
        path: &str,
        max_bytes: u64,
    ) -> std::io::Result<Box<dyn weavon::byte_source::ByteSource>> {
        self.check_read(path)?;
        if self.current_folder_only {
            let max_bytes = usize::try_from(max_bytes).unwrap_or(usize::MAX);
            let bytes = read_outside_as_missing(path, max_bytes)?;
            return Ok(Box::new(weavon::byte_source::SliceSource(bytes)));
        }
        let source = weavon::byte_source::FileByteSource::open(Path::new(path))?;
        if weavon::byte_source::ByteSource::len(&source) > max_bytes {
            return Err(std::io::Error::new(
                std::io::ErrorKind::FileTooLarge,
                say!("{}: file is larger than {} bytes", display: path, max_bytes),
            ));
        }
        Ok(Box::new(source))
    }

    /// Reads a font file that the caller names, or a font pack of the user
    /// data folder. Only regular files read, so a device or a pipe never
    /// opens.
    fn read_font(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        let named = self.fonts.contains(path);
        if self.current_folder_only && (named || self.font_packs.contains(path)) {
            read_outside_as_missing(path, max_bytes)
        } else if named {
            weavon::Host::read_regular_file(&mut weavon::NativeHost, path, Some(max_bytes))
        } else if self.font_packs.contains(path) {
            read_font_pack(path, max_bytes)
        } else {
            Err(std::io::ErrorKind::NotFound.into())
        }
    }

    /// Only a named regular file exists, so a check never blocks on a device.
    fn file_exists(&mut self, path: &str) -> bool {
        self.is_permitted(path) && Path::new(path).is_file()
    }

    /// Gives the kind of a named file only.
    fn path_kind(&mut self, path: &str, follow_links: bool) -> std::io::Result<weavon::PathKind> {
        if !self.is_permitted(path) {
            return Err(std::io::ErrorKind::NotFound.into());
        }
        weavon::Host::path_kind(&mut weavon::NativeHost, path, follow_links)
    }

    fn write_media_file(
        &mut self,
        root_dir: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> std::io::Result<()> {
        if self.extract_media.as_deref() == Some(root_dir) {
            let base = sandbox_media_write_root(root_dir, self.current_folder_only)?;
            let policy = weavon::CapabilityPolicy::deny_all().allow_write_root(base);
            let mut host = weavon::PolicyHost::new(weavon::NativeHost.boxed(), policy);
            weavon::Host::write_media_file(&mut host, root_dir, rel_path, contents)
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                say!(
                    "{}: media extraction path is not permitted in sandbox",
                    root_dir
                ),
            ))
        }
    }

    fn fetch(
        &mut self,
        request: &weavon::FetchRequest<'_>,
    ) -> weavon::Result<weavon::FetchResponse> {
        weavon::Host::fetch_with_idle(
            self,
            request,
            Some(weavon::FetchRequest::DEFAULT_IDLE_TIMEOUT),
        )
    }

    fn fetch_with_idle(
        &mut self,
        request: &weavon::FetchRequest<'_>,
        idle_timeout: Option<std::time::Duration>,
    ) -> weavon::Result<weavon::FetchResponse> {
        if self.permitted_urls.contains(request.url) {
            weavon::Host::fetch_with_idle(&mut self.inner, request, idle_timeout)
        } else {
            Err(Error::Http {
                url: request.url.into_text(),
                message: cold!("network access is not available in sandbox mode").into_text(),
            })
        }
    }

    /// Shows warnings and info messages on standard error, as without `--sandbox`.
    fn show_log_message(&mut self, message: &LogMessage) {
        weavon::Host::show_log_message(&mut weavon::NativeHost, message);
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        weavon::Host::show_process_stderr(&mut weavon::NativeHost, bytes);
    }

    fn write_standard_stream(&mut self, stream: weavon::StandardStream, bytes: &[u8]) {
        weavon::Host::write_standard_stream(&mut weavon::NativeHost, stream, bytes);
    }

    fn processor_time(&mut self) -> std::io::Result<std::time::Duration> {
        weavon::Host::processor_time(&mut weavon::NativeHost)
    }

    /// Gives the time of `SOURCE_DATE_EPOCH`, else the time of the system.
    fn current_time(&mut self) -> weavon::Timestamp {
        let fixed = std::env::var("SOURCE_DATE_EPOCH")
            .ok()
            .and_then(|value| value.trim().parse().ok());
        match fixed {
            Some(unix_seconds) => weavon::Timestamp {
                unix_seconds,
                ..weavon::Timestamp::default()
            },
            None => weavon::Host::current_time(&mut weavon::NativeHost),
        }
    }

    /// Gives the filter search and the filter runner their variables, as
    /// without `--sandbox`: Pandoc runs filters outside the sandbox. The
    /// readers and writers see no environment (oracle: `SOURCE_DATE_EPOCH`
    /// gives no `pdf-trailer-id`).
    fn environment_variable(&mut self, name: &str) -> Option<weavon::Text> {
        if self.allow_external_filters && crate::filter::ENVIRONMENT_VARIABLES.contains(&name)
            || self.has_wasm_filter && name == "PATH"
        {
            weavon::Host::environment_variable(&mut self.filter_host, name)
        } else {
            None
        }
    }

    /// Gives the working directory to the variable `curdir`: Pandoc fills it
    /// also with `--sandbox`.
    fn working_directory(&mut self) -> std::io::Result<weavon::Text> {
        weavon::Host::working_directory(&mut weavon::NativeHost)
    }

    /// Sets a variable of the environment of a filter.
    fn set_environment_variable(&mut self, name: &str, value: Option<&str>) -> std::io::Result<()> {
        if !self.allow_external_filters {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                cold!("environment changes are not permitted in sandbox mode"),
            ));
        }
        weavon::Host::set_environment_variable(&mut self.filter_host, name, value)
    }

    /// Runs a filter: Pandoc runs filters also with `--sandbox`.
    fn run_process(
        &mut self,
        program: &str,
        arguments: &[weavon::Text],
        input: &[u8],
    ) -> std::io::Result<weavon::ProcessOutput> {
        self.check_external_filters()?;
        weavon::Host::run_process(&mut self.filter_host, program, arguments, input)
    }

    /// Runs a filter with a working directory, an environment, or output
    /// limits, under the same rule as `run_process`.
    fn run_process_with(
        &mut self,
        request: &weavon::ProcessRequest<'_>,
    ) -> std::io::Result<weavon::ProcessOutput> {
        self.check_external_filters()?;
        weavon::Host::run_process_with(&mut self.filter_host, request)
    }

    /// Runs a filter with a deadline and cancellation token, under the same
    /// rule as `run_process`.
    fn run_process_until(
        &mut self,
        request: &weavon::ProcessRequest<'_>,
        deadline: Option<std::time::Instant>,
        cancel: Option<&weavon::CancelToken>,
    ) -> std::io::Result<weavon::ProcessOutput> {
        self.check_external_filters()?;
        weavon::Host::run_process_until(&mut self.filter_host, request, deadline, cancel)
    }
}

impl SandboxHost {
    #[inline(never)]
    fn check_external_filters(&self) -> std::io::Result<()> {
        if self.allow_external_filters {
            Ok(())
        } else {
            Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                cold!("external processes are not permitted in sandbox mode"),
            ))
        }
    }
}

pub(super) fn sandbox_media_write_root(
    root_dir: &str,
    current_folder_only: bool,
) -> std::io::Result<String> {
    let root = Path::new(root_dir);
    let cwd = std::env::current_dir()?.canonicalize()?;
    if root.is_relative() || current_folder_only || ancestor_in_dir(root, &cwd) {
        return Ok(".".to_owned());
    }
    verify_absolute_media_root(root)
}

fn ancestor_in_dir(root: &Path, cwd: &Path) -> bool {
    root.ancestors().any(|ancestor| {
        ancestor
            .canonicalize()
            .is_ok_and(|real| real.starts_with(cwd))
    })
}

fn verify_absolute_media_root(root: &Path) -> std::io::Result<String> {
    let denied = || {
        std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            say!(
                "{}: media extraction path is not permitted in sandbox",
                display: root.display()
            ),
        )
    };
    let mut current = std::path::PathBuf::new();
    let mut existing = None;
    let mut after_root = false;
    for component in root.components() {
        match component {
            Component::Prefix(prefix) => {
                current.push(prefix.as_os_str());
                existing = Some(current.clone());
            }
            Component::RootDir => {
                current.push(component.as_os_str());
                existing = Some(current.clone());
                after_root = true;
            }
            Component::CurDir => {}
            Component::ParentDir => return Err(denied()),
            Component::Normal(segment) => {
                current.push(segment);
                let first_after_root = after_root;
                after_root = false;
                match std::fs::symlink_metadata(&current) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        if first_after_root && is_macos_system_alias(&current) {
                            existing = Some(current.clone());
                        } else {
                            return Err(denied());
                        }
                    }
                    Ok(meta) if meta.is_dir() => {
                        existing = Some(current.clone());
                    }
                    Ok(_) => return Err(denied()),
                    Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                    Err(err) => return Err(err),
                }
            }
        }
    }
    existing
        .and_then(|path| path.to_str().map(str::to_owned))
        .ok_or_else(denied)
}

#[cfg(target_os = "macos")]
fn is_macos_system_alias(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
        return false;
    };
    matches!(name, "tmp" | "var" | "etc")
        && std::fs::read_link(path).is_ok_and(|target| target == Path::new("private").join(name))
}

#[cfg(not(target_os = "macos"))]
fn is_macos_system_alias(_path: &Path) -> bool {
    false
}

/// Reads `path` strictly as a regular non-symlink file (`O_NOFOLLOW | O_NONBLOCK`
/// on Unix), bounded by `max_bytes` when given.
fn read_regular_file_nofollow(path: &str, max_bytes: Option<usize>) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;

    #[cfg(unix)]
    let mut file = {
        use nix::fcntl::OFlag;
        use std::os::unix::fs::OpenOptionsExt as _;

        let open_nb = || {
            std::fs::OpenOptions::new()
                .read(true)
                .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC).bits())
                .open(path)
        };
        #[cfg(target_os = "macos")]
        let opened = {
            let mut opened = open_nb();
            if matches!(&opened, Err(err) if err.raw_os_error() == Some(93)) {
                // Keep O_NONBLOCK on retry so a FIFO swapped in before open can never block.
                for _ in 0..2 {
                    opened = open_nb();
                    if !matches!(&opened, Err(err) if err.raw_os_error() == Some(93)) {
                        break;
                    }
                }
            }
            opened
        };
        #[cfg(not(target_os = "macos"))]
        let opened = open_nb();
        match opened {
            Ok(file) => file,
            Err(err) if err.raw_os_error() == Some(nix::errno::Errno::ELOOP as i32) => {
                return Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    say!("{}: symbolic links are not permitted", path),
                ));
            }
            Err(err) => return Err(err),
        }
    };

    #[cfg(not(unix))]
    let mut file = {
        let lmeta = std::fs::symlink_metadata(path)?;
        if lmeta.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                say!("{}: symbolic links are not permitted", path),
            ));
        }
        if lmeta.is_dir() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::IsADirectory,
                say!("{}: is a directory", path),
            ));
        }
        if !lmeta.file_type().is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                say!("{}: not a regular file", path),
            ));
        }
        std::fs::File::open(path)?
    };

    let meta = file.metadata()?;
    if meta.is_dir() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::IsADirectory,
            say!("{}: is a directory", path),
        ));
    }
    if !meta.is_file() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::PermissionDenied,
            say!("{}: not a regular file", path),
        ));
    }
    let mut bytes = Vec::new();
    match max_bytes {
        Some(max) => {
            if meta.len() > max as u64 {
                let mut msg = say!("{}: file is larger than ", path);
                weavon_data::push_usize(&mut msg, max);
                msg.push_str(" bytes");
                return Err(std::io::Error::new(std::io::ErrorKind::FileTooLarge, msg));
            }
            let limit = u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1);
            crate::read_at_most(&mut file, limit, &mut bytes)?;
            if bytes.len() > max {
                let mut msg = say!("{}: file is larger than ", path);
                weavon_data::push_usize(&mut msg, max);
                msg.push_str(" bytes");
                return Err(std::io::Error::new(std::io::ErrorKind::FileTooLarge, msg));
            }
        }
        None => {
            file.read_to_end(&mut bytes)?;
        }
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::{SandboxHost, read_regular_file_nofollow};
    use crate::settings::Settings;

    #[test]
    fn an_open_input_streams_from_the_file_and_only_a_named_regular_file_opens() {
        let base = std::env::temp_dir().join(format!("weavon-sandbox-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();
        let text = |name: &str| base.join(name).to_str().unwrap().to_owned();
        let (named, other, link, folder) = (text("a"), text("b"), text("link"), text("folder"));
        std::fs::write(&named, b"old bytes").unwrap();
        std::fs::write(&other, b"other").unwrap();
        std::fs::create_dir(&folder).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(&named, &link).unwrap();
        let inputs = [named.clone(), link.clone(), folder.clone()];
        let mut host = SandboxHost::new(&Settings::default(), &inputs, "");
        let mut open = |path: &str, limit| weavon::Host::open_regular_file(&mut host, path, limit);

        let source = open(&named, 9).unwrap();
        std::fs::write(&named, b"new bytes").unwrap();
        let mut bytes = [0; 9];
        source.read_exact_at(0, &mut bytes).unwrap();
        assert_eq!(&bytes, b"new bytes");

        let kind = |opened: std::io::Result<_>| opened.map(drop).unwrap_err().kind();
        assert_eq!(kind(open(&named, 8)), std::io::ErrorKind::FileTooLarge);
        assert_eq!(kind(open(&other, 9)), std::io::ErrorKind::NotFound);
        assert!(open(&link, 9).is_err());
        assert!(open(&folder, 9).is_err());
        std::fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn a_host_of_the_current_folder_reads_no_input_outside_it() {
        let inputs = ["Cargo.toml", "../weavon/Cargo.toml"].map(str::to_owned);
        let mut settings = Settings::default();
        for current_folder_only in [false, true] {
            settings.native.current_folder_only = current_folder_only;
            let mut host = SandboxHost::new(&settings, &inputs, "");
            for path in &inputs {
                let reads = [
                    weavon::Host::read_file(&mut host, path).is_ok(),
                    weavon::Host::read_regular_file(&mut host, path, None).is_ok(),
                    weavon::Host::open_regular_file(&mut host, path, u64::MAX).is_ok(),
                    weavon::Host::file_exists(&mut host, path),
                    weavon::Host::path_kind(&mut host, path, true).is_ok(),
                ];
                let readable = !current_folder_only || path == "Cargo.toml";
                assert_eq!(reads, [readable; 5], "{path}");
            }
        }
    }

    #[test]
    fn read_regular_file_nofollow_blocks_dir_symlink_and_fifo() {
        let base =
            std::env::temp_dir().join(format!("weavon-resources-nofollow-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&base).unwrap();

        let file = base.join("ok.txt");
        std::fs::write(&file, b"hello").unwrap();
        let data = read_regular_file_nofollow(file.to_str().unwrap(), Some(16)).unwrap();
        assert_eq!(data, b"hello");

        let too_big = read_regular_file_nofollow(file.to_str().unwrap(), Some(3));
        assert!(too_big.is_err());

        let dir_err = read_regular_file_nofollow(base.to_str().unwrap(), Some(16));
        assert!(dir_err.is_err());

        #[cfg(unix)]
        {
            let link = base.join("link.txt");
            std::os::unix::fs::symlink(&file, &link).unwrap();
            let sym_err = read_regular_file_nofollow(link.to_str().unwrap(), Some(16)).unwrap_err();
            assert_eq!(sym_err.kind(), std::io::ErrorKind::PermissionDenied);

            let fifo = base.join("pipe.txt");
            nix::unistd::mkfifo(
                &fifo,
                nix::sys::stat::Mode::S_IRUSR | nix::sys::stat::Mode::S_IWUSR,
            )
            .unwrap();
            let fifo_err =
                read_regular_file_nofollow(fifo.to_str().unwrap(), Some(16)).unwrap_err();
            assert_eq!(fifo_err.kind(), std::io::ErrorKind::PermissionDenied);
        }

        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn native_sandbox_host_refuses_external_filter_processes() {
        let mut settings = Settings::default();
        settings.native.mode = weavon::CompatMode::Native;
        settings.sandbox = true;
        settings
            .filters
            .push(crate::settings::Filter::Json("./evil.sh".to_owned()));
        let mut host = SandboxHost::new(&settings, &[], "");
        assert!(!host.is_permitted("./evil.sh"));
        let err = weavon::Host::run_process(&mut host, "/bin/sh", &[], b"").unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::PermissionDenied);
        let req = weavon::ProcessRequest {
            program: "/bin/sh",
            arguments: &[],
            input: b"",
            working_directory: None,
            environment: &[],
            max_stdout_bytes: None,
            max_stderr_bytes: None,
        };
        assert_eq!(
            weavon::Host::run_process_with(&mut host, &req)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::PermissionDenied
        );
        assert_eq!(
            weavon::Host::run_process_until(&mut host, &req, None, None)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::PermissionDenied
        );
    }
}
