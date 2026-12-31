use crate::Result;
use weavon::{DiagnosticFormat, Error};

use crate::{help, stderr};

/// Selects the JSON output of native commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum JsonMode {
    /// Keep the default output and error format.
    #[default]
    Off,
    /// Write errors as JSON on standard error.
    Errors,
    /// Also select JSON results where the command supports them.
    Output,
}

impl JsonMode {
    pub(crate) fn enabled(self) -> bool {
        self != Self::Off
    }

    pub(crate) fn requested(args: &[String]) -> bool {
        Self::take(&mut args.to_vec()).is_ok_and(Self::enabled)
    }

    pub(crate) fn take(args: &mut Vec<String>) -> Result<Self> {
        let mut mode = Self::Off;
        crate::opts::take_options(args, &mut |arg, words| {
            if arg == "--json" {
                mode = Self::Output;
                return Ok(true);
            }
            let format = match arg.strip_prefix("--error-format") {
                Some("") => Some(words.next().map_or("", String::as_str)),
                Some(value) => value.strip_prefix('='),
                None => None,
            };
            if let Some(format) = format {
                if DiagnosticFormat::parse(format) == Some(DiagnosticFormat::Json) {
                    mode = mode.max(Self::Errors);
                } else if format != "text" {
                    return Err(opt_err!("Use text or json with --error-format."));
                }
            }
            Ok(format.is_some())
        })?;
        Ok(mode)
    }

    pub(crate) fn run(self, program: &str, explicit: bool, args: &mut Vec<String>) -> Result<i32> {
        if self == Self::Output {
            let command = args.first().map(String::as_str).unwrap_or_default();
            let second = args.get(1).map(String::as_str);
            let before_end = |check: fn(&str) -> bool| {
                args.get(1..)
                    .unwrap_or_default()
                    .iter()
                    .take_while(|a| a.as_str() != "--")
                    .any(|a| check(a))
            };
            let insert = match (command, second) {
                ("--help" | "-h", _) => return help::json(None),
                ("help", arg) if !matches!(arg, Some("licenses" | "licences")) => {
                    return help::json((args.len() > 1).then(|| args[1..].join(" ")).as_deref());
                }
                #[cfg(feature = "index")]
                ("index" | "grep" | "find" | "read", _) => Some((1, "--json")),
                ("inspect", _) if before_end(|a| a == "--citations") => None,
                ("inspect" | "licenses" | "licences", _) => Some((1, "--json")),
                ("doctor", arg) if arg != Some("pack") => Some((1, "--json")),
                ("help", _) => {
                    args.push("--json".to_owned());
                    None
                }
                ("extract", _)
                    if before_end(|a| {
                        a == "--format=tables" || a == "--schema" || a.starts_with("--schema=")
                    }) =>
                {
                    None
                }
                ("check", Some("invoice")) => Some((2, "--format=json")),
                ("check", Some("injection")) if args.len() > 2 => Some((2, "--format=json")),
                ("check" | "preflight" | "audit" | "extract", _) => Some((1, "--format=json")),
                ("lint", _) => Some((1, "--diagnostics=json")),
                _ => None,
            };
            if let Some((at, flag)) = insert {
                args.insert(at, flag.to_owned());
            }
        }
        let status = crate::run_checked(program, weavon::CompatMode::Native, explicit, args, self)?;
        if status == 1
            && matches!(
                args.first().map(String::as_str),
                Some("check" | "preflight" | "lint" | "audit")
            )
        {
            write_error(&weavon::error::ErrorRecord::new(
                "E_CHECK",
                cold!("The document failed the checks."),
                None,
            ));
        }
        Ok(status)
    }
}

pub(crate) fn exit(error: &Error) -> i32 {
    failure(error, None);
    error.exit_code()
}

pub(crate) fn failure(error: &Error, address: Option<&str>) -> String {
    let message = error.message();
    write_error(&error.record(&message, address))
}

fn write_error(record: &weavon::error::ErrorRecord<'_>) -> String {
    let json = record.json();
    let _ = stderr::text(&weavon_data::concat2(&json, "\n"));
    json
}

pub(crate) fn partial(w: &mut weavon::ast::json::JsonWriter) {
    let record = weavon::error::ErrorRecord::new("E_PARTIAL", cold!("Some items failed."), None);
    w.field("error", |w| {
        w.object(|w| record.write_fields(w));
    });
}
