use std::collections::{BTreeSet, HashSet};
use std::io;
use std::sync::{Arc, Mutex, PoisonError};

use weavon::ast::Text;
use weavon::{
    Accounts, CancelToken, EntryAccess, FetchRequest, FetchResponse, Host, LentHost, PathKind,
    PathTimes, ProcessOutput, ProcessRequest, StandardStream, Timestamp,
};

use super::*;

/// The dependency file of `--depfile` and the files that the run read.
/// Each clone of the settings shares one record of the reads.
#[derive(Debug, Clone)]
pub struct Depfile {
    /// The path of the dependency file.
    pub path: String,
    reads: Arc<Mutex<BTreeSet<String>>>,
}

impl PartialEq for Depfile {
    fn eq(&self, other: &Self) -> bool {
        self.path == other.path
    }
}

impl Eq for Depfile {}

impl Depfile {
    pub(crate) fn new(path: String) -> Self {
        Depfile {
            path,
            reads: Arc::default(),
        }
    }

    pub(crate) fn record(&self, path: &str) {
        let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
        if !reads.contains(path) {
            reads.insert(path.to_owned());
        }
    }

    pub(crate) fn layer(&self, lent: LentHost, caller_fonts: HashSet<String>) -> Box<dyn Host> {
        Box::new(RecordingHost {
            inner: lent,
            depfile: self.clone(),
            caller_fonts,
        })
    }
}

/// The Make rule of a run with `--depfile`. It holds the targets until
/// [`Rule::run`] adds the prerequisites.
pub(crate) struct Rule<'a> {
    depfile: &'a Depfile,
    text: String,
}

impl<'a> Rule<'a> {
    pub(crate) fn start(
        settings: &'a Settings,
        inputs: &[String],
        captured: bool,
    ) -> Result<Option<Self>> {
        let Some(depfile) = &settings.native.depfile else {
            return Ok(None);
        };
        if captured {
            return Err(crate::opt_err(
                "weavon: this command does not take --depfile.",
            ));
        }
        let targets = targets(settings);
        if targets.is_empty() {
            return Err(crate::opt_err(
                "weavon: --depfile needs an output file. Give the output with -o FILE.",
            ));
        }
        check_written_file("--depfile", &depfile.path, settings, inputs)?;
        let mut text = String::new();
        for target in targets {
            if !text.is_empty() {
                text.push(' ');
            }
            escape(target, cfg!(windows), &mut text)?;
        }
        text.push(':');
        Ok(Some(Rule { depfile, text }))
    }

    pub(crate) fn run<T>(
        &mut self,
        settings: &Settings,
        context: &mut Context,
        convert: impl FnOnce(&mut Context) -> Result<T>,
    ) -> Result<T> {
        let converted = context.with_host_layer(
            |lent| {
                let caller_fonts = resources::caller_font_files(settings);
                self.depfile.layer(lent, caller_fonts)
            },
            convert,
        )?;
        self.add_prerequisites(settings, context)?;
        Ok(converted)
    }

    fn add_prerequisites(&mut self, settings: &Settings, context: &mut Context) -> Result<()> {
        let reads = std::mem::take(
            &mut *self
                .depfile
                .reads
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        let font_index = weavon_pdf::embedded_font_index_cache(context);
        let diagrams = settings
            .native
            .diagram_cache
            .as_deref()
            .map(|dir| real_path(Path::new(dir)));
        let own = Path::new(&self.depfile.path);
        let targets = targets(settings);
        let cwd = real_path(Path::new("."));
        let written = |file: &Path| {
            same_file(file, own)
                || targets
                    .iter()
                    .any(|target| same_file(file, Path::new(target)))
        };
        let cached = |read: &str, real: &Path| {
            font_index.as_deref() == Some(read)
                || diagrams.as_ref().is_some_and(|dir| real.starts_with(dir))
        };
        let mut prerequisites = BTreeSet::new();
        for read in &reads {
            let file = Path::new(read);
            let real = real_path(file);
            if written(file) || cached(read, &real) {
                continue;
            }
            prerequisites.insert(match real.strip_prefix(&cwd) {
                Ok(relative) => relative.to_string_lossy().into_owned(),
                Err(_) => crate::strip_verbatim_prefix(&real),
            });
        }
        for prerequisite in &prerequisites {
            self.text.push(' ');
            escape(prerequisite, cfg!(windows), &mut self.text)?;
        }
        self.text.push('\n');
        Ok(())
    }

    pub(crate) fn write(&self) -> Result<()> {
        replace_atomically(&self.depfile.path, self.text.as_bytes())
    }
}

fn targets(settings: &Settings) -> Vec<&str> {
    let outputs = if settings.native.outputs.is_empty() {
        settings.output_file.as_slice()
    } else {
        &settings.native.outputs
    };
    outputs
        .iter()
        .map(String::as_str)
        .filter(|output| *output != "-")
        .collect()
}

/// Appends `path` to a rule as GNU Make reads it. A Make rule cannot hold
/// `;`, `=`, a line break or NUL, so they are errors. With `windows`, `\`
/// becomes `/` and the colon of a drive (`C:/`) stays as it is.
fn escape(path: &str, windows: bool, out: &mut String) -> Result<()> {
    if let Some(bad) = path
        .chars()
        .find(|c| matches!(c, ';' | '=' | '\r' | '\n' | '\0'))
    {
        return Err(unwritable(path, bad));
    }
    let path = if windows {
        std::borrow::Cow::Owned(path.replace('\\', "/"))
    } else {
        std::borrow::Cow::Borrowed(path)
    };
    let drive = windows
        && path.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
        && path[1..].starts_with(":/");
    // Make reads a run of backslashes in pairs before an escaped character
    // and at the end of a name, so such a run is written two times. GNU Make
    // 3.81 reads a run at the end of a line as it is.
    let mut backslashes = 0;
    for (index, c) in path.char_indices() {
        if c == '\\' {
            backslashes += 1;
            continue;
        }
        let quoted = matches!(c, ' ' | '\t' | '#') || c == ':' && !(drive && index == 1);
        let run = if quoted { 2 * backslashes } else { backslashes };
        out.extend(std::iter::repeat_n('\\', run));
        backslashes = 0;
        match c {
            '$' => out.push_str("$$"),
            c if quoted => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
    out.extend(std::iter::repeat_n('\\', 2 * backslashes));
    Ok(())
}

#[cold]
#[inline(never)]
fn unwritable(path: &str, bad: char) -> Error {
    Error::Option(
        format!("weavon: --depfile cannot hold the path {path:?}, because a Make rule cannot hold the character {bad:?}.")
            .into(),
    )
}

pub(crate) struct RecordingHost<H> {
    inner: H,
    depfile: Depfile,
    caller_fonts: HashSet<String>,
}

macro_rules! recorded {
    ($(fn $name:ident(&mut self, path: &str $(, $arg:ident: $ty:ty)*) -> $ret:ty;)*) => {
        $(fn $name(&mut self, path: &str $(, $arg: $ty)*) -> $ret {
            let result = self.inner.$name(path $(, $arg)*);
            if result.is_ok() {
                self.depfile.record(path);
            }
            result
        })*
    };
}

macro_rules! forwarded {
    ($(fn $name:ident(&mut self $(, $arg:ident: $ty:ty)*) -> $ret:ty;)*) => {
        $(fn $name(&mut self $(, $arg: $ty)*) -> $ret {
            self.inner.$name($($arg),*)
        })*
    };
}

impl<H: Host> Host for RecordingHost<H> {
    fn is_sandboxed(&self) -> bool {
        self.inner.is_sandboxed()
    }

    fn supports_single_hop_fetch(&self) -> bool {
        self.inner.supports_single_hop_fetch()
    }

    fn show_log_message(&mut self, message: &weavon::LogMessage) {
        self.inner.show_log_message(message);
    }

    fn show_process_stderr(&mut self, bytes: &[u8]) {
        self.inner.show_process_stderr(bytes);
    }

    fn write_standard_stream(&mut self, stream: StandardStream, bytes: &[u8]) {
        self.inner.write_standard_stream(stream, bytes);
    }

    fn read_font(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>> {
        let result = self.inner.read_font(path, max_bytes);
        if result.is_ok() && self.caller_fonts.contains(path) {
            self.depfile.record(path);
        }
        result
    }

    recorded! {
        fn read_file(&mut self, path: &str) -> io::Result<Vec<u8>>;
        fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> io::Result<Vec<u8>>;
        fn read_regular_file(&mut self, path: &str, max_bytes: Option<usize>) -> io::Result<Vec<u8>>;
    }

    forwarded! {
        fn file_exists(&mut self, path: &str) -> bool;
        fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()>;
        fn write_media_file(&mut self, root_dir: &str, rel_path: &str, contents: &[u8]) -> io::Result<()>;
        fn fetch_url(&mut self, url: &str, headers: &[(Text, Text)]) -> Result<(Vec<u8>, Option<Text>)>;
        fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<FetchResponse>;
        fn fetch_with_idle(&mut self, request: &FetchRequest<'_>, idle_timeout: Option<std::time::Duration>) -> Result<FetchResponse>;
        fn current_time(&mut self) -> Timestamp;
        fn random_bytes(&mut self, count: usize) -> Vec<u8>;
        fn environment_variable(&mut self, name: &str) -> Option<Text>;
        fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>>;
        fn create_directory(&mut self, path: &str, parents: bool) -> io::Result<()>;
        fn remove_file(&mut self, path: &str) -> io::Result<()>;
        fn remove_directory(&mut self, path: &str, recursive: bool) -> io::Result<()>;
        fn rename(&mut self, from: &str, to: &str) -> io::Result<()>;
        fn copy_file(&mut self, from: &str, to: &str) -> io::Result<()>;
        fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind>;
        fn is_regular_file(&mut self, path: &str) -> io::Result<bool>;
        fn path_times(&mut self, path: &str) -> io::Result<PathTimes>;
        fn canonical_path(&mut self, path: &str) -> io::Result<Text>;
        fn read_link(&mut self, path: &str) -> io::Result<Text>;
        fn entry_access(&mut self, paths: &[&str]) -> io::Result<Vec<EntryAccess>>;
        fn accounts(&mut self) -> io::Result<Accounts>;
        fn user_id(&mut self) -> io::Result<u32>;
        fn working_directory(&mut self) -> io::Result<Text>;
        fn set_working_directory(&mut self, path: &str) -> io::Result<()>;
        fn environment(&mut self) -> io::Result<Vec<(Text, Text)>>;
        fn set_environment_variable(&mut self, name: &str, value: Option<&str>) -> io::Result<()>;
        fn run_process(&mut self, program: &str, arguments: &[Text], input: &[u8]) -> io::Result<ProcessOutput>;
        fn run_process_with(&mut self, request: &ProcessRequest<'_>) -> io::Result<ProcessOutput>;
        fn run_process_until(&mut self, request: &ProcessRequest<'_>, deadline: Option<std::time::Instant>, cancel: Option<&CancelToken>) -> io::Result<ProcessOutput>;
        fn run_process_with_idle(&mut self, request: &ProcessRequest<'_>, idle_timeout: Option<std::time::Duration>) -> io::Result<ProcessOutput>;
        fn create_temporary_directory(&mut self, parent: &str, template: &str) -> io::Result<Text>;
        fn processor_time(&mut self) -> io::Result<std::time::Duration>;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon::PureHost;

    fn escaped(path: &str, windows: bool) -> Result<String> {
        let mut out = String::new();
        escape(path, windows, &mut out).map(|()| out)
    }

    #[test]
    fn a_name_is_written_as_make_reads_it() {
        for (path, rule) in [
            ("doc.md", "doc.md"),
            ("a b.md", r"a\ b.md"),
            ("a\tb.md", "a\\\tb.md"),
            ("a#b.md", r"a\#b.md"),
            ("a$b.md", "a$$b.md"),
            ("a:b.md", r"a\:b.md"),
            ("100%.md", "100%.md"),
            (r"a\b.md", r"a\b.md"),
            (r"a\\b.md", r"a\\b.md"),
            (r"a\$b.md", r"a\$$b.md"),
            (r"a\ b.md", r"a\\\ b.md"),
            (r"a\\#b.md", r"a\\\\\#b.md"),
            (r"a\:b.md", r"a\\\:b.md"),
            (r"a\	b.md", "a\\\\\\\tb.md"),
            (r"end\", r"end\\"),
            (r"end\\", r"end\\\\"),
            ("C:/doc.md", r"C\:/doc.md"),
        ] {
            assert_eq!(escaped(path, false).unwrap(), rule, "{path:?}");
        }
    }

    #[test]
    fn a_windows_name_uses_slashes_and_keeps_the_drive_colon() {
        for (path, rule) in [
            (r"C:\dir\doc.md", "C:/dir/doc.md"),
            ("c:/dir/a b.md", r"c:/dir/a\ b.md"),
            (r"C:\dir\a:b.md", r"C:/dir/a\:b.md"),
            (r"\\server\share\doc.md", "//server/share/doc.md"),
            (r"dir\", "dir/"),
            ("C:doc.md", r"C\:doc.md"),
            ("1:/doc.md", r"1\:/doc.md"),
            ("dir/C:/doc.md", r"dir/C\:/doc.md"),
            ("é:/doc.md", r"é\:/doc.md"),
        ] {
            assert_eq!(escaped(path, true).unwrap(), rule, "{path:?}");
        }
    }

    #[test]
    fn a_name_that_make_cannot_hold_is_an_option_error() {
        for windows in [false, true] {
            for bad in ["a;b.md", "a=b.md", "a\rb.md", "a\nb.md", "a\0b.md"] {
                assert!(
                    matches!(escaped(bad, windows), Err(Error::Option(_))),
                    "{bad:?}"
                );
            }
        }
    }

    fn recorded(depfile: &Depfile) -> Vec<String> {
        depfile.reads.lock().unwrap().iter().cloned().collect()
    }

    #[test]
    fn the_host_records_each_read_that_succeeds_and_nothing_else() {
        let mut inner = PureHost::default();
        for path in ["doc.md", "part.md", "logo.png", "named.ttf", "system.ttf"] {
            inner.files.insert(path.into(), b"bytes".to_vec());
        }
        let depfile = Depfile::new("out.d".into());
        let mut host = RecordingHost {
            inner,
            depfile: depfile.clone(),
            caller_fonts: HashSet::from(["named.ttf".to_owned()]),
        };
        assert!(host.read_file("doc.md").is_ok());
        assert!(host.read_file_limited("part.md", 100).is_ok());
        assert!(host.read_regular_file("logo.png", None).is_ok());
        assert!(host.read_font("named.ttf", 100).is_ok());
        assert!(host.read_font("system.ttf", 100).is_ok());
        assert!(host.read_file("missing.md").is_err());
        assert!(host.read_file_limited("doc.md", 1).is_err());
        assert!(host.read_font("missing.ttf", 100).is_err());
        assert!(host.file_exists("part.md"));
        assert!(host.write_file("new.md", b"bytes").is_ok());
        assert_eq!(
            recorded(&depfile),
            ["doc.md", "logo.png", "named.ttf", "part.md"]
        );
    }

    fn settings(output_file: Option<&str>, outputs: &[&str]) -> Settings {
        let mut settings = Settings {
            output_file: output_file.map(str::to_owned),
            ..Settings::default()
        };
        settings.native.outputs = outputs.iter().map(|output| (*output).to_owned()).collect();
        settings.native.depfile = Some(Depfile::new("out.d".into()));
        settings
    }

    fn head(settings: &Settings, captured: bool) -> Result<String> {
        let inputs = ["doc.md".to_owned()];
        Rule::start(settings, &inputs, captured).map(|rule| rule.unwrap().text)
    }

    #[test]
    fn the_head_names_each_output_file() {
        let mut plain = settings(Some("out.html"), &[]);
        plain.native.depfile = None;
        assert!(Rule::start(&plain, &[], false).unwrap().is_none());
        assert_eq!(
            head(&settings(Some("out put.html"), &[]), false).unwrap(),
            r"out\ put.html:"
        );
        assert_eq!(
            head(&settings(None, &["a.html", "-", "b.pdf"]), false).unwrap(),
            "a.html b.pdf:"
        );
        for (output, outputs) in [(None, &[][..]), (Some("-"), &[]), (None, &["-", "-"])] {
            assert!(matches!(
                head(&settings(output, outputs), false),
                Err(Error::Option(_))
            ));
        }
        assert!(matches!(
            head(&settings(Some("out.html"), &[]), true),
            Err(Error::Option(_))
        ));
        for target in ["a;b.html", "a=b.html", "out.d"] {
            assert!(matches!(
                head(&settings(Some(target), &[]), false),
                Err(Error::Option(_))
            ));
        }
    }

    #[cfg(unix)]
    #[test]
    fn the_rule_lists_each_read_file_once_in_order_without_outputs_or_caches() {
        let dir = std::env::temp_dir().join(format!("weavon-depfile-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("diagrams")).unwrap();
        for name in ["b.md", "a b.md", "out.html", "out.d", "diagrams/x.svg"] {
            std::fs::write(dir.join(name), "x").unwrap();
        }
        let link = dir.join("link.md");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(dir.join("b.md"), &link).unwrap();
        let path = |name: &str| dir.join(name).to_string_lossy().into_owned();
        let depfile = Depfile::new(path("out.d"));
        for name in [
            "b.md",
            "./b.md",
            "link.md",
            "a b.md",
            "out.html",
            "out.d",
            "diagrams/x.svg",
        ] {
            depfile.record(&path(name));
        }
        let mut settings = settings(Some(&path("out.html")), &[]);
        settings.native.diagram_cache = Some(path("diagrams"));
        settings.native.depfile = Some(depfile);
        let mut rule = Rule::start(&settings, &[], false).unwrap().unwrap();
        let mut context = Context::new(Box::new(PureHost::default()));
        rule.add_prerequisites(&settings, &mut context).unwrap();
        let root = real_path(&dir).to_string_lossy().into_owned();
        assert_eq!(
            rule.text,
            format!("{}: {root}/a\\ b.md {root}/b.md\n", path("out.html"))
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
