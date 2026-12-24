//! `weavon audit`: the conversion loss and fidelity report of a document.

use crate::BoxError;
use crate::Result;
use crate::cold_text::MessageId;
use weavon::{DiagnosticFormat, TrackChanges};

use super::args::{Arg, Args};
use super::check::{FailOn, Report, convert};
use crate::settings::Settings;

const KNOWN: MessageId = text_id!("to from format fail-on track-changes sandbox help");

fn option_error(text: String) -> BoxError {
    crate::opt_err(&text)
}

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("audit", KNOWN, arguments);
    let mut settings = Settings::default();
    let mut format = DiagnosticFormat::Human;
    let mut fail_on = FailOn::DROPPED;
    let mut input = None;
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name, value) => weavon::ast::match_name! { name,
                "-t" | "--to" => settings.to = Some(args.text(name, value)?.to_owned()),
                "-f" | "--from" => settings.from = Some(args.text(name, value)?.to_owned()),
                "--format" => {
                    let value = args.text(name, value)?;
                    format = DiagnosticFormat::parse(value).ok_or_else(|| {
                        option_error(say!("weavon audit: unknown --format value '{}'. The values are human, json and sarif.", value))
                    })?;
                },
                "--fail-on" => fail_on = FailOn::parse("audit", args.text(name, value)?)?,
                "--track-changes" => {
                    let value = args.text(name, value)?;
                    settings.track_changes = weavon::ast::match_name! { value,
                        "accept" => TrackChanges::AcceptChanges,
                        "reject" => TrackChanges::RejectChanges,
                        "all" => TrackChanges::AllChanges,
                        _ => {
                            return Err(option_error(say!("weavon audit: unknown --track-changes value '{}'. The values are accept, reject and all.", value)));
                        }
                    };
                },
                "--sandbox" => {
                    args.flag(name, value)?;
                    settings.sandbox = true;
                },
                _ => return Err(args.unknown(name)),
            },
            Arg::Positional(path) => {
                if input.is_some() {
                    return Err(args.extra(path));
                }
                input = Some(path);
            }
        }
    }
    if settings.to.is_none() {
        return Err(option_error(
            cold!("weavon audit: the option --to FORMAT is necessary.\nTry weavon audit --help for more information.")
                .to_owned(),
        ));
    }
    settings.native.loss_report = Some(format);
    let input = input.unwrap_or("-").to_owned();
    Report {
        diagnostics: None,
        loss: convert(settings, input, None)?.loss,
    }
    .write(format, fail_on)
}
