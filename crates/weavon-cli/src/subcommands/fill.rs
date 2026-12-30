//! File handling shared by the fill command and its aliases.
use super::args::{Arg, Args};
use super::document::{read_input, refuse_output_over_input, write_new_output};
use crate::Result;

pub(crate) fn run(arguments: &[String]) -> Result<i32> {
    let mut args = Args::new("fill", arguments);
    let (mut input, mut data, mut output, mut dry, mut flatten) = (None, None, None, false, false);
    let mut sets: Vec<(String, String)> = Vec::new();
    while let Some(arg) = args.next_arg() {
        match arg {
            Arg::Positional(s) if input.is_none() => input = Some(s),
            Arg::Positional(s) if data.is_none() => data = Some(s),
            Arg::Positional(s) => return Err(args.extra(s)),
            Arg::Option(name) => match name {
                "-d" | "--data" if data.is_none() => data = Some(args.text()?),
                "-o" | "--output" if output.is_none() => output = Some(args.text()?),
                "--dry-run" => {
                    args.flag()?;
                    dry = true;
                }
                "--flatten" => {
                    args.flag()?;
                    flatten = true;
                }
                "--set" => {
                    let pair = args.text()?;
                    let (key, val) = pair
                        .split_once('=')
                        .filter(|(k, _)| !k.is_empty())
                        .ok_or_else(|| opt_err!("Use --set NAME=VALUE."))?;
                    sets.push((key.to_owned(), val.to_owned()));
                }
                _ => return Err(args.unknown()),
            },
        }
    }
    let Some(input) = input else {
        return Err(opt_err!("Give a template and a JSON answer file."));
    };
    let path = std::path::Path::new(input);
    let default = path.with_extension(format!(
        "filled.{}",
        path.extension().unwrap_or_default().to_string_lossy()
    ));
    let output = output.or_else(|| default.to_str());
    refuse_output_over_input(input, output)?;
    if let Some(data_path) = data {
        refuse_output_over_input(data_path, output)?;
    }
    let bytes = read_input(input, false)?;
    let answers_text = match data {
        Some(data_path) => {
            let answers = read_input(data_path, false)?;
            Some(String::from_utf8(answers).map_err(|_| opt_err!("Use UTF-8 for the answers."))?)
        }
        None => None,
    };
    let (filled, receipt) = {
        #[cfg(feature = "pdf-edit")]
        if bytes.starts_with(b"%PDF-") {
            if answers_text.is_none() && sets.is_empty() && !flatten {
                return Err(opt_err!("Give a template and a JSON answer file."));
            }
            weavon::fill::stage_pdf(
                input,
                &bytes,
                answers_text.as_deref(),
                &sets,
                flatten,
                super::pdf::font::covering,
                |e| super::pdf::edit::font_advice(e),
            )?
        } else {
            if flatten || !sets.is_empty() {
                return Err(opt_err!("--flatten and --set apply to PDF forms only."));
            }
            let Some(text) = answers_text.as_deref() else {
                return Err(opt_err!("Give a template and a JSON answer file."));
            };
            weavon::fill::stage(input, &bytes, text)?
        }
        #[cfg(not(feature = "pdf-edit"))]
        {
            if flatten || !sets.is_empty() {
                return Err(opt_err!("--flatten and --set apply to PDF forms only."));
            }
            let Some(text) = answers_text.as_deref() else {
                return Err(opt_err!("Give a template and a JSON answer file."));
            };
            weavon::fill::stage(input, &bytes, text)?
        }
    };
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

pub(crate) fn remedy(args: &[String]) -> Result<i32> {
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
