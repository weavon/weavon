//! Helpers for the tests that compare the reader with the Pandoc oracle.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use std::fmt::Write as _;

use weavon_core::{
    CompatMode, Context, FormatSpec, PureHost, Reader, ReaderOptions, Sources, Verbosity, Writer,
    WriterOptions,
};

/// Reads `input` with the reader options of `from` and writes it as native.
/// Returns the exit code, the native text and the log lines.
pub(crate) fn eval(
    from: &str,
    input: &str,
    standalone: bool,
    verbose: bool,
    files: &[(&str, &str)],
) -> (i32, String, String) {
    eval_in(
        CompatMode::Pandoc3_14,
        from,
        input,
        standalone,
        verbose,
        files,
    )
}

pub(crate) fn eval_in(
    compat: CompatMode,
    from: &str,
    input: &str,
    standalone: bool,
    verbose: bool,
    files: &[(&str, &str)],
) -> (i32, String, String) {
    let Reader::Text(reader) = weavon_latex_reader::reader("latex").expect("latex reader") else {
        panic!("expected text reader");
    };
    let Writer::Text(writer) = weavon_native::writer("native").expect("native writer") else {
        panic!("expected text writer");
    };
    let mut host = PureHost::default();
    host.environment
        .insert("SOURCE_DATE_EPOCH".into(), "1700000000".into());
    for &(name, content) in files {
        host.files.insert(name.into(), content.as_bytes().to_vec());
    }
    let mut context = Context::new(Box::new(host)).with_compat(compat);
    let verbosity = if verbose {
        Verbosity::Info
    } else {
        Verbosity::Warning
    };
    context.state.verbosity = verbosity;
    let mut reader_opts = ReaderOptions::default();
    reader_opts.extensions = FormatSpec::parse(from).extensions().expect("extensions");
    let sources = Sources::from_text(input);
    match reader.read(&sources, &reader_opts, &mut context) {
        Ok(doc) => {
            let mut writer_opts = WriterOptions::default();
            if standalone {
                writer_opts.template = Some(Default::default());
            }
            let mut rendered = writer
                .write(&doc, &writer_opts, &mut context)
                .expect("native write")
                .into_string();
            if !standalone {
                rendered.push('\n');
            }
            let stderr = format_logs(context.log(), verbosity);
            (0, rendered, stderr)
        }
        Err(error) => {
            let mut stderr = format_logs(context.log(), verbosity);
            let _ = writeln!(stderr, "{error}");
            (error.exit_code(), String::new(), stderr)
        }
    }
}

fn format_logs(messages: &[weavon_core::LogMessage], verbosity: Verbosity) -> String {
    messages
        .iter()
        .filter(|message| message.level() <= verbosity)
        .map(|message| message.render().into_string())
        .collect()
}
