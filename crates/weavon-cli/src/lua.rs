//! Lua scripts: filters (`--lua-filter`, `-L` and a Lua item of
//! `filters:`), custom readers (`-f FILE.lua`), custom writers
//! (`-t FILE.lua`) and the interpreter (`pandoc lua`).
//!
//! A script file is found and read with the file system of the process,
//! also under `--sandbox`, because Pandoc runs Lua scripts outside the
//! sandbox (ADR 11).

use weavon::ast::Pandoc;
use weavon::{Context, Output, ReaderOptions, Result, WriterOptions};
#[cfg(feature = "lua")]
use weavon::{Host, LogMessage, NativeHost};

use crate::settings::Settings;

#[cfg(feature = "lua")]
fn find(
    kind: weavon::config::ScriptKind,
    path: &str,
    data_dir: &str,
    extra_data_dirs: &[weavon::Text],
) -> String {
    let extra: Vec<String> = extra_data_dirs
        .iter()
        .map(|dir| dir.as_str().to_owned())
        .collect();
    crate::filter::locate_script(kind, path, data_dir, &extra, &mut NativeHost)
        .unwrap_or_else(|| path.to_owned())
}

/// The request headers that a filter sees: the first value of each header
/// name of the command line, then the default `User-Agent` when the command
/// line has no header of that exact name. Names are compared with their case.
#[cfg(feature = "lua")]
fn request_headers(settings: &Settings) -> Vec<(weavon::ast::Text, weavon::ast::Text)> {
    let mut seen = std::collections::HashSet::new();
    let mut headers: Vec<(weavon::ast::Text, weavon::ast::Text)> = settings
        .request_headers
        .iter()
        .filter(|(name, _)| seen.insert(name.as_str()))
        .map(|(name, value)| (name.as_str().into(), value.as_str().into()))
        .collect();
    if !seen.contains("User-Agent") {
        headers.push((
            "User-Agent".into(),
            weavon_data::concat2("pandoc/", weavon::PANDOC_VERSION).into(),
        ));
    }
    headers
}

/// The options of the conversion that a Lua filter sees as
/// `PANDOC_READER_OPTIONS` and `PANDOC_WRITER_OPTIONS`.
#[derive(Clone, Copy)]
#[cfg_attr(
    not(feature = "lua"),
    expect(dead_code, reason = "without Lua no script reads the options")
)]
pub struct Options<'a> {
    /// The options of the reader.
    pub reader: &'a ReaderOptions,
    /// The options of the writer, with the template and the variables.
    pub writer: &'a WriterOptions,
}

/// The environment of a Lua script: the state of the conversion as the
/// globals `PANDOC_STATE`, `PANDOC_READER_OPTIONS` and
/// `PANDOC_WRITER_OPTIONS` show it, and the registry of formats for
/// `pandoc.read` and `pandoc.write`.
#[cfg(feature = "lua")]
fn environment(
    format: &str,
    settings: &Settings,
    data_dir: &str,
    options: Options<'_>,
    context: &Context,
) -> weavon_lua::FilterEnvironment {
    let mut environment = weavon_lua::FilterEnvironment::new(format);
    environment.readers = weavon::formats::reader;
    environment.writers = weavon::formats::writer;
    environment.citeproc = Some(|context, doc, environment| {
        crate::convert::run_lua_citeproc(context, doc, environment)
    });
    environment.references = Some(|context, doc, environment| {
        crate::convert::with_lua_citation_hooks(context, environment, |context, mut hooks| {
            weavon_citeproc::filter::collect_references(context, doc, &mut hooks)
        })
    });
    environment.json_filter = Some(|context, doc, path, args, environment| {
        let data_dir = context.state.user_data_dir.clone().unwrap_or_default();
        let saved = (environment.sandbox && environment.mode == weavon_lua::Mode::Full)
            .then(|| context.replace_host(Box::new(NativeHost)));
        let result = crate::filter::run(
            path,
            doc,
            args,
            &data_dir,
            &environment.reader_options,
            crate::filter::current_lua_api_version(),
            None,
            context,
        );
        if let Some(host) = saved {
            context.replace_host(host);
        }
        result
    });
    environment.sandbox = settings.sandbox;
    let native_sandbox = settings.native.mode.is_native() && settings.sandbox;
    if native_sandbox {
        environment.mode = weavon_lua::Mode::Sandboxed;
        environment.limits = weavon_lua::RuntimeLimits::for_mode(weavon_lua::Mode::Sandboxed);
    }
    // Standard input is the input file `-`.
    environment.input_files = if context.state.input_files.is_empty() {
        vec!["-".into()]
    } else if native_sandbox {
        context
            .state
            .input_files
            .iter()
            .map(|path| sandbox_basename(path).into())
            .collect()
    } else {
        context.state.input_files.clone()
    };
    environment.output_file = settings.output_file.as_deref().map(|path| {
        if native_sandbox {
            sandbox_basename(path).into()
        } else {
            path.into()
        }
    });
    environment.resource_path = if native_sandbox {
        vec![".".into()]
    } else {
        settings
            .resource_path
            .iter()
            .map(|s| s.as_str().into())
            .collect()
    };
    // A user data folder that the command line does not name counts only
    // when it exists. Native `--sandbox` never probes or exposes host data dirs.
    environment.user_data_dir = if native_sandbox {
        None
    } else {
        settings.data_dir.as_deref().map(Into::into).or_else(|| {
            matches!(
                NativeHost.path_kind(data_dir, true),
                Ok(weavon::PathKind::Directory)
            )
            .then(|| data_dir.into())
        })
    };
    environment.request_headers = request_headers(settings);
    environment.trace = settings.trace;
    environment.verbosity = settings.verbosity.label().into();
    environment.reader_options = options.reader.clone();
    environment.writer_options = options.writer.clone();
    if native_sandbox {
        if let Some(ref_doc) = environment.writer_options.reference_doc.take() {
            environment.writer_options.reference_doc = Some(sandbox_basename(&ref_doc).into());
        }
        if !settings.variables.iter().any(|(k, _)| k == "curdir") {
            environment.writer_options.variables.0.remove("curdir");
        }
        if !settings.variables.iter().any(|(k, _)| k == "outputfile") {
            let out_name = environment.output_file.as_deref().unwrap_or("-");
            environment
                .writer_options
                .variables
                .insert("outputfile", weavon_templates::Val::text(out_name));
        }
        if !settings.variables.iter().any(|(k, _)| k == "sourcefile") {
            let sources = environment
                .input_files
                .iter()
                .map(|name| weavon_templates::Val::text(name.as_str()))
                .collect();
            environment
                .writer_options
                .variables
                .insert("sourcefile", weavon_templates::Val::List(sources));
        }
    }
    environment
}

#[cfg(feature = "lua")]
fn sandbox_basename(path: &str) -> &str {
    if path.is_empty() || path == "-" {
        return path;
    }
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

/// Host used for Lua scripts in native `--sandbox` mode: exposes no host
/// environment variables, no host working directory, no processes, and only
/// regular files explicitly passed as document inputs (by sanitized basename).
#[cfg(feature = "lua")]
struct LuaSandboxHost {
    inputs: std::collections::BTreeMap<String, String>,
}

#[cfg(feature = "lua")]
impl LuaSandboxHost {
    fn from_inputs(input_files: &[weavon::ast::Text]) -> Self {
        let mut inputs = std::collections::BTreeMap::new();
        for path in input_files {
            if path.is_empty() || path.as_str() == "-" {
                continue;
            }
            let name = sandbox_basename(path).to_owned();
            inputs.entry(name).or_insert_with(|| path.to_string());
        }
        Self { inputs }
    }

    fn resolve(&self, path: &str) -> std::io::Result<&str> {
        let trimmed = path.strip_prefix("./").unwrap_or(path);
        self.inputs
            .get(trimmed)
            .map(String::as_str)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))
    }
}

#[cfg(feature = "lua")]
impl weavon::Host for LuaSandboxHost {
    fn is_sandboxed(&self) -> bool {
        true
    }

    fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
        let real = self.resolve(path)?;
        weavon::Host::read_regular_file(&mut NativeHost, real, None)
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        let real = self.resolve(path)?;
        weavon::Host::read_regular_file(&mut NativeHost, real, Some(max_bytes))
    }

    fn read_regular_file(
        &mut self,
        path: &str,
        max_bytes: Option<usize>,
    ) -> std::io::Result<Vec<u8>> {
        let real = self.resolve(path)?;
        weavon::Host::read_regular_file(&mut NativeHost, real, max_bytes)
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.resolve(path)
            .is_ok_and(|real| std::path::Path::new(real).is_file())
    }

    fn path_kind(&mut self, path: &str, follow_links: bool) -> std::io::Result<weavon::PathKind> {
        let real = self.resolve(path)?;
        weavon::Host::path_kind(&mut NativeHost, real, follow_links)
    }

    fn show_log_message(&mut self, message: &LogMessage) {
        weavon::Host::show_log_message(&mut NativeHost, message);
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        weavon::Host::show_process_stderr(&mut NativeHost, bytes);
    }

    fn environment_variable(&mut self, _name: &str) -> Option<weavon::ast::Text> {
        None
    }

    fn working_directory(&mut self) -> std::io::Result<weavon::ast::Text> {
        Err(std::io::Error::from(std::io::ErrorKind::PermissionDenied))
    }

    fn current_time(&mut self) -> weavon::Timestamp {
        weavon::Timestamp::default()
    }
}

/// Default wall-clock limit applied to each Lua script invocation in native
/// `--sandbox` mode when the caller did not set an outer deadline.
#[cfg(feature = "lua")]
const SANDBOX_LUA_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);

#[cfg(feature = "lua")]
struct SandboxGuard<'a> {
    context: &'a mut Context,
    saved_host: Option<Box<dyn weavon::Host>>,
    applied_deadline: bool,
}

#[cfg(feature = "lua")]
impl Drop for SandboxGuard<'_> {
    fn drop(&mut self) {
        if let Some(host) = self.saved_host.take() {
            let _ = self.context.replace_host(host);
        }
        if self.applied_deadline {
            self.context.set_deadline(None);
        }
    }
}

#[cfg(feature = "lua")]
fn with_sandbox_deadline<T>(
    sandboxed: bool,
    context: &mut Context,
    body: impl FnOnce(&mut Context) -> T,
) -> T {
    if !sandboxed {
        return body(context);
    }
    let applied_deadline = context.deadline().is_none();
    if applied_deadline {
        context.set_deadline(Some(std::time::Instant::now() + SANDBOX_LUA_TIMEOUT));
    }
    let sandbox_host = LuaSandboxHost::from_inputs(&context.state.input_files);
    let saved_host = Some(context.replace_host(Box::new(sandbox_host)));
    let guard = SandboxGuard {
        context,
        saved_host,
        applied_deadline,
    };
    body(guard.context)
}

/// Runs the Lua filter `path` on the document. `format` is the output
/// format without extensions, the value of `FORMAT`.
#[cfg(feature = "lua")]
pub fn run(
    path: &str,
    doc: &mut Pandoc,
    format: &str,
    settings: &Settings,
    data_dir: &str,
    options: Options<'_>,
    context: &mut Context,
) -> Result<()> {
    let trusted = trusted_script(settings, path);
    let label = match &trusted {
        Some((script, _)) => script.file.clone(),
        None => find(
            weavon::config::ScriptKind::LuaFilter,
            path,
            data_dir,
            &context.state.data_dirs,
        ),
    };
    crate::filter::report_progress(context, LogMessage::RunningFilter(label.as_str().into()));
    let started = std::time::Instant::now();
    let mut environment = environment(format, settings, data_dir, options, context);
    let sandboxed = environment.mode == weavon_lua::Mode::Sandboxed;
    let _api = crate::filter::scope_lua_api_version(settings.native.effective_filter_api());
    if let Some((_, guard)) = &trusted {
        environment.loader_guard = Some(guard.clone());
    }
    with_sandbox_deadline(sandboxed, context, |context| match &trusted {
        Some((script, _)) => {
            let filter = weavon_lua::LuaFilter {
                path: &label,
                source: &script.bytes,
            };
            weavon_lua::apply_filter(doc, &filter, &environment, context)
        }
        None => weavon_lua::apply_filter_files(doc, &[label.as_str()], &environment, context),
    })?;
    let milliseconds = u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX);
    crate::filter::report_progress(
        context,
        LogMessage::FilterCompleted(label.into(), milliseconds),
    );
    Ok(())
}

#[cfg(feature = "lua")]
fn trusted_script(
    settings: &Settings,
    path: &str,
) -> Option<(crate::native::trust::LuaScript, weavon_lua::LoaderGuard)> {
    let trusted = settings.native.trusted.as_ref()?;
    let script = trusted.lua_script(path)?.clone();
    let rule = trusted.guard().clone();
    let check = move |path: &str, kind: weavon_lua::LoadKind| {
        use crate::native::trust::GuardDecision;
        use weavon_lua::{LoadDecision, LoadKind};
        match kind {
            LoadKind::Native if rule.guards(path, &mut NativeHost) => {
                LoadDecision::Refuse(String::new())
            }
            LoadKind::Native => LoadDecision::Outside,
            LoadKind::Lua => match rule.load(path, &mut NativeHost) {
                GuardDecision::Outside => LoadDecision::Outside,
                GuardDecision::Load(bytes) => LoadDecision::Load(bytes),
                GuardDecision::Refuse(message) => LoadDecision::Refuse(message),
            },
        }
    };
    let guard =
        weavon_lua::LoaderGuard::new(trusted.guard().identity(), std::sync::Arc::new(check));
    Some((script, guard))
}

/// The largest script file that the program reads: the input limit of the
/// conversion.
#[cfg(feature = "lua")]
fn max_script_bytes(context: &Context) -> usize {
    usize::try_from(context.limits.max_input_size).unwrap_or(usize::MAX)
}

/// A custom reader or writer script (`-f FILE.lua`, `-t FILE.lua`) with
/// its Lua state: the program uses one state for all calls, as Pandoc does.
#[cfg(feature = "lua")]
pub struct CustomScript {
    script: Box<weavon_lua::CustomScript>,
    filter_api: crate::native::FilterApiVersion,
    sandboxed: bool,
}

/// The kind of a custom reader or writer script.
#[cfg(feature = "lua")]
pub use weavon_lua::ScriptKind;

/// Loads the custom reader or writer script `path`: it runs the top-level
/// code one time.
#[cfg(feature = "lua")]
pub fn load_custom(
    path: &str,
    settings: &Settings,
    data_dir: &str,
    options: Options<'_>,
    context: &mut Context,
) -> Result<CustomScript> {
    let trusted = trusted_script(settings, path);
    let (file, source) = match &trusted {
        Some((script, _)) => (script.file.clone(), script.bytes.to_vec()),
        None => {
            let file = find(
                weavon::config::ScriptKind::Custom,
                path,
                data_dir,
                &context.state.data_dirs,
            );
            let source = weavon_lua::read_script(&file, max_script_bytes(context))?;
            (file, source)
        }
    };
    let script = weavon_lua::LuaFilter {
        path: &file,
        source: &source,
    };
    let mut environment = environment("", settings, data_dir, options, context);
    environment.loader_guard = trusted.map(|(_, guard)| guard);
    let sandboxed = environment.mode == weavon_lua::Mode::Sandboxed;
    let filter_api = settings.native.effective_filter_api();
    let _api = crate::filter::scope_lua_api_version(filter_api);
    with_sandbox_deadline(sandboxed, context, |context| {
        weavon_lua::CustomScript::load(&script, environment, context)
    })
    .map(|script| CustomScript {
        script: Box::new(script),
        filter_api,
        sandboxed,
    })
}

#[cfg(feature = "lua")]
impl CustomScript {
    /// The kind of the reader; an error when the script has no reader.
    pub fn reader_kind(&self) -> Result<ScriptKind> {
        self.script.reader_kind()
    }

    /// The kind of the writer; an error when the script has no writer.
    pub fn writer_kind(&self) -> Result<ScriptKind> {
        self.script.writer_kind()
    }

    /// The names that `opts.extensions` shows and the known extensions,
    /// for the extension changes of the format.
    pub fn extensions(
        &self,
        spec: &weavon::FormatSpec,
    ) -> Result<(Vec<weavon::ast::Text>, weavon::Extensions)> {
        self.script.extensions(&spec.changes, &spec.name)
    }

    /// The text of the global `Template`, or `None` without it.
    pub fn template(&mut self, context: &mut Context) -> Result<Option<String>> {
        let _api = crate::filter::scope_lua_api_version(self.filter_api);
        let sandboxed = self.sandboxed;
        with_sandbox_deadline(sandboxed, context, |context| {
            Ok(self
                .script
                .template(context)?
                .map(weavon::ast::Text::into_string))
        })
    }

    /// Reads text sources with `Reader`.
    pub fn read_text(
        &mut self,
        sources: &weavon::Sources,
        options: &ReaderOptions,
        extensions: &[weavon::ast::Text],
        context: &mut Context,
    ) -> Result<Pandoc> {
        let _api = crate::filter::scope_lua_api_version(self.filter_api);
        let sandboxed = self.sandboxed;
        with_sandbox_deadline(sandboxed, context, |context| {
            self.script.read_text(sources, options, extensions, context)
        })
    }

    /// Reads the bytes of one input with `ByteStringReader`.
    pub fn read_binary(
        &mut self,
        bytes: &[u8],
        options: &ReaderOptions,
        extensions: &[weavon::ast::Text],
        context: &mut Context,
    ) -> Result<Pandoc> {
        let _api = crate::filter::scope_lua_api_version(self.filter_api);
        let sandboxed = self.sandboxed;
        with_sandbox_deadline(sandboxed, context, |context| {
            self.script.read_binary(bytes, options, extensions, context)
        })
    }

    /// Writes the document with `Writer` or `ByteStringWriter`.
    pub fn write(
        &mut self,
        kind: ScriptKind,
        doc: &Pandoc,
        options: &WriterOptions,
        extensions: &[weavon::ast::Text],
        context: &mut Context,
    ) -> Result<Output> {
        let _api = crate::filter::scope_lua_api_version(self.filter_api);
        let sandboxed = self.sandboxed;
        with_sandbox_deadline(sandboxed, context, |context| {
            self.script.write(kind, doc, options, extensions, context)
        })
    }
}

/// Runs the Lua interpreter as `pandoc lua [OPTIONS] [SCRIPT ARGS]` does.
/// `program` is `pandoc lua`, or `pandoc-lua` for a program of that name.
#[cfg(feature = "lua")]
pub fn interpreter(program: &str, args: &[String]) -> Result<()> {
    use std::io::IsTerminal as _;

    let request = weavon_lua::parse_interpreter_args(program, args)?;
    let mut context = Context::native();
    context.limits.max_nesting_depth = crate::CLI_MAX_NESTING_DEPTH;
    let max_bytes = max_script_bytes(&context);
    let stdin_is_terminal = std::io::stdin().is_terminal();
    let script_buf: Option<(String, Vec<u8>)> = if request.reads_stdin_as_script(stdin_is_terminal)
    {
        let mut bytes = Vec::new();
        let limit = u64::try_from(max_bytes)
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        std::io::Read::read_to_end(
            &mut std::io::Read::take(std::io::stdin(), limit),
            &mut bytes,
        )
        .map_err(|error| crate::io_err_fmt(format_args!("<stdin>: {error}")))?;
        if bytes.len() > max_bytes {
            return Err(weavon::Error::Lua(
                format!("cannot read stdin: the file is larger than {max_bytes} bytes").into(),
            ));
        }
        Some(("stdin".to_owned(), bytes))
    } else if let Some(path) = request.script.as_deref() {
        Some((path.to_owned(), weavon_lua::read_script(path, max_bytes)?))
    } else {
        None
    };
    let script = script_buf
        .as_ref()
        .map(|(name, source)| weavon_lua::LuaFilter { path: name, source });
    let settings = Settings::default();
    let data_dir = crate::default_user_data_dir();
    context.state.user_data_dir = Some(data_dir.as_str().into());
    context.state.data_dirs = crate::pandoc_data_dirs()
        .into_iter()
        .map(Into::into)
        .collect();
    let reader = ReaderOptions::default();
    let writer = WriterOptions::default();
    let options = Options {
        reader: &reader,
        writer: &writer,
    };
    let environment = environment("", &settings, &data_dir, options, &context);
    weavon_lua::run_interpreter(
        &request,
        script.as_ref(),
        &environment,
        &mut context,
        stdin_is_terminal,
    )
}

/// A program without the Cargo feature `lua` (for example a WebAssembly
/// build) gives the error of a Pandoc without Lua.
#[cfg(not(feature = "lua"))]
pub fn run(
    _path: &str,
    _doc: &mut Pandoc,
    _format: &str,
    _settings: &Settings,
    _data_dir: &str,
    _options: Options<'_>,
    _context: &mut Context,
) -> Result<()> {
    Err(weavon::Error::NoScriptingEngine)
}

/// Without Lua, a script has no kinds.
#[cfg(not(feature = "lua"))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[expect(dead_code, reason = "without Lua no script exists")]
pub enum ScriptKind {
    /// A text reader or writer.
    Text,
    /// A binary reader or writer.
    Binary,
}

#[cfg(feature = "lua")]
pub fn enable_thread_pool() -> weavon_lua::ThreadPoolGuard {
    weavon_lua::enable_thread_pool()
}

#[cfg(not(feature = "lua"))]
pub struct ThreadPoolGuard;

#[cfg(not(feature = "lua"))]
pub fn enable_thread_pool() -> ThreadPoolGuard {
    ThreadPoolGuard
}

/// Without Lua, no custom script can exist.
#[cfg(not(feature = "lua"))]
pub enum CustomScript {}

/// Without Lua, a custom reader or writer gives the error of a Pandoc
/// without Lua.
#[cfg(not(feature = "lua"))]
pub fn load_custom(
    _path: &str,
    _settings: &Settings,
    _data_dir: &str,
    _options: Options<'_>,
    _context: &mut Context,
) -> Result<CustomScript> {
    Err(weavon::Error::NoScriptingEngine)
}

#[cfg(not(feature = "lua"))]
impl CustomScript {
    /// No script exists without Lua.
    pub fn reader_kind(&self) -> Result<ScriptKind> {
        match *self {}
    }

    /// No script exists without Lua.
    pub fn writer_kind(&self) -> Result<ScriptKind> {
        match *self {}
    }

    /// No script exists without Lua.
    pub fn extensions(
        &self,
        _spec: &weavon::FormatSpec,
    ) -> Result<(Vec<weavon::ast::Text>, weavon::Extensions)> {
        match *self {}
    }

    /// No script exists without Lua.
    pub fn template(&mut self, _context: &mut Context) -> Result<Option<String>> {
        match *self {}
    }

    /// No script exists without Lua.
    pub fn read_text(
        &mut self,
        _sources: &weavon::Sources,
        _options: &ReaderOptions,
        _extensions: &[weavon::ast::Text],
        _context: &mut Context,
    ) -> Result<Pandoc> {
        match *self {}
    }

    /// No script exists without Lua.
    pub fn read_binary(
        &mut self,
        _bytes: &[u8],
        _options: &ReaderOptions,
        _extensions: &[weavon::ast::Text],
        _context: &mut Context,
    ) -> Result<Pandoc> {
        match *self {}
    }

    /// No script exists without Lua.
    pub fn write(
        &mut self,
        _kind: ScriptKind,
        _doc: &Pandoc,
        _options: &WriterOptions,
        _extensions: &[weavon::ast::Text],
        _context: &mut Context,
    ) -> Result<Output> {
        match *self {}
    }
}

/// Without Lua, `pandoc lua` gives the error of a Pandoc without Lua.
#[cfg(not(feature = "lua"))]
pub fn interpreter(_program: &str, _args: &[String]) -> Result<()> {
    Err(weavon::Error::NoScriptingEngine)
}

#[cfg(all(test, feature = "lua"))]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_user_agent_replaces_the_default() {
        let mut settings = Settings {
            request_headers: vec![("A".to_owned(), "b".to_owned())],
            ..Settings::default()
        };
        assert_eq!(
            request_headers(&settings),
            [
                ("A".into(), "b".into()),
                ("User-Agent".into(), "pandoc/3.14".into())
            ]
        );
        settings.request_headers = vec![("User-Agent".to_owned(), "me".to_owned())];
        assert_eq!(
            request_headers(&settings),
            [("User-Agent".into(), "me".into())]
        );
    }

    /// <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> for `--request-header` with `A:1 B:2 A:3 user-agent:x`:
    /// `A=1;B=2;user-agent=x;User-Agent=pandoc/3.14`.
    #[test]
    fn the_first_value_of_each_exact_name_stays() {
        let pairs = [("A", "1"), ("B", "2"), ("A", "3"), ("user-agent", "x")];
        let settings = Settings {
            request_headers: pairs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            ..Settings::default()
        };
        let text: Vec<String> = request_headers(&settings)
            .into_iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect();
        assert_eq!(
            text.join(";"),
            "A=1;B=2;user-agent=x;User-Agent=pandoc/3.14"
        );
    }
}
