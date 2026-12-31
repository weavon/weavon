use crate::Result;
use crate::lists::CollectVec as _;
use weavon::Host;

use super::args::{Arg, Args};
use crate::native::trust::{PathStyle, RecordState, Store, config_identity, trust_file};

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("trust", arguments);
    let (mut list, mut remove, mut file) = (false, false, None);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option("--list") => {
                args.flag()?;
                list = true;
            }
            Arg::Option("--remove") => {
                args.flag()?;
                remove = true;
            }
            Arg::Option(_) => return Err(args.unknown()),
            Arg::Positional(path) if file.is_none() => file = Some(path),
            Arg::Positional(path) => return Err(args.extra(path)),
        }
    }
    if list && (remove || file.is_some()) {
        return Err(opt_err!(
            "weavon trust: --list cannot be used with --remove or a file."
        ));
    }
    let mut native = weavon::NativeHost;
    let host = native.as_dyn();
    let store = Store::open(host).map_err(|message| opt_err!("weavon trust: {}", message))?;
    let cwd = host
        .working_directory()
        .map(|cwd| cwd.as_str().to_owned())
        .unwrap_or_default();
    if list {
        return show_records(&store, &cwd, host);
    }
    let path = match file {
        Some(path) => path.to_owned(),
        None => crate::native::config::discover(".", host).ok_or_else(|| {
            opt_err!("weavon trust: no weavon.yaml was found from this folder up to the folder with .git.")
        })?,
    };
    if remove {
        let key =
            config_identity(&path, host).unwrap_or_else(|_| PathStyle::HOST.absolute(&path, &cwd));
        let removed = store
            .remove(&key, host)
            .map_err(|message| opt_err!("weavon trust: {}", message))?;
        let display = shown(&key, &cwd, host);
        return if removed {
            write(&say!("Removed the trust of {}.\n", display))
        } else {
            Err(opt_err!("weavon trust: {} has no trust record.", display))
        };
    }
    let recorded =
        trust_file(&path, host).map_err(|message| opt_err!("weavon trust: {}", message))?;
    if recorded.stopped {
        crate::native::config::warn(cold!(
            "weavon trust stopped the search for Lua files at a limit. A script cannot load a Lua file that the record does not hold."
        ));
    }
    let mut text = weavon::ast::join_text!(
        "Trusted ",
        shown(&recorded.record.config.path, &cwd, host),
        "\n"
    );
    for script in &recorded.scripts {
        text.push_str(&weavon::ast::join_text!(
            "Script: ",
            shown(script, &cwd, host),
            "\n"
        ));
    }
    let scripts: Vec<&str> = recorded
        .record
        .scripts
        .iter()
        .map(|entry| entry.path.as_str())
        .collect_vec();
    for entry in &recorded.record.lua {
        if !scripts.contains(&entry.path.as_str()) {
            text.push_str(&weavon::ast::join_text!(
                "Lua file: ",
                shown(&entry.path, &cwd, host),
                "\n"
            ));
        }
    }
    if recorded.keys.is_empty() {
        text.push_str(cold!(
            "The file has only data settings, which apply without trust.\n"
        ));
    } else {
        text.push_str(&say!(
            "Settings that now apply: {}\n",
            recorded.keys.join(", ")
        ));
    }
    write(&text)
}

fn shown(path: &str, cwd: &str, host: &mut dyn Host) -> String {
    weavon::terminal_text(&PathStyle::HOST.shown_on(path, cwd, host)).into_owned()
}

fn show_records(store: &Store, cwd: &str, host: &mut dyn Host) -> Result<i32> {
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
        weavon_data::push3(
            &mut text,
            &shown(&record.config.path, cwd, host),
            state,
            "\n",
        );
    }
    if text.is_empty() {
        text.push_str(cold!("No file is trusted.\n"));
    }
    write(&text)
}

fn write(text: &str) -> Result<i32> {
    crate::write_output(text.as_bytes())?;
    Ok(0)
}
