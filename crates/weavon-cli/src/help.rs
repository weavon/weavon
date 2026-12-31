//! `weavon help [COMMAND | --all]` in native mode.

use crate::BoxError;
use crate::Result;
use std::fmt::Write as _;
use weavon::ast::json::JsonWriter;
use weavon::ast::slicing::SliceExt as _;
use weavon::error::pandoc_exit_codes;

use crate::cold_text::{LOCAL_AGENT_HELP, local};
#[cfg(feature = "server")]
use crate::write_native_server_help;
use crate::{info, licenses, native, subcommands, write_output, write_stdout_text};

pub(crate) fn run(arguments: &[String]) -> Result<i32> {
    let Some(first) = arguments.first().map(String::as_str) else {
        write_stdout_text(&info::native_help())?;
        return Ok(0);
    };
    let path = arguments.join(" ");
    let topic = match first {
        "licenses" | "licences" => first,
        _ => path.as_str(),
    };
    if topic == "agent" {
        write_output(local(LOCAL_AGENT_HELP).as_bytes())?;
        return Ok(0);
    }
    if matches!(topic, "exit-codes" | "codes" | "exits") {
        let mut out = String::new();
        for_each_exit_code(|name, code| {
            let _ = writeln!(out, "{code} {name}");
        });
        out.push_str(&say!(
            "\nOther errors give the code of their kind in Pandoc {}, as with --compat=pandoc.\n",
            weavon::PANDOC_VERSION
        ));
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
        write_stdout_text(cold!("Usage: weavon help [COMMAND | agent | --all]\n\n"))?;
        write_stdout_text(&info::native_help())?;
        return Ok(0);
    }
    if matches!(topic, "licenses" | "licences") {
        return licenses::run(arguments.at(1..));
    }
    #[cfg(feature = "server")]
    if matches!(topic, "server" | "serve") {
        write_native_server_help("weavon")?;
        return Ok(0);
    }
    if let Some(text) = page(topic) {
        write_output(text.as_bytes())?;
        return Ok(0);
    }
    Err(unknown(topic))
}

fn unknown(topic: &str) -> BoxError {
    let hint = native::hints::subcommand_hint(topic)
        .map(|near| say!("\nhint: did you mean 'weavon help {}'?", near))
        .unwrap_or_else(|| {
            cold!("\nhint: run 'weavon --help' to list available commands").to_owned()
        });
    opt_err!("error: unknown command '{}'{}", topic, hint)
}

const EXIT_CODES_TABLE: &str =
    "ok:0\tusage:6\tinput:1\toutput:1\tpermission:1\tcheck:1\tpartial:1\tcancelled:4\trefused:4";

fn for_each_exit_code(mut emit: impl FnMut(&str, i32)) {
    for entry in EXIT_CODES_TABLE.split('\t') {
        if let Some((name, code)) = entry.split_once(':') {
            emit(name, code.parse().unwrap_or(0));
        }
    }
    emit("limit", weavon::memory::MEMORY_EXIT_CODE);
    emit("internal", 62);
}

pub(crate) fn json(topic: Option<&str>) -> Result<i32> {
    let mut w = JsonWriter::new();
    let requested = topic.map(subcommands::legacy_name);
    let mut found = topic.is_none_or(|name| {
        matches!(name, "agent" | "exit-codes" | "exits" | "codes") || page(name).is_some()
    });
    w.object(|w| {
        w.field_usize("schema_version", 1)
            .field_str("version", weavon::WEAVON_VERSION);
        w.field("commands", |w| {
            w.array(|w| {
                let mut emit = |name: &str| {
                    let get = |key| subcommands::topic(&weavon_data::concat2(key, name));
                    let arguments = get("args ");
                    if arguments.is_empty() {
                        return;
                    }
                    found = true;
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("name", name)
                                .field_str("summary", get("summary "))
                                .field_str("usage", subcommands::topic(name).trim_end())
                                .field_raw("arguments", arguments);
                            w.field("options", |w| {
                                w.array(|w| {
                                    for flag in get("flags ").split(' ') {
                                        w.item_str(flag);
                                    }
                                });
                            });
                            w.field_raw("examples", get("example "));
                        });
                    });
                };
                if let Some(name) = requested {
                    emit(name);
                } else {
                    for name in subcommands::topic("legacy").split(' ') {
                        emit(name);
                    }
                }
            });
        });
        w.field("tree", |w| {
            w.array(|w| {
                for line in subcommands::topic("tree").lines() {
                    let mut fields = line.split('\t');
                    let (
                        Some(id),
                        Some(path),
                        Some(group),
                        Some(min_args),
                        Some(arguments),
                        Some(schema),
                        Some(mcp),
                        Some(effect),
                        Some(flags_key),
                    ) = (
                        fields.next(),
                        fields.next(),
                        fields.next(),
                        fields.next(),
                        fields.next(),
                        fields.next(),
                        fields.next(),
                        fields.next(),
                        fields.next(),
                    )
                    else {
                        continue;
                    };
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("arguments", arguments)
                                .field_str("effect", effect)
                                .field_str("group", group)
                                .field_i64("id", id.parse().unwrap_or(0))
                                .field_str("json_schema", schema)
                                .field_str("mcp", mcp)
                                .field_i64("min_args", min_args.parse().unwrap_or(0))
                                .field("options", |w| {
                                    w.array(|w| {
                                        if !flags_key.is_empty() {
                                            for flag in subcommands::topic(&weavon_data::concat2(
                                                "flags ", flags_key,
                                            ))
                                            .split_whitespace()
                                            {
                                                w.item_str(flag);
                                            }
                                        }
                                    });
                                })
                                .field_str("path", path);
                        });
                    });
                }
            });
        });
        w.field("exit_codes", |w| {
            w.object(|w| {
                for_each_exit_code(|name, code| {
                    w.field_i64(name, code.into());
                });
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
    write_output(text.as_bytes())?;
    Ok(0)
}

fn page(name: &str) -> Option<&'static str> {
    if "args \texample \tsummary \tflags \tschema \treceipt \tallowed "
        .split('\t')
        .any(|s| name.starts_with(s))
        || weavon::ast::is_name!(
            name,
            "legacy"
                | "paths"
                | "choices"
                | "tree"
                | "screen"
                | "pdfinfo"
                | "noedit"
                | "noindex"
                | "native-options"
        )
    {
        return None;
    }
    let text = subcommands::topic(name);
    let text = if text.is_empty() {
        subcommands::topic(subcommands::legacy_name(name))
    } else {
        text
    };
    (!text.is_empty()).then_some(text)
}
