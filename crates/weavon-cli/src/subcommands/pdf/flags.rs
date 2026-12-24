use crate::BoxError;
use crate::Result;
use weavon::Error;

use super::USAGE;

const SWITCHES: [&str; 2] = ["--in-place", "--flatten"];

const REPEATS: [&str; 3] = ["--set", "--term", "--rect"];

pub(super) struct Flags<'a> {
    pub(super) files: Vec<&'a str>,
    given: Vec<(&'static str, Option<&'a str>)>,
}

pub(super) fn usage() -> BoxError {
    Error::Option(USAGE.into()).into()
}

pub(super) fn bad(message: std::fmt::Arguments<'_>) -> BoxError {
    Error::Option(message.to_string().into()).into()
}

impl<'a> Flags<'a> {
    pub(super) fn parse(args: &'a [String], allowed: &[&'static str]) -> Result<Self> {
        let mut args = args.iter().map(String::as_str);
        let mut flags = Flags {
            files: Vec::new(),
            given: Vec::new(),
        };
        while let Some(arg) = args.next() {
            if arg == "--" {
                flags.files.extend(args);
                break;
            }
            if !arg.starts_with('-') || arg.parse::<f64>().is_ok() {
                flags.files.push(arg);
                continue;
            }
            let (key, inline) = arg
                .split_once('=')
                .map_or((arg, None), |(k, v)| (k, Some(v)));
            let key = if key == "-o" { "--output" } else { key };
            let &name = allowed
                .iter()
                .find(|&&name| name == key)
                .ok_or_else(|| bad(format_args!("This command has no option {key}.")))?;
            if flags.on(name) && !REPEATS.contains(&name) {
                return Err(bad(format_args!("Give {name} one time.")));
            }
            let value = if SWITCHES.contains(&name) {
                if inline.is_some() {
                    return Err(bad(format_args!("{name} takes no value.")));
                }
                None
            } else {
                let value = inline.or_else(|| args.next()).filter(|v| !v.is_empty());
                Some(value.ok_or_else(|| bad(format_args!("{name} needs a value.")))?)
            };
            flags.given.push((name, value));
        }
        Ok(flags)
    }

    pub(super) fn one(&self, name: &str) -> Option<&'a str> {
        self.all(name).next()
    }

    pub(super) fn all(&self, name: &str) -> impl Iterator<Item = &'a str> {
        self.given
            .iter()
            .filter(move |(n, _)| *n == name)
            .filter_map(|(_, value)| *value)
    }

    pub(super) fn on(&self, name: &str) -> bool {
        self.given.iter().any(|(n, _)| *n == name)
    }
}
