use crate::BoxError;
use crate::Result;

const SWITCHES: [&str; 2] = ["--in-place", "--flatten"];

const REPEATS: [&str; 3] = ["--set", "--term", "--rect"];

pub(super) struct Flags<'a> {
    pub(super) files: Vec<&'a str>,
    given: Vec<(&'static str, Option<&'a str>)>,
}

pub(super) fn usage() -> BoxError {
    crate::opt_err(crate::subcommands::Subcommand::Pdf.usage())
}

impl<'a> Flags<'a> {
    #[cold]
    #[inline(never)]
    pub(super) fn parse(args: &'a [String], command: &str) -> Result<Self> {
        let allowed = super::super::topic(&weavon_data::concat2("allowed pdf ", command));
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
            let name = allowed
                .split(' ')
                .find(|&name| name == key)
                .ok_or_else(|| opt_err!("This command has no option {}.", key))?;
            if flags.on(name) && !REPEATS.contains(&name) {
                return Err(opt_err!("Give {} one time.", name));
            }
            let value = if SWITCHES.contains(&name) {
                if inline.is_some() {
                    return Err(opt_err!("{} takes no value.", name));
                }
                None
            } else {
                let value = inline.or_else(|| args.next()).filter(|v| !v.is_empty());
                Some(value.ok_or_else(|| opt_err!("{} needs a value.", name))?)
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
