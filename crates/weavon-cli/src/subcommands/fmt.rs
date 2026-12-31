//! `weavon fmt`: the Markdown formatter (ADR 34 item 9).
//!
//! The formatter always compares the tree of its output with the tree of
//! the input, and it refuses to give output that changes the document.

use crate::Result;
use weavon::WrapOption;
use weavon::ast::json::JsonWriter;
use weavon::fmt::{FmtOptions, format_markdown};

use super::args::{Arg, Args};
use super::document::{
    check_output_file, is_stdin, native_context, read_bytes, write_regular_output,
};

#[inline(never)]
pub(super) fn run(arguments: &[String], json: bool) -> Result<i32> {
    let mut args = Args::new("fmt", arguments);
    let mut options = FmtOptions::default();
    let (mut check, mut write) = (false, false);
    let mut inputs = Vec::new();
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name) => weavon::ast::match_name! { name,
                "--check" => {
                    args.flag()?;
                    check = true;
                },
                "-w" | "--write" => {
                    args.flag()?;
                    write = true;
                },
                "--columns" => {
                    options.columns = args.number()?;
                    if options.columns == 0 {
                        return Err(opt_err!("Use a --columns width of 1 or more."));
                    }
                },
                "--wrap" => {
                    let value = args.text()?;
                    options.wrap = weavon::ast::match_name! { value,
                        "preserve" => WrapOption::WrapPreserve,
                        "auto" => WrapOption::WrapAuto,
                        "none" => WrapOption::WrapNone,
                        _ => {
                            return Err(opt_err!("weavon fmt: unknown --wrap value '{}'. The values are preserve, auto and none.", value));
                        }
                    };
                },
                _ => return Err(args.unknown()),
            },
            Arg::Positional(path) => inputs.push(path),
        }
    }
    options.verify_ast = true;
    if inputs.is_empty() {
        inputs.push("-");
    }
    if write && !check {
        for input in inputs.iter().filter(|input| !is_stdin(Some(input))) {
            check_output_file(input, "--write takes")?;
        }
    }
    let mut report = JsonWriter::new();
    let mut needs_change = false;
    if json {
        report.try_object(|w| {
            w.field_str("schema", super::topic("schema edit format"))
                .field_str("schema_version", "1.0");
            w.try_field("files", |w| {
                w.try_array(|w| {
                    format_inputs(inputs, &options, write, check, &mut needs_change, Some(w))
                })?;
                Ok::<_, crate::BoxError>(())
            })?;
            Ok::<_, crate::BoxError>(())
        })?;
        crate::write_output((report.into_string() + "\n").as_bytes())?;
    } else {
        format_inputs(inputs, &options, write, check, &mut needs_change, None)?;
    }
    Ok(i32::from(check && needs_change))
}

#[cold]
#[inline(never)]
fn format_inputs(
    inputs: Vec<&str>,
    options: &FmtOptions,
    write: bool,
    check: bool,
    needs_change: &mut bool,
    mut report: Option<&mut JsonWriter>,
) -> Result<()> {
    for input in inputs {
        let path = Some(input);
        let in_place = write && !check && !is_stdin(path);
        let source = String::from_utf8(read_bytes(path, &mut native_context())?).map_err(|e| {
            crate::convert::utf8_decoding_error(input, e.as_bytes(), e.utf8_error())
        })?;
        let result = format_markdown(&source, options, &mut native_context())?;
        let name = if is_stdin(path) { "<stdin>" } else { input };
        *needs_change |= result.changed;
        if in_place && result.changed {
            write_regular_output(path, result.formatted.as_bytes(), "--write takes")?;
        }
        if let Some(w) = report.as_deref_mut() {
            w.item(|w| {
                w.object(|w| {
                    w.field_str("input", name)
                        .field_bool("changed", result.changed);
                    if !in_place && !check {
                        w.field_str("formatted", &result.formatted);
                    }
                });
            });
        } else if check && result.changed {
            crate::write_output(say!("would reformat {}\n", name).as_bytes())?;
        } else if !check && !in_place {
            crate::write_output(result.formatted.as_bytes())?;
        }
    }
    Ok(())
}
