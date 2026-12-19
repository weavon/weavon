//! `weavon help [COMMAND | --all]` in native mode.

use std::borrow::Cow;
use std::fmt::Write as _;
use weavon::ast::json::JsonWriter;
use weavon::ast::slicing::SliceExt as _;
use weavon::error::pandoc_exit_codes;
use weavon::shared::IntoText;
use weavon::{Error, Result};

use crate::cold_text::{LOCAL_CONVERT_HELP, local};
#[cfg(feature = "server")]
use crate::write_native_server_help;
use crate::{info, licenses, native, subcommands, write_stdout, write_stdout_text};

pub(crate) fn run(arguments: &[String]) -> Result<i32> {
    let Some(topic) = arguments.first().map(String::as_str) else {
        write_stdout_text(&info::native_help())?;
        return Ok(0);
    };
    if topic == "exit-codes" {
        let mut out = String::new();
        for &(name, code) in EXIT_CODES {
            let _ = writeln!(out, "{code} {name}");
        }
        let _ = writeln!(
            out,
            "\nOther errors give the code of their kind in Pandoc {}, as with --compat=pandoc.",
            weavon::PANDOC_VERSION
        );
        for (name, code) in pandoc_exit_codes() {
            let _ = writeln!(out, "{code} {name}");
        }
        write_stdout_text(&out)?;
        return Ok(0);
    }
    if matches!(topic, "--all" | "all") {
        write_stdout_text(&info::native_help_all())?;
        return Ok(0);
    }
    if weavon::ast::is_name!(topic, "help" | "-h" | "--help") {
        write_stdout_text("Usage: weavon help [COMMAND | --all]\n\n")?;
        write_stdout_text(&info::native_help())?;
        return Ok(0);
    }
    if matches!(topic, "licenses" | "licences") {
        return licenses::run(arguments.at(1..));
    }
    if topic == "version" {
        write_stdout(
            b"Usage: weavon version\n\nPrints the Weavon version, features, and default user data directory.\nIf a regular file named 'version' exists in the current directory, weavon converts that file instead.\nUse 'weavon --version' to always print the version.\n",
        )?;
        return Ok(0);
    }
    if topic == "convert" {
        write_stdout(local(LOCAL_CONVERT_HELP).as_bytes())?;
        return Ok(0);
    }
    #[cfg(feature = "server")]
    if matches!(topic, "server" | "serve") {
        write_native_server_help("weavon")?;
        return Ok(0);
    }
    if let Some(command) = subcommands::Subcommand::from_name(topic)
        .or_else(|| subcommands::Subcommand::from_alias(topic).map(|(command, _)| command))
    {
        write_stdout(command.usage().as_bytes())?;
        return Ok(0);
    }
    Err(unknown(topic))
}

fn unknown(topic: &str) -> Error {
    let hint = native::hints::subcommand_hint(topic)
        .map(|near| weavon_data::concat3("\nhint: did you mean 'weavon help ", near, "'?"))
        .unwrap_or_else(|| "\nhint: run 'weavon --help' to list available commands".to_owned());
    Error::Option(weavon_data::concat4("error: unknown command '", topic, "'", &hint).into_text())
}

const EXIT_CODES: &[(&str, i32)] = &[
    ("ok", 0),
    ("usage", 6),
    ("input", 1),
    ("output", 1),
    ("permission", 1),
    ("check", 1),
    ("partial", 1),
    ("cancelled", 4),
    ("refused", 4),
    ("limit", weavon::memory::MEMORY_EXIT_CODE),
    ("internal", 62),
];

pub(crate) fn json(topic: Option<&str>) -> Result<i32> {
    let mut w = JsonWriter::new();
    let mut found = topic.is_none() || topic == Some("exit-codes");
    w.object(|w| {
        w.field_usize("schema_version", 1)
            .field_str("version", weavon::WEAVON_VERSION);
        w.field("commands", |w| {
            w.array(|w| {
                info::commands(&mut |_, name, summary| {
                    if topic.is_none_or(|requested| requested == name) {
                        found = true;
                        command(w, name, summary);
                    }
                });
                if let Some(hidden) = topic
                    .and_then(|word| {
                        subcommands::Subcommand::from_name(word).or_else(|| {
                            subcommands::Subcommand::from_alias(word).map(|(command, _)| command)
                        })
                    })
                    .filter(|_| !found)
                {
                    found = true;
                    command(w, hidden.name(), hidden.summary());
                }
            });
        });
        w.field("exit_codes", |w| {
            w.object(|w| {
                for &(name, code) in EXIT_CODES {
                    w.field_i64(name, code.into());
                }
                w.field_str("pandoc_version", weavon::PANDOC_VERSION);
                w.field("pandoc", |w| {
                    w.object(|w| {
                        for (name, code) in pandoc_exit_codes() {
                            w.field_i64(name, code.into());
                        }
                    });
                });
            });
        });
    });
    if !found {
        return Err(unknown(topic.unwrap_or_default()));
    }
    let mut text = w.into_string();
    text.push('\n');
    write_stdout(text.as_bytes())?;
    Ok(0)
}

/// Returns the usage text of a command word, or an empty text for another
/// word.
pub(crate) fn usage(word: &str) -> Cow<'static, str> {
    use weavon_data::cold;
    match word {
        "convert" => local(LOCAL_CONVERT_HELP).into(),
        "server" | "serve" => cold::get(cold::CLI_LIB_NATIVE_SERVER_HELP).into(),
        _ => subcommands::Subcommand::from_name(word)
            .or_else(|| subcommands::Subcommand::from_alias(word).map(|(command, _)| command))
            .map(subcommands::Subcommand::usage)
            .unwrap_or_default(),
    }
}

/// These options print a text and stop, so `build` and `watch` do not list
/// them.
const INFORMATION: &str = "--bash-completion --completion --help-all --list-extensions \
     --list-highlight-languages --list-highlight-styles --list-input-formats \
     --list-output-formats --print-default-data-file --print-default-template -D \
     --print-highlight-style --version -v";

/// Returns the conversion options that a command refuses.
fn refused(command: &str) -> &'static str {
    match command {
        "build" => "-o --output --depfile --map --envelope --loss-report-file",
        "watch" => "--output-dir --depfile --jobs -j",
        _ => "",
    }
}

fn command(w: &mut JsonWriter, name: &str, summary: &str) {
    use weavon_data::cold;
    let usage = usage(name);
    let (arguments, example) = cold::lookup(cold::CLI_EXAMPLES, name)
        .and_then(|s| s.split_once('\t'))
        .unwrap_or_default();
    w.item(|w| {
        w.object(|w| {
            w.field_str("name", name)
                .field_str("summary", summary)
                .field_str("usage", usage.trim_end());
            w.field("arguments", |w| {
                w.array(|w| {
                    for arg in arguments.split_ascii_whitespace() {
                        w.item_str(arg);
                    }
                });
            });
            w.field("options", |w| {
                w.array(|w| {
                    let mut flags = ["--json", "--error-format", "--help", "--compat"]
                        .map(|flag| (flag, false))
                        .to_vec();
                    collect_flags(&mut flags, &usage);
                    let own = flags.len();
                    let all;
                    if matches!(name, "convert" | "build" | "watch") {
                        all = crate::opts::help_text();
                        collect_flags(&mut flags, &all);
                        collect_flags(
                            &mut flags,
                            local(crate::cold_text::LOCAL_NATIVE_OPTIONS_HELP),
                        );
                    }
                    let hidden = |flag| {
                        name != "convert"
                            && [INFORMATION, refused(name)]
                                .iter()
                                .any(|list| list.split(' ').any(|option| option == flag))
                    };
                    for (at, (flag, _)) in flags.into_iter().enumerate() {
                        if at < own || !hidden(flag) {
                            w.item_str(flag);
                        }
                    }
                });
            });
            w.field("examples", |w| {
                w.array(|w| {
                    w.item_str(&format!("weavon {name} {example}"));
                });
            });
        });
    });
}

/// Returns whether the argument after `arg` is the value of `arg` in the
/// command with the usage text `usage`.
pub(crate) fn takes_value(usage: &str, arg: &str) -> bool {
    let mut flags = Vec::new();
    collect_flags(&mut flags, usage);
    flags
        .iter()
        .find(|(flag, _)| *flag == arg)
        .map_or_else(|| crate::opts::requires_value(arg), |(_, value)| *value)
}

/// Adds each option that a help text lists, with `true` when the option
/// takes a value. An option that one line shows without a value takes none.
fn collect_flags<'a>(flags: &mut Vec<(&'a str, bool)>, text: &'a str) {
    for line in text.lines() {
        let entry = line.trim_start();
        if !entry.starts_with(['-', '['])
            && !entry.starts_with("Usage:")
            && !entry.starts_with("weavon ")
            && line.len() - entry.len() != 2
        {
            continue;
        }
        let options = if entry.starts_with('-') && !entry.starts_with("--") {
            entry
        } else {
            entry.split_once("  ").map_or(entry, |(options, _)| options)
        };
        let in_flag = |b: &u8| b.is_ascii_alphanumeric() || *b == b'-';
        for (at, _) in options.match_indices('-') {
            if at > 0 && !matches!(options.as_bytes()[at - 1], b' ' | b'[' | b'(' | b'`') {
                continue;
            }
            let end = at + options[at..].bytes().take_while(in_flag).count();
            let (flag, mut rest) = (&options[at..end], &options[end..]);
            // `--FIELD` stands for an option name.
            if matches!(
                flag.as_bytes(),
                b"-" | b"--" | [b'-', b'-', b'A'..=b'Z', ..]
            ) {
                continue;
            }
            while let Some(next) = rest.strip_prefix(", -") {
                rest = next.trim_start_matches(|c: char| c.is_ascii_alphanumeric() || c == '-');
            }
            let value = rest.starts_with('=')
                || rest
                    .strip_prefix(' ')
                    .is_some_and(|word| word.starts_with(|c: char| c.is_ascii_alphanumeric()));
            match flags.iter_mut().find(|(known, _)| *known == flag) {
                Some(known) => known.1 &= value,
                None => flags.push((flag, value)),
            }
        }
    }
}
