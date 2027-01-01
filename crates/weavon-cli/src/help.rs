//! `weavon help [COMMAND | --all]` in native mode.

use crate::BoxError;
use crate::Result;
use weavon::ast::json::JsonWriter;
use weavon::ast::slicing::SliceExt as _;
use weavon::error::pandoc_exit_codes;

use crate::cold_text::{LOCAL_AGENT_HELP, local};
#[cfg(feature = "server")]
use crate::write_native_server_help;
use crate::{info, licenses, native, subcommands, write_output, write_stdout_text};

#[inline(never)]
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
        for (name, code) in exit_codes() {
            weavon_data::push_i64(&mut out, i64::from(code));
            weavon_data::push_slices(&mut out, &[" ", name, "\n"]);
        }
        out.push_str(&say!(
            "\nOther errors give the code of their kind in Pandoc {}, as with --compat=pandoc.\n",
            weavon::PANDOC_VERSION
        ));
        for (name, code) in pandoc_exit_codes() {
            weavon_data::push_i64(&mut out, i64::from(code));
            weavon_data::push_slices(&mut out, &[" ", name, "\n"]);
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

#[inline(never)]
fn unknown(topic: &str) -> BoxError {
    let hint = native::hints::subcommand_hint(topic)
        .map(|near| say!("\nhint: did you mean 'weavon help {}'?", near))
        .unwrap_or_else(|| {
            cold!("\nhint: run 'weavon --help' to list available commands").to_owned()
        });
    opt_err!("error: unknown command '{}'{}", topic, hint)
}

const EXIT_CODE_NAMES: &str =
    "ok usage input output permission check partial cancelled refused limit internal";
const EXIT_CODE_VALUES: [i32; 11] = [
    0,
    6,
    1,
    1,
    1,
    1,
    1,
    4,
    4,
    weavon::memory::MEMORY_EXIT_CODE,
    62,
];

fn exit_codes() -> impl Iterator<Item = (&'static str, i32)> {
    EXIT_CODE_NAMES.split(' ').zip(EXIT_CODE_VALUES)
}

#[inline(never)]
pub(crate) fn json(topic: Option<&str>) -> Result<i32> {
    let mut w = JsonWriter::new();
    let requested = topic.map(subcommands::legacy_name);
    let mut found = topic.is_none_or(|name| {
        matches!(name, "agent" | "exit-codes" | "exits" | "codes") || page(name).is_some()
    });
    w.object(|w| {
        w.field_str("schema", "weavon.help")
            .field_usize("schema_version", 1)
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
                    let schemas = fields.next().unwrap_or_default();
                    w.item(|w| {
                        w.object(|w| {
                            w.field_str("arguments", arguments)
                                .field_str("effect", effect)
                                .field_str("group", group)
                                .field_i64("id", id.parse().unwrap_or(0))
                                .field_str("json_schema", schema);
                            if !schemas.is_empty() {
                                w.field("json_schemas", |w| {
                                    w.object(|w| {
                                        for entry in schemas.split(' ') {
                                            if let Some((format, name)) = entry.split_once('=') {
                                                w.field_str(format, name);
                                            }
                                        }
                                    });
                                });
                            }
                            w.field_str("mcp", mcp)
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
                for (name, code) in exit_codes() {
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
    write_output(text.as_bytes())?;
    Ok(0)
}

#[inline(never)]
fn page(name: &str) -> Option<&'static str> {
    if [
        "args ", "example ", "summary ", "flags ", "schema ", "receipt ", "allowed ",
    ]
    .iter()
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
