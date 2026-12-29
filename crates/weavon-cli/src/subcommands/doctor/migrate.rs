//! Read local job inputs without running a converter or a filter.
use super::super::document::{CurrentFolder, read_under_root};
use crate::Result;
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

impl Scan<'_> {
    fn incomplete(&mut self, name: &str) {
        self.code = 2;
        let text = if self.json {
            let mut w = JsonWriter::new();
            w.object(|w| {
                w.field_str("file", name)
                    .field_bool("complete", false)
                    .field_raw("findings", "[]")
                    .field_u64("version", 1);
            });
            w.into_string()
        } else {
            format!("{name}: incomplete scan\n")
        };
        self.reports.push((name.to_owned(), text));
    }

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

    fn file(&mut self, name: &str) -> rules::Result<()> {
        let bytes = self.bytes(name)?;
        let text = std::str::from_utf8(&bytes).map_err(|_| rules::Error::InvalidInput)?;
        if text.contains('\0') {
            return Err(rules::Error::InvalidInput);
        }
        let report = match name.rsplit('.').next().unwrap_or("") {
            ext if matches!(ext, "yaml" | "yml") || ext == weavon::FormatId::Json => {
                doctor::defaults(name, text, self.context, &mut self.fuel)?
            }
            "lua" | "py" | "js" | "mjs" | "cjs" | "rb" | "css" | "template" => {
                let kind = if name.ends_with(".lua") {
                    Script::LuaFilter
                } else if name.ends_with(".css") {
                    Script::Stylesheet
                } else if name.ends_with(".template") {
                    Script::Template
                } else {
                    Script::External
                };
                filter_scan::scan(name, &bytes, kind, self.context.source, &mut self.fuel)?
            }
            _ => doctor::script(name, text, self.context, &mut self.fuel)?,
        };
        self.emit(report)
    }
}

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
        if doctor::argv("argv", &words, scan.context, &mut scan.fuel)
            .and_then(|r| scan.emit(r))
            .is_err()
        {
            scan.incomplete("argv");
        }
    }
    scan.reports.sort_cold_by(|a, b| a.0.cmp(&b.0));
    let mut output = String::new();
    if json {
        output
            .push_str("{\"schema\":\"weavon.migration\",\"schema_version\":\"1.0\",\"reports\":[");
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
        output.push_str("No migration findings.\n");
    }
    crate::write_stdout(output.as_bytes())?;
    Ok(i32::from(scan.code))
}
