use weavon::{Error, Result};

use crate::{help, stderr};

/// Selects the JSON output of native commands.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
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

    /// Removes `--json` and `--error-format` from the command line. A flag
    /// that is the value of the option before it stays.
    ///
    /// # Errors
    ///
    /// [`Error::Option`] when `--error-format` is not `text` or `json`.
    pub(crate) fn take(args: &mut Vec<String>) -> Result<Self> {
        let mut mode = Self::Off;
        if !args
            .iter()
            .any(|arg| arg == "--json" || arg.starts_with("--error-format"))
        {
            return Ok(mode);
        }
        let mut words = std::mem::take(args).into_iter();
        let mut usage = None;
        while let Some(arg) = words.next() {
            if arg == "--json" {
                mode = Self::Output;
                continue;
            }
            let format = match arg.strip_prefix("--error-format") {
                Some("") => Some(words.next().unwrap_or_default()),
                Some(value) => value.strip_prefix('=').map(str::to_owned),
                None => None,
            };
            match format.as_deref() {
                None => {}
                Some("text") => continue,
                Some("json") => {
                    if mode == Self::Off {
                        mode = Self::Errors;
                    }
                    continue;
                }
                Some(_) => return Err(crate::opt_err("Use text or json with --error-format.")),
            }
            let usage = usage.get_or_insert_with(|| help::usage(&arg));
            let value = help::takes_value(usage, &arg);
            let last = arg == "--";
            args.push(arg);
            if value {
                args.extend(words.next());
            } else if last {
                args.extend(words.by_ref());
            }
        }
        Ok(mode)
    }

    pub(crate) fn run(self, program: &str, explicit: bool, mut args: Vec<String>) -> Result<i32> {
        if self == Self::Output {
            let command = args.first().map(String::as_str).unwrap_or_default();
            let flag = match command {
                "--help" | "-h" => return help::json(None),
                "help"
                    if !matches!(
                        args.get(1).map(String::as_str),
                        Some("licenses" | "licences")
                    ) =>
                {
                    return help::json(args.get(1).map(String::as_str));
                }
                #[cfg(feature = "index")]
                "index" | "grep" | "read" => Some("--json"),
                #[cfg(feature = "server")]
                "server" | "serve" if crate::subcommands::asks_help(&args) => {
                    return help::json(Some("server"));
                }
                "inspect" | "doctor" | "licenses" | "licences" => Some("--json"),
                "help" => {
                    args.push("--json".to_owned());
                    None
                }
                "check" | "preflight" | "audit" | "extract" => Some("--format=json"),
                "lint" => Some("--diagnostics=json"),
                _ => None,
            };
            if let Some(flag) = flag {
                args.insert(1, flag.to_owned());
            }
        }
        let status =
            crate::run_checked(program, weavon::CompatMode::Native, explicit, &args, self)?;
        if status == 1
            && matches!(
                args.first().map(String::as_str),
                Some("check" | "preflight" | "lint" | "audit")
            )
        {
            write_error(&weavon::error::ErrorRecord::new(
                "E_CHECK",
                "The document failed the checks.",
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
    let record = weavon::error::ErrorRecord::new("E_PARTIAL", "Some items failed.", None);
    w.field("error", |w| {
        w.object(|w| record.write_fields(w));
    });
}
