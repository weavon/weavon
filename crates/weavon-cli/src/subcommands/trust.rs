use weavon::{Host, Result};

use super::args::{Arg, Args};
use crate::native::trust::{PathStyle, RecordState, Store, config_identity, trust_file};

pub(super) const USAGE: &str = "\
Usage: weavon trust [FILE]
       weavon trust --list
       weavon trust --remove [FILE]

Records that you trust a weavon.yaml file and the scripts that it names.
Its filters, scripts, paths and other settings that need trust apply while
the file and each script stay as recorded. Without FILE, Weavon uses the
weavon.yaml that a conversion in this folder finds.

Options:
      --list      Show each trusted file.
      --remove    Remove the trust of the file.
  -h, --help      Show this text.
";

const KNOWN: &str = "help list remove";

pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("trust", KNOWN, arguments);
    let (mut list, mut remove, mut file) = (false, false, None);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name, value) if name == "--list" => {
                args.flag(&name, value)?;
                list = true;
            }
            Arg::Option(name, value) if name == "--remove" => {
                args.flag(&name, value)?;
                remove = true;
            }
            Arg::Option(name, _) => return Err(args.unknown(&name)),
            Arg::Positional(path) if file.is_none() => file = Some(path),
            Arg::Positional(path) => return Err(args.extra(&path)),
        }
    }
    if list && (remove || file.is_some()) {
        return Err(crate::opt_err(
            "weavon trust: --list cannot be used with --remove or a file.",
        ));
    }
    let mut host = weavon::NativeHost;
    let store = Store::open(&mut host)
        .map_err(|message| crate::opt_err_fmt(format_args!("weavon trust: {message}")))?;
    let cwd = host
        .working_directory()
        .map(|cwd| cwd.as_str().to_owned())
        .unwrap_or_default();
    let shown = |path: &str| PathStyle::HOST.shown(path, &cwd);
    if list {
        return show_records(&store, &shown, &mut host);
    }
    let path = match file {
        Some(path) => path,
        None => crate::native::config::discover(".", &mut host).ok_or_else(|| {
            crate::opt_err(
                "weavon trust: no weavon.yaml was found from this folder up to the folder with .git.",
            )
        })?,
    };
    if remove {
        let key = config_identity(&path, &mut host)
            .unwrap_or_else(|_| PathStyle::HOST.absolute(&path, &cwd));
        let removed = store
            .remove(&key, &mut host)
            .map_err(|message| crate::opt_err_fmt(format_args!("weavon trust: {message}")))?;
        return if removed {
            write(&format!("Removed the trust of {}.\n", shown(&key)))
        } else {
            Err(crate::opt_err_fmt(format_args!(
                "weavon trust: {} has no trust record.",
                shown(&key)
            )))
        };
    }
    let recorded = trust_file(&path, &mut host)
        .map_err(|message| crate::opt_err_fmt(format_args!("weavon trust: {message}")))?;
    if recorded.stopped {
        crate::native::config::warn(
            "weavon trust stopped the search for Lua files at a limit. A script cannot load a Lua file that the record does not hold.",
        );
    }
    let mut text = format!("Trusted {}\n", shown(&recorded.record.config.path));
    for script in &recorded.scripts {
        text.push_str(&format!("Script: {}\n", shown(script)));
    }
    let scripts: Vec<&str> = recorded
        .record
        .scripts
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    for entry in &recorded.record.lua {
        if !scripts.contains(&entry.path.as_str()) {
            text.push_str(&format!("Lua file: {}\n", shown(&entry.path)));
        }
    }
    if recorded.keys.is_empty() {
        text.push_str("The file has only data settings, which apply without trust.\n");
    } else {
        text.push_str(&format!(
            "Settings that now apply: {}\n",
            recorded.keys.join(", ")
        ));
    }
    write(&text)
}

fn show_records(store: &Store, shown: &dyn Fn(&str) -> String, host: &mut dyn Host) -> Result<i32> {
    let mut text = String::new();
    for found in store.all(host) {
        let record = match found {
            Ok(record) => record,
            Err(message) => {
                crate::native::config::warn(&message);
                continue;
            }
        };
        let state = match record.state(host) {
            RecordState::Missing => "  (missing)",
            RecordState::Changed => "  (changed)",
            RecordState::Same => "",
        };
        text.push_str(&format!("{}{state}\n", shown(&record.config.path)));
    }
    if text.is_empty() {
        text.push_str("No file is trusted.\n");
    }
    write(&text)
}

fn write(text: &str) -> Result<i32> {
    crate::write_stdout(text.as_bytes())?;
    Ok(0)
}
