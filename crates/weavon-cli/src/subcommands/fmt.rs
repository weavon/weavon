//! `weavon fmt`: the Markdown formatter (ADR 34 item 9).
//!
//! The formatter always compares the tree of its output with the tree of
//! the input, and it refuses to give output that changes the document.

use crate::Result;
use weavon::WrapOption;
use weavon::fmt::{FmtOptions, format_markdown};

use super::args::{Arg, Args};
use super::document::{
    check_output_file, is_stdin, native_context, read_bytes, write_regular_output,
};

const KNOWN: &str = "check write columns wrap help";

#[inline(never)]
pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("fmt", KNOWN, arguments);
    let mut options = FmtOptions::default();
    let (mut check, mut write) = (false, false);
    let mut inputs = Vec::new();
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Option(name, value) => weavon::ast::match_name! { name,
                "--check" => {
                    args.flag(name, value)?;
                    check = true;
                },
                "-w" | "--write" => {
                    args.flag(name, value)?;
                    write = true;
                },
                "--columns" => {
                    options.columns = args.number(name, value)?;
                    if options.columns == 0 {
                        return Err(crate::opt_err("Use a --columns width of 1 or more."));
                    }
                },
                "--wrap" => {
                    let value = args.text(name, value)?;
                    options.wrap = weavon::ast::match_name! { value,
                        "preserve" => WrapOption::WrapPreserve,
                        "auto" => WrapOption::WrapAuto,
                        "none" => WrapOption::WrapNone,
                        _ => {
                            return Err(crate::opt_err_fmt(format_args!(
                                "weavon fmt: unknown --wrap value '{value}'. The values are preserve, auto and none."
                            )));
                        }
                    };
                },
                _ => return Err(args.unknown(name)),
            },
            Arg::Positional(path) => inputs.push(path),
        }
    }
    options.verify_ast = true;
    if inputs.is_empty() {
        inputs.push("-".to_owned());
    }
    if write && !check {
        for input in inputs.iter().filter(|input| !is_stdin(Some(input))) {
            check_output_file(input, "--write takes")?;
        }
    }
    let mut needs_change = false;
    for input in &inputs {
        let path = Some(input.as_str());
        let in_place = write && !check && !is_stdin(path);
        let source = String::from_utf8(read_bytes(path, &mut native_context())?).map_err(|e| {
            crate::convert::utf8_decoding_error(input, e.as_bytes(), e.utf8_error())
        })?;
        let result = format_markdown(&source, &options, &mut native_context())?;
        let name = if is_stdin(path) { "<stdin>" } else { input };
        if check {
            if result.changed {
                needs_change = true;
                crate::write_stdout(
                    weavon_data::concat3("would reformat ", name, "\n").as_bytes(),
                )?;
            }
        } else if in_place {
            if result.changed {
                write_regular_output(path, result.formatted.as_bytes(), "--write takes")?;
            }
        } else {
            crate::write_stdout(result.formatted.as_bytes())?;
        }
    }
    Ok(i32::from(check && needs_change))
}
