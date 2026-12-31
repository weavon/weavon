//! The argument parser of the subcommands.
//!
//! An option is `--name`, `--name=VALUE`, `--name VALUE`, `-x`, `-xVALUE`
//! or `-x VALUE`. `--` ends the options, and `-` is standard input.

use crate::BoxError;
use crate::Result;
use weavon::did_you_mean;

/// One argument.
pub(super) enum Arg<'a> {
    /// The exact spelling used on the command line, such as `--from` or `-f`.
    Option(&'a str),
    /// An input.
    Positional(&'a str),
}

/// The arguments of one subcommand.
pub(super) struct Args<'a> {
    rest: std::slice::Iter<'a, String>,
    only_inputs: bool,
    name: &'a str,
    inline: Option<&'a str>,
    command: &'static str,
}

impl<'a> Args<'a> {
    #[inline(never)]
    pub(super) fn new(command: &'static str, args: &'a [String]) -> Self {
        Args {
            rest: args.iter(),
            only_inputs: false,
            name: "",
            inline: None,
            command,
        }
    }

    /// Returns the next argument.
    #[cold]
    #[inline(never)]
    pub(super) fn next_arg(&mut self) -> Option<Arg<'a>> {
        let arg = self.rest.next()?;
        if self.only_inputs || arg == "-" || !arg.starts_with('-') {
            return Some(Arg::Positional(arg));
        }
        if arg == "--" {
            self.only_inputs = true;
            return self.next_arg();
        }
        (self.name, self.inline) = if arg.starts_with("--") {
            arg.split_once('=')
                .map_or((arg.as_str(), None), |(name, value)| (name, Some(value)))
        } else {
            let end = arg.char_indices().nth(2).map_or(arg.len(), |(i, _)| i);
            let (name, tail) = arg.split_at(end);
            (name, (!tail.is_empty()).then_some(tail))
        };
        Some(Arg::Option(self.name))
    }

    pub(super) fn inline(&self) -> Option<&'a str> {
        self.inline
    }

    pub(super) fn text(&mut self) -> Result<&'a str> {
        self.inline()
            .or_else(|| self.rest.next().map(String::as_str))
            .ok_or_else(|| {
                opt_err!(
                    "weavon {}: option `{}' requires an argument",
                    self.command,
                    self.name
                )
            })
    }

    /// Returns the value of an option as a whole number.
    pub(super) fn number(&mut self) -> Result<usize> {
        let value = self.text()?;
        value.parse().map_err(|_| {
            opt_err!(
                "weavon {}: option `{}' needs a whole number, not '{}'",
                self.command,
                self.name,
                value
            )
        })
    }

    /// Checks that a flag has no value.
    pub(super) fn flag(&self) -> Result<()> {
        match self.inline() {
            None => Ok(()),
            Some(_) => Err(opt_err!(
                "weavon {}: option `{}' doesn't allow an argument",
                self.command,
                self.name
            )),
        }
    }

    /// Returns the error for an unknown option, with a "did you mean?" hint.
    #[cold]
    #[inline(never)]
    pub(super) fn unknown(&self) -> BoxError {
        let name = self.name;
        let mut message = say!("weavon {}: unknown option {}.", self.command, name);
        if let Some(near) = name.strip_prefix("--").and_then(|long| {
            let mut flags = super::topic(&weavon_data::concat2("flags +", self.command));
            if flags.is_empty() {
                flags = super::topic(&weavon_data::concat2("flags ", self.command));
            }
            let mut known = flags
                .split(' ')
                .filter_map(|flag| flag.strip_prefix("--"))
                .filter(|flag| *flag != long);
            let unique_prefix = (long.len() >= 2)
                .then(|| {
                    let mut matches = known.clone().filter(|flag| flag.starts_with(long));
                    let first = matches.next()?;
                    matches.next().is_none().then_some(first)
                })
                .flatten();
            unique_prefix
                .or_else(|| did_you_mean(long, known.clone()))
                .or_else(|| known.find(|flag| flag.starts_with(long)))
        }) {
            message.push_str(&say!("\nDid you mean '--{}'?", near));
        }
        message.push_str(&say!(
            "\nTry weavon {} --help for more information.",
            self.command
        ));
        crate::opt_err(&message)
    }

    /// Returns the error for an extra input.
    pub(super) fn extra(&self, input: &str) -> BoxError {
        opt_err!(
            "weavon {}: unexpected argument '{}'.\nTry weavon {} --help for more information.",
            self.command,
            input,
            self.command
        )
    }
}
