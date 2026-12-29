//! File handling shared by the fill command and its aliases.
use super::args::{Arg, Args};
use super::document::{read_input, refuse_output_over_input, write_new_output};
use crate::Result;

pub(super) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("fill", const { text_id!("data output dry-run") }, arguments);
    let (mut input, mut data, mut output, mut dry) = (None, None, None, false);
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(s) if input.is_none() => input = Some(s),
            Arg::Positional(s) if data.is_none() => data = Some(s),
            Arg::Positional(s) => return Err(args.extra(s)),
            Arg::Option(name, value) => match name {
                "-d" | "--data" if data.is_none() => data = Some(args.text(name, value)?),
                "-o" | "--output" if output.is_none() => output = Some(args.text(name, value)?),
                "--dry-run" => {
                    args.flag(name, value)?;
                    dry = true;
                }
                _ => return Err(args.unknown(name)),
            },
        }
    }
    let (Some(input), Some(data)) = (input, data) else {
        return Err(opt_err!("Give a template and a JSON answer file."));
    };
    let path = std::path::Path::new(input);
    let default = path.with_extension(format!(
        "filled.{}",
        path.extension().unwrap_or_default().to_string_lossy()
    ));
    let output = output.or_else(|| default.to_str());
    refuse_output_over_input(input, output)?;
    refuse_output_over_input(data, output)?;
    let bytes = read_input(input, false)?;
    let answers = read_input(data, false)?;
    let text = std::str::from_utf8(&answers).map_err(|_| opt_err!("Use UTF-8 for the answers."))?;
    let (filled, receipt) = weavon::fill::stage(input, &bytes, text)?;
    if dry && let Some(receipt) = receipt {
        super::document::note(&receipt);
    }
    if !dry {
        let path =
            output.ok_or_else(|| opt_err!("Give a new output path with -o, or use --dry-run."))?;
        write_new_output(path, &filled)?;
    }
    Ok(0)
}

pub(super) fn remedy(args: &[String]) -> Result<i32> {
    let Some(input) = args
        .first()
        .filter(|x| x.to_ascii_lowercase().ends_with(".pdf"))
    else {
        return Err(opt_err!("fix access requires a PDF."));
    };
    if !read_input(input, false)?.starts_with(b"%PDF-") {
        return Err(opt_err!("fix access requires a PDF."));
    }
    Err(app_err!("PDF access repair requires the press pack."))
}
