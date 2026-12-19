//! The argument parser of the subcommands.
//!
//! An option is `--name`, `--name=VALUE`, `--name VALUE`, `-x`, `-xVALUE`
//! or `-x VALUE`. `--` ends the options, and `-` is standard input.

use crate::CliResult;
use weavon::shared::IntoText;
use weavon::{Error, did_you_mean};

/// One argument.
pub(super) enum Arg<'a> {
    /// An option as the user typed its name (`--from`, `-f`) and the value
    /// after `=` or after a short name.
    Option(&'a str, Option<&'a str>),
    /// An input.
    Positional(String),
}

/// The arguments of one subcommand.
pub(super) struct Args<'a> {
    rest: std::slice::Iter<'a, String>,
    only_inputs: bool,
    command: &'static str,
    known: &'static str,
}

impl<'a> Args<'a> {
    /// `known` holds space-separated long option names of the subcommand, for the
    /// "did you mean?" hint.
    pub(super) fn new(command: &'static str, known: &'static str, args: &'a [String]) -> Self {
        Args {
            rest: args.iter(),
            only_inputs: false,
            command,
            known,
        }
    }

    /// Returns the next argument.
    pub(super) fn next_arg(&mut self) -> Option<Arg<'a>> {
        let arg = self.rest.next()?;
        if self.only_inputs || arg == "-" || !arg.starts_with('-') {
            return Some(Arg::Positional(arg.clone()));
        }
        if arg == "--" {
            self.only_inputs = true;
            return self.next_arg();
        }
        if arg.starts_with("--") {
            let (name, value) = arg
                .split_once('=')
                .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)));
            return Some(Arg::Option(name, value));
        }
        let end = arg.char_indices().nth(2).map_or(arg.len(), |(i, _)| i);
        let (name, tail) = arg.split_at(end);
        Some(Arg::Option(name, (!tail.is_empty()).then_some(tail)))
    }

    pub(super) fn value(&mut self, name: &str, inline: Option<&'a str>) -> CliResult<String> {
        self.text(name, inline).map(str::to_owned)
    }

    pub(super) fn text(&mut self, name: &str, inline: Option<&'a str>) -> CliResult<&'a str> {
        inline
            .or_else(|| self.rest.next().map(String::as_str))
            .ok_or_else(|| {
                crate::opt_err_fmt(format_args!(
                    "weavon {}: option `{name}' requires an argument",
                    self.command
                ))
                .into()
            })
    }

    /// Returns the value of an option as a whole number.
    pub(super) fn number(&mut self, name: &str, inline: Option<&'a str>) -> CliResult<usize> {
        let value = self.text(name, inline)?;
        value
            .parse()
            .map_err(|_| {
                crate::opt_err_fmt(format_args!(
                    "weavon {}: option `{name}' needs a whole number, not '{value}'",
                    self.command
                ))
            })
            .map_err(Into::into)
    }

    /// Checks that a flag has no value.
    pub(super) fn flag(&self, name: &str, inline: Option<&str>) -> CliResult<()> {
        match inline {
            None => Ok(()),
            Some(_) => Err(crate::opt_err_fmt(format_args!(
                "weavon {}: option `{name}' doesn't allow an argument",
                self.command
            ))
            .into()),
        }
    }

    /// Returns the error for an unknown option, with a "did you mean?" hint.
    pub(super) fn unknown(&self, name: &str) -> Error {
        let mut message =
            weavon_data::concat5("weavon ", self.command, ": unknown option ", name, ".");
        if let Some(near) = name.strip_prefix("--").and_then(|long| {
            let mut known = self.known.split_ascii_whitespace();
            did_you_mean(long, known.clone()).or_else(|| known.find(|name| name.starts_with(long)))
        }) {
            message.push_str(&weavon_data::concat3("\nDid you mean '--", near, "'?"));
        }
        message.push_str(&weavon::ast::join_text!(
            "\nTry weavon ",
            self.command,
            " --help for more information."
        ));
        Error::Option(message.into_text())
    }

    /// Returns the error for an extra input.
    pub(super) fn extra(&self, input: &str) -> Error {
        crate::opt_err_fmt(format_args!(
            "weavon {}: unexpected argument '{input}'.\nTry weavon {} --help for more information.",
            self.command, self.command
        ))
    }
}
