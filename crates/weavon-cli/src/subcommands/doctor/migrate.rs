//! Read local job inputs without running a converter or a filter.
use super::super::document::{CurrentFolder, read_under_root};
use crate::{Result, opts};
use std::path::Path;
use weavon::ast::SortCold as _;
use weavon::ast::json::JsonWriter;
use weavon_migrate_rules::{
    self as rules, Fuel, MAX_BYTES, Report, Source,
    doctor::{self, Context},
    filter_scan::{self, Script},
};

const MAX_INPUTS: usize = 256;
const MAX_TOTAL: usize = 16 * MAX_BYTES;

struct Scan<'a> {
    context: Context<'a>,
    fuel: Fuel,
    json: bool,
    remaining: usize,
    inputs: usize,
    code: u8,
    reports: Vec<(String, String)>,
    ancestors: Vec<String>,
}

fn run_len(bytes: &[u8], ch: u8) -> usize {
    bytes.iter().take_while(|&&b| b == ch).count()
}

fn heading_prefix(path: &str, from: Option<&str>) -> u8 {
    let base_from = from.and_then(|f| f.split(['+', '-']).next());
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    let has = |v: Option<&str>, list: &str| {
        v.is_some_and(|s| list.split(' ').any(|k| s.eq_ignore_ascii_case(k)))
    };
    if has(base_from, "org") || base_from.is_none() && has(ext, "org") {
        b'*'
    } else if has(
        base_from,
        "asciidoc mediawiki dokuwiki creole twiki tikiwiki vimwiki typst",
    ) || base_from.is_none()
        && has(
            ext,
            "adoc asciidoc asc wiki mediawiki dokuwiki creole typ typst",
        )
    {
        b'='
    } else {
        b'#'
    }
}

#[inline(never)]
fn first_heading_level(text: &str, marker: u8) -> Option<u8> {
    let mut in_front = false;
    let mut fence: Option<(u8, usize)> = None;
    let mut prev_text = false;
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if idx == 0 && trimmed == "---" {
            in_front = true;
            continue;
        }
        if in_front {
            if matches!(trimmed, "---" | "...") {
                in_front = false;
            }
            continue;
        }
        let trimmed = line.trim_start();
        let bytes = trimmed.as_bytes();
        if let Some((ch, len)) = fence {
            let run = run_len(bytes, ch);
            if run >= len && trimmed[run..].trim().is_empty() {
                fence = None;
            }
            prev_text = false;
            continue;
        }
        if let Some(&ch @ (b'`' | b'~')) = bytes.first() {
            let run = run_len(bytes, ch);
            if run >= 3 {
                fence = Some((ch, run));
                prev_text = false;
                continue;
            }
        }
        if bytes.first() == Some(&marker) {
            let run = run_len(bytes, marker);
            let ok = if marker == b'#' {
                bytes.get(run).is_none_or(|b| *b == b' ' || *b == b'\t')
            } else {
                bytes.get(run) == Some(&b' ')
            };
            if (1..=6).contains(&run) && ok {
                return Some(run as u8);
            }
        }
        if prev_text {
            let t = trimmed.trim_end();
            if !t.is_empty() && t.bytes().all(|b| b == b'=') {
                return Some(1);
            }
            if t.len() >= 2 && t.bytes().all(|b| b == b'-') {
                return Some(2);
            }
        }
        if let Some(rest) = trimmed
            .strip_prefix("<h")
            .or_else(|| trimmed.strip_prefix("<H"))
            && let Some(&digit) = rest.as_bytes().first()
            && (b'1'..=b'6').contains(&digit)
            && matches!(rest.as_bytes().get(1), Some(b'>' | b' ' | b'\t'))
        {
            return Some(digit - b'0');
        }
        for (prefix, level) in [
            ("\\section", 1),
            ("\\subsection", 2),
            ("\\subsubsection", 3),
        ] {
            if trimmed.starts_with(prefix) {
                return Some(level);
            }
        }
        prev_text = !trimmed.is_empty();
    }
    None
}

fn is_local_candidate(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with(['/', '\\', '~', '-'])
        && !path.contains(':')
        && !path.split(['/', '\\']).any(|p| p == "..")
        && !path.chars().any(char::is_control)
}

#[inline(never)]
fn positional_inputs<'a>(words: &[&'a str]) -> (Vec<&'a str>, Option<&'a str>) {
    let mut out = Vec::new();
    let mut from = None;
    let mut i = 0;
    if let Some(&first) = words.first() {
        let base = first.rsplit(['/', '\\']).next().unwrap_or("");
        if matches!(base, "pandoc" | "pandoc.exe" | "weavon") {
            i = 1;
        }
    }
    let mut after_double_dash = false;
    while let Some(&raw) = words.get(i) {
        i += 1;
        if after_double_dash {
            out.push(raw);
            continue;
        }
        if raw == "--" {
            after_double_dash = true;
            continue;
        }
        if raw.starts_with("--") {
            if let Some((k, v)) = raw.split_once('=') {
                if matches!(k, "--from" | "--read") {
                    from = Some(v);
                }
            } else if opts::requires_value(raw) && i < words.len() {
                if matches!(raw, "--from" | "--read") {
                    from = Some(words[i]);
                }
                i += 1;
            }
            continue;
        }
        if raw.starts_with('-') && raw.len() > 1 {
            if matches!(raw, "-f" | "-r") && i < words.len() {
                from = Some(words[i]);
                i += 1;
            } else if let Some(rest) = raw.strip_prefix("-f").or_else(|| raw.strip_prefix("-r")) {
                from = Some(rest);
            } else if opts::requires_value(raw) && i < words.len() {
                i += 1;
            }
            continue;
        }
        out.push(raw);
    }
    (out, from)
}

#[inline(never)]
fn defaults_inputs(text: &str) -> (Vec<&str>, Option<&str>) {
    let mut out = Vec::new();
    let mut from = None;
    let mut in_list = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        if in_list {
            if let Some(rest) = trimmed.strip_prefix("- ") {
                let item = rest.trim().trim_matches(['\'', '"']);
                if is_local_candidate(item) {
                    out.push(item);
                }
                continue;
            }
            in_list = false;
        }
        if let Some(rest) = trimmed
            .strip_prefix("from:")
            .or_else(|| trimmed.strip_prefix("reader:"))
            .or_else(|| trimmed.strip_prefix("read:"))
        {
            let v = rest.trim().trim_matches(['\'', '"']);
            if !v.is_empty() {
                from = Some(v);
            }
        } else if let Some(rest) = trimmed
            .strip_prefix("input-files:")
            .or_else(|| trimmed.strip_prefix("input-file:"))
        {
            let rest = rest.trim();
            if rest.is_empty() {
                in_list = true;
            } else {
                let inner = rest
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(rest);
                for part in inner.split(',') {
                    let item = part.trim().trim_matches(['\'', '"']);
                    if is_local_candidate(item) {
                        out.push(item);
                    }
                }
            }
        }
    }
    (out, from)
}

impl Scan<'_> {
    #[inline(never)]
    fn probe_first_heading(
        &mut self,
        parent: &Path,
        candidates: &[&str],
        from: Option<&str>,
    ) -> Option<u8> {
        for &candidate in candidates {
            if !is_local_candidate(candidate) || self.inputs >= MAX_INPUTS || self.remaining == 0 {
                continue;
            }
            let path = parent.join(candidate);
            let Some(name) = path.to_str() else {
                continue;
            };
            let Ok(CurrentFolder::Inside(bytes)) =
                read_under_root(name, self.remaining.min(MAX_BYTES) as u64, 0)
            else {
                continue;
            };
            self.inputs += 1;
            self.remaining = self.remaining.saturating_sub(bytes.len());
            if let Ok(text) = std::str::from_utf8(&bytes)
                && !text.contains('\0')
                && let Some(level) = first_heading_level(text, heading_prefix(candidate, from))
            {
                return Some(level);
            }
        }
        None
    }

    #[inline(never)]
    fn incomplete(&mut self, name: &str) {
        self.code = 2;
        let text = if self.json {
            let mut w = JsonWriter::new();
            w.object(|w| {
                w.field_bool("complete", false)
                    .field_str("file", name)
                    .field_raw("findings", "[]")
                    .field_opt_str("from", self.context.source.pin())
                    .field_str("schema", "weavon.migration")
                    .field_u64("version", 1);
            });
            w.into_string()
        } else {
            say!("{}: incomplete scan\n", name)
        };
        self.reports.push((name.to_owned(), text));
    }

    #[inline(never)]
    fn emit(&mut self, report: Report<'_>) -> rules::Result<()> {
        self.code = self.code.max(report.exit_code());
        let text = if self.json {
            report.json(&mut self.fuel)?
        } else {
            report.human(&mut self.fuel)?
        };
        let file = report.file.to_owned();
        let parent = Path::new(report.file).parent().unwrap_or(Path::new(""));
        for mut reference in report.references.into_vec() {
            if self.inputs >= MAX_INPUTS || self.ancestors.len() == 16 {
                return Err(rules::Error::TooLarge);
            }
            let path = parent.join(&reference.path);
            let Some(name) = path.to_str() else {
                return Err(rules::Error::InvalidInput);
            };
            if name == report.file || self.ancestors.iter().any(|s| s == name) {
                return Err(rules::Error::InvalidInput);
            }
            reference.path = name.to_owned();
            self.ancestors.push(report.file.to_owned());
            let result = self
                .bytes(name)
                .and_then(|bytes| reference.scan(&bytes, self.context.source, &mut self.fuel))
                .and_then(|next| self.emit(next));
            self.ancestors.pop();
            if result.is_err() {
                self.incomplete(name);
            }
        }
        self.reports.push((file, text));
        Ok(())
    }

    #[inline(never)]
    fn bytes(&mut self, name: &str) -> rules::Result<Vec<u8>> {
        self.inputs += 1;
        if self.inputs > MAX_INPUTS {
            return Err(rules::Error::TooLarge);
        }
        let Ok(CurrentFolder::Inside(bytes)) =
            read_under_root(name, self.remaining.min(MAX_BYTES) as u64, 0)
        else {
            return Err(rules::Error::InvalidInput);
        };
        self.remaining = self
            .remaining
            .checked_sub(bytes.len())
            .ok_or(rules::Error::TooLarge)?;
        Ok(bytes)
    }

    #[inline(never)]
    fn file(&mut self, name: &str) -> rules::Result<()> {
        let bytes = self.bytes(name)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| rules::Error::InvalidInput)?;
        if text.contains('\0') {
            return Err(rules::Error::InvalidInput);
        }
        let ext = Path::new(name).extension().and_then(|e| e.to_str());
        let parent = Path::new(name).parent().unwrap_or(Path::new(""));
        let is_ext = |list: &str| {
            ext.is_some_and(|e| list.split(' ').any(|want| e.eq_ignore_ascii_case(want)))
        };
        let report = if is_ext("yaml yml")
            || ext.is_some_and(|e| e.eq_ignore_ascii_case(weavon::FormatId::Json.as_str()))
        {
            let mut ctx = self.context;
            if ctx.first_heading.is_none() {
                let (inputs, from) = defaults_inputs(text);
                ctx.first_heading = self.probe_first_heading(parent, &inputs, from);
            }
            doctor::defaults(name, text, ctx, &mut self.fuel)?
        } else if is_ext("lua py js mjs cjs rb css template") {
            let kind = if is_ext("lua") {
                Script::LuaFilter
            } else if is_ext("css") {
                Script::Stylesheet
            } else if is_ext("template") {
                Script::Template
            } else {
                Script::External
            };
            filter_scan::scan(name, &bytes, kind, self.context.source, &mut self.fuel)?
        } else {
            let mut ctx = self.context;
            if ctx.first_heading.is_none()
                && (text.contains("-N") || text.contains("--number-sections"))
            {
                let mut candidates = Vec::new();
                let mut from = None;
                for line in text.lines() {
                    if line.contains("pandoc") {
                        let words: Vec<&str> = line.split_whitespace().collect();
                        let (inputs, line_from) = positional_inputs(&words);
                        from = from.or(line_from);
                        for input in inputs {
                            let clean = input.trim_matches(['\'', '"', ';']);
                            if is_local_candidate(clean) {
                                candidates.push(clean);
                            }
                        }
                    }
                }
                ctx.first_heading = self.probe_first_heading(parent, &candidates, from);
            }
            doctor::script(name, text, ctx, &mut self.fuel)?
        };
        self.emit(report)
    }
}

#[inline(never)]
pub(super) fn run(flags: &[String], job: Option<&[String]>) -> Result<i32> {
    let mut args = flags.iter().map(String::as_str);
    let mut pin = None;
    let mut files = Vec::new();
    let mut json = false;
    while let Some(arg) = args.next() {
        match arg {
            "--json" => json = true,
            "--migrate" => {}
            "--from" => {
                pin = Some(
                    args.next()
                        .ok_or_else(|| opt_err!("Give a Pandoc version after --from."))?,
                )
            }
            _ if arg.starts_with("--from=") => pin = arg.strip_prefix("--from="),
            _ if arg.starts_with('-') => {
                return Err(opt_err!("Unknown migration option {}.", arg));
            }
            _ => files.push(arg),
        }
    }
    if files.len() > MAX_INPUTS || files.is_empty() && job.is_none_or(<[String]>::is_empty) {
        return Err(opt_err!(
            "Give a script, a defaults file or a command after --."
        ));
    }
    let source = pin
        .map(Source::parse)
        .transpose()
        .map_err(|_| opt_err!("Use --from with Pandoc 2.x or 3.1.x."))?
        .unwrap_or_default();
    let mut scan = Scan {
        context: Context {
            source,
            ..Context::default()
        },
        fuel: Fuel::new(128 << 20, 256 << 20, 64),
        json,
        remaining: MAX_TOTAL,
        inputs: 0,
        code: 0,
        reports: Vec::new(),
        ancestors: Vec::new(),
    };
    files.sort_cold();
    for name in files {
        if scan.file(name).is_err() {
            scan.incomplete(name);
        }
    }
    if let Some(job) = job {
        let words: Vec<_> = job.iter().map(String::as_str).collect();
        let mut ctx = scan.context;
        if ctx.first_heading.is_none() {
            let (inputs, from) = positional_inputs(&words);
            ctx.first_heading = scan.probe_first_heading(Path::new(""), &inputs, from);
        }
        if doctor::argv("argv", &words, ctx, &mut scan.fuel)
            .and_then(|r| scan.emit(r))
            .is_err()
        {
            scan.incomplete("argv");
        }
    }
    scan.reports.sort_cold_by(|a, b| a.0.cmp(&b.0));
    let mut output = String::new();
    if json {
        output.push_str(cold!(
            "{\"schema\":\"weavon.migration\",\"schema_version\":\"1.0\",\"reports\":["
        ));
    }
    for (at, (_, text)) in scan.reports.iter().enumerate() {
        if json && at != 0 {
            output.push(',');
        }
        output.push_str(text);
    }
    if json {
        output.push_str("]}\n");
    } else if output.is_empty() {
        output.push_str(cold!("No migration findings.\n"));
    }
    crate::write_stdout(output.as_bytes())?;
    Ok(i32::from(scan.code))
}
