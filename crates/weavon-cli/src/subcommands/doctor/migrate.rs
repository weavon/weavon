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

fn has_word(val: Option<&str>, list: &str) -> bool {
    val.is_some_and(|s| list.split(' ').any(|k| s.eq_ignore_ascii_case(k)))
}

fn heading_prefix(path: &str, from: Option<&str>) -> u8 {
    let base = from.and_then(|f| f.split(['+', '-']).next());
    let ext = Path::new(path).extension().and_then(|e| e.to_str());
    let check = base.or(ext);
    if has_word(check, "org") {
        b'*'
    } else if has_word(
        check,
        "asciidoc mediawiki dokuwiki creole twiki tikiwiki vimwiki typst adoc asc wiki typ",
    ) {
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
        let t = line.trim();
        if idx == 0 && t == "---" {
            in_front = true;
            continue;
        }
        if in_front {
            in_front = !matches!(t, "---" | "...");
            continue;
        }
        let s = line.trim_start();
        let b = s.as_bytes();
        let run = |ch: u8| b.iter().take_while(|&&c| c == ch).count();
        if let Some((ch, len)) = fence {
            if run(ch) >= len && s[run(ch)..].trim().is_empty() {
                fence = None;
            }
            prev_text = false;
            continue;
        }
        if let Some(&ch @ (b'`' | b'~')) = b.first()
            && run(ch) >= 3
        {
            fence = Some((ch, run(ch)));
            prev_text = false;
            continue;
        }
        if b.first() == Some(&marker) {
            let n = run(marker);
            let ok = if marker == b'#' {
                b.get(n).is_none_or(|c| *c == b' ' || *c == b'\t')
            } else {
                b.get(n) == Some(&b' ')
            };
            if (1..=6).contains(&n) && ok {
                return Some(n as u8);
            }
        }
        if prev_text && !t.is_empty() {
            if t.bytes().all(|c| c == b'=') {
                return Some(1);
            }
            if t.len() >= 2 && t.bytes().all(|c| c == b'-') {
                return Some(2);
            }
        }
        if b.len() >= 4
            && b[0] == b'<'
            && b[1].eq_ignore_ascii_case(&b'h')
            && (b'1'..=b'6').contains(&b[2])
            && matches!(b[3], b'>' | b' ' | b'\t')
        {
            return Some(b[2] - b'0');
        }
        for (i, p) in ["\\section", "\\subsection", "\\subsubsection"]
            .iter()
            .enumerate()
        {
            if s.starts_with(p) {
                return Some((i + 1) as u8);
            }
        }
        prev_text = !s.is_empty();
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
    let mut i = usize::from(words.first().is_some_and(|w| {
        matches!(
            w.rsplit(['/', '\\']).next().unwrap_or(""),
            "pandoc" | "pandoc.exe" | "weavon"
        )
    }));
    let mut literal = false;
    while let Some(&raw) = words.get(i) {
        i += 1;
        if literal {
            out.push(raw);
        } else if raw == "--" {
            literal = true;
        } else if let Some((k, v)) = raw.starts_with("--").then(|| raw.split_once('=')).flatten() {
            if matches!(k, "--from" | "--read") {
                from = Some(v);
            }
        } else if raw.starts_with('-') && raw.len() > 1 {
            if let Some(rest) = raw
                .strip_prefix("-f")
                .or_else(|| raw.strip_prefix("-r"))
                .filter(|s| !s.is_empty())
            {
                from = Some(rest);
            } else if opts::requires_value(raw) && i < words.len() {
                if matches!(raw, "--from" | "--read" | "-f" | "-r") {
                    from = Some(words[i]);
                }
                i += 1;
            }
        } else {
            out.push(raw);
        }
    }
    (out, from)
}

#[inline(never)]
fn defaults_inputs(text: &str) -> (Vec<&str>, Option<&str>) {
    fn unquote(s: &str) -> &str {
        s.trim().trim_matches(['\'', '"'])
    }
    let mut out = Vec::new();
    let mut from = None;
    let mut in_list = false;
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if in_list {
            if let Some(rest) = line.strip_prefix("- ") {
                let item = unquote(rest);
                if is_local_candidate(item) {
                    out.push(item);
                }
                continue;
            }
            in_list = false;
        }
        let Some((k, rest)) = line.split_once(':') else {
            continue;
        };
        let rest = rest.trim();
        if matches!(k, "from" | "reader" | "read") {
            let v = unquote(rest);
            if !v.is_empty() {
                from = Some(v);
            }
        } else if matches!(k, "input-files" | "input-file") {
            if rest.is_empty() {
                in_list = true;
            } else {
                let inner = rest
                    .strip_prefix('[')
                    .and_then(|s| s.strip_suffix(']'))
                    .unwrap_or(rest);
                for part in inner.split(',').map(unquote) {
                    if is_local_candidate(part) {
                        out.push(part);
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
            let Some(name) = parent.join(candidate).to_str().map(str::to_owned) else {
                continue;
            };
            let Ok(bytes) = self.bytes(&name) else {
                continue;
            };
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
            self.ancestors.push(file.clone());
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
        let report = if has_word(ext, "yaml yml json") {
            let mut ctx = self.context;
            if ctx.first_heading.is_none() {
                let (inputs, from) = defaults_inputs(text);
                ctx.first_heading = self.probe_first_heading(parent, &inputs, from);
            }
            doctor::defaults(name, text, ctx, &mut self.fuel)?
        } else if has_word(ext, "lua py js mjs cjs rb css template") {
            let kind = if has_word(ext, "lua") {
                Script::LuaFilter
            } else if has_word(ext, "css") {
                Script::Stylesheet
            } else if has_word(ext, "template") {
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
                for line in text.lines().filter(|l| l.contains("pandoc")) {
                    let words: Vec<&str> = line.split_whitespace().collect();
                    let (inputs, line_from) = positional_inputs(&words);
                    from = from.or(line_from);
                    candidates.extend(
                        inputs
                            .into_iter()
                            .map(|s| s.trim_matches(['\'', '"', ';']))
                            .filter(|s| is_local_candidate(s)),
                    );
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
    let (mut pin, mut files, mut json) = (None, Vec::new(), false);
    while let Some(arg) = args.next() {
        match arg {
            "--json" => json = true,
            "--migrate" => {}
            "--from" => {
                pin = Some(
                    args.next()
                        .ok_or_else(|| opt_err!("Give a Pandoc version after --from."))?,
                );
            }
            _ if arg.starts_with("--from=") => pin = arg.strip_prefix("--from="),
            _ if arg.starts_with('-') => return Err(opt_err!("Unknown migration option {}.", arg)),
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
