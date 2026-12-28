//! Batch compatibility evaluator and timing helper for `weavon-latex-reader`.
//!
//! Reads JSONL requests from stdin (`--batch`) and writes JSONL results using
//! `CompatMode::Pandoc` and `weavon-native`, or measures 1 MB and deeply
//! nested parse times (`--bench`).

use std::fmt::Write as _;
use std::io::{self, BufRead, Write as _};
use std::time::Instant;

use weavon_ast::json::{self, JsonKind};
use weavon_core::{
    CompatMode, Context, FormatSpec, PureHost, Reader, ReaderOptions, Source, Sources, Verbosity,
    Writer, WriterOptions,
};

fn main() -> io::Result<()> {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--bench") {
        run_bench();
        return Ok(());
    }
    let Some(Reader::Text(reader)) = weavon_latex_reader::reader("latex") else {
        return Err(io::Error::other("missing latex reader"));
    };
    let Some(Writer::Text(writer)) = weavon_native::writer("native") else {
        return Err(io::Error::other("missing native writer"));
    };
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let Ok(parsed) = json::parse_value(&line, json::DEFAULT_MAX_DEPTH) else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid json request",
            ));
        };
        let mut id = String::new();
        let mut input = String::new();
        let mut from = String::from("latex");
        let mut source_name = String::new();
        let mut standalone = false;
        let mut verbose = false;
        let mut files: Vec<(String, String)> = Vec::new();
        for (key, value) in parsed.root().entries() {
            match key {
                "id" => {
                    if let Some(s) = value.as_str() {
                        id = s.to_owned();
                    }
                }
                "input" => {
                    if let Some(s) = value.as_str() {
                        input = s.to_owned();
                    }
                }
                "from" => {
                    if let Some(s) = value.as_str() {
                        from = s.to_owned();
                    }
                }
                "source" => {
                    if let Some(s) = value.as_str() {
                        source_name = s.to_owned();
                    }
                }
                "standalone" => {
                    if let JsonKind::Bool(b) = value.kind() {
                        standalone = b;
                    }
                }
                "verbose" => {
                    if let JsonKind::Bool(b) = value.kind() {
                        verbose = b;
                    }
                }
                "files" => {
                    for (fname, fval) in value.entries() {
                        if let Some(content) = fval.as_str() {
                            files.push((fname.to_owned(), content.to_owned()));
                        }
                    }
                }
                _ => {}
            }
        }
        let (exit, stdout_text, stderr_text) = eval_one(
            reader.as_ref(),
            writer.as_ref(),
            &input,
            &from,
            &source_name,
            standalone,
            verbose,
            &files,
        );
        write_json_result(&mut out, &id, exit, &stdout_text, &stderr_text)?;
    }
    out.flush()
}

#[allow(
    clippy::too_many_arguments,
    reason = "takes the reader, the writer and each field of one evaluation case"
)]
fn eval_one(
    reader: &dyn weavon_core::TextReader,
    writer: &dyn weavon_core::TextWriter,
    input: &str,
    from: &str,
    source_name: &str,
    standalone: bool,
    verbose: bool,
    files: &[(String, String)],
) -> (i32, String, String) {
    let mut host = PureHost::default();
    host.environment
        .insert("SOURCE_DATE_EPOCH".into(), "1700000000".into());
    for (name, content) in files {
        host.files
            .insert(name.as_str().into(), content.as_bytes().to_vec());
    }
    let mut context = Context::new(Box::new(host)).with_compat(CompatMode::Pandoc);
    let verbosity = if verbose {
        Verbosity::Info
    } else {
        Verbosity::Warning
    };
    context.state.verbosity = verbosity;
    let mut reader_opts = ReaderOptions::default();
    let Ok(extensions) = FormatSpec::parse(from).extensions() else {
        return (20, String::new(), format!("Unknown format {from}\n"));
    };
    reader_opts.extensions = extensions;
    let sources = if source_name.is_empty() {
        Sources::from_text(input)
    } else {
        Sources(vec![Source {
            name: source_name.into(),
            text: input.into(),
        }])
    };
    match reader.read(&sources, &reader_opts, &mut context) {
        Ok(doc) => {
            let mut writer_opts = WriterOptions::default();
            if standalone {
                writer_opts.template = Some(Default::default());
            }
            let rendered = match writer.write(&doc, &writer_opts, &mut context) {
                Ok(mut text) => {
                    if !standalone {
                        text.push('\n');
                    }
                    text.into_string()
                }
                Err(error) => {
                    return (error.exit_code(), String::new(), format!("{error}\n"));
                }
            };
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
    let mut out = String::new();
    for message in messages {
        if message.level() <= verbosity {
            let _ = writeln!(out, "[{}] {}", message.level().label(), message.text());
        }
    }
    out
}

fn write_json_result(
    out: &mut impl io::Write,
    id: &str,
    exit: i32,
    stdout: &str,
    stderr: &str,
) -> io::Result<()> {
    out.write_all(b"{\"id\":")?;
    write_json_str(out, id)?;
    write!(out, ",\"exit\":{exit},\"stdout\":")?;
    write_json_str(out, stdout)?;
    out.write_all(b",\"stderr\":")?;
    write_json_str(out, stderr)?;
    out.write_all(b"}\n")
}

fn write_json_str(out: &mut impl io::Write, text: &str) -> io::Result<()> {
    out.write_all(b"\"")?;
    for ch in text.chars() {
        match ch {
            '"' => out.write_all(b"\\\"")?,
            '\\' => out.write_all(b"\\\\")?,
            '\n' => out.write_all(b"\\n")?,
            '\r' => out.write_all(b"\\r")?,
            '\t' => out.write_all(b"\\t")?,
            c if (c as u32) < 0x20 => write!(out, "\\u{:04x}", c as u32)?,
            c => {
                let mut buf = [0u8; 4];
                out.write_all(c.encode_utf8(&mut buf).as_bytes())?;
            }
        }
    }
    out.write_all(b"\"")
}

fn run_bench() {
    let Some(Reader::Text(reader)) = weavon_latex_reader::reader("latex") else {
        return;
    };
    let mut reader_opts = ReaderOptions::default();
    if let Ok(exts) = FormatSpec::parse("latex").extensions() {
        reader_opts.extensions = exts;
    }

    // 1 MB realistic LaTeX input.
    let unit = "\\section{Heading One}\\label{sec:one}\n\
        Paragraph with \\emph{emphasis}, \\textbf{strong}, \\texttt{code}, \\cite[p.~1]{k1}, \
        \\href{https://example.org}{link}, \\SI{9.81}{\\metre\\per\\second\\squared}, \
        \\textcolor{blue}{colored}, \\enquote{quoted}, and math $x^2 + y^2 = z^2$.\n\n\
        \\begin{itemize}\n\\item First item with \\ref{sec:one}.\n\\item Second item.\n\\end{itemize}\n\n\
        \\begin{tabular}{ll}\nA & B \\\\\n\\hline\n1 & 2 \\\\\n\\end{tabular}\n\n";
    let mut large = String::with_capacity(1_050_000);
    while large.len() < 1_048_576 {
        large.push_str(unit);
    }
    let sources = Sources::from_text(&large);
    let mut times_large = Vec::new();
    let mut blocks_large = 0usize;
    for _ in 0..3 {
        let mut ctx = Context::pure().with_compat(CompatMode::Pandoc);
        let t0 = Instant::now();
        if let Ok(doc) = reader.read(&sources, &reader_opts, &mut ctx) {
            blocks_large = doc.blocks.len();
        }
        times_large.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    times_large.sort_by(f64::total_cmp);

    // Deeply nested input at 100 levels (and 10,000 levels hitting depth limit).
    let deep_ok = format!("{}word{}", "\\emph{".repeat(100), "}".repeat(100));
    let sources_ok = Sources::from_text(&deep_ok);
    let mut times_deep_ok = Vec::new();
    for _ in 0..5 {
        let mut ctx = Context::pure().with_compat(CompatMode::Pandoc);
        let t0 = Instant::now();
        let _ = reader.read(&sources_ok, &reader_opts, &mut ctx);
        times_deep_ok.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    times_deep_ok.sort_by(f64::total_cmp);

    let deep_limit = format!("{}word{}", "\\emph{".repeat(10_000), "}".repeat(10_000));
    let sources_limit = Sources::from_text(&deep_limit);
    let mut times_deep_limit = Vec::new();
    for _ in 0..5 {
        let mut ctx = Context::pure().with_compat(CompatMode::Pandoc);
        let t0 = Instant::now();
        let _ = reader.read(&sources_limit, &reader_opts, &mut ctx);
        times_deep_limit.push(t0.elapsed().as_secs_f64() * 1000.0);
    }
    times_deep_limit.sort_by(f64::total_cmp);

    println!(
        "1MB ({} bytes, {} blocks): median {:.1} ms (runs: {:.1}, {:.1}, {:.1} ms)",
        large.len(),
        blocks_large,
        times_large[1],
        times_large[0],
        times_large[1],
        times_large[2]
    );
    println!(
        "deep-100: median {:.2} ms; deep-10000 (depth limit): median {:.2} ms",
        times_deep_ok[2], times_deep_limit[2]
    );
}
