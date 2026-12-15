use super::*;
use ast_cache::RecordedReads;
use pipeline::SharedRead;

const MAX_OUTPUTS: usize = 16;

fn output_files(settings: &Settings) -> Vec<&str> {
    if settings.native.outputs.is_empty() {
        settings
            .output_file
            .as_deref()
            .filter(|path| *path != "-")
            .into_iter()
            .collect()
    } else {
        settings.native.outputs.iter().map(String::as_str).collect()
    }
}

fn local_inputs(inputs: &[String]) -> impl Iterator<Item = &str> {
    inputs
        .iter()
        .map(String::as_str)
        .filter(|input| *input != "-" && !is_http_url(input))
}

pub(super) fn check(settings: &Settings, inputs: &[String]) -> Result<()> {
    let outputs = &settings.native.outputs;
    if outputs.len() > MAX_OUTPUTS {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon: give {MAX_OUTPUTS} outputs or fewer with -o."
        )));
    }
    for (index, output) in outputs.iter().enumerate() {
        let problem = if output == "-" {
            "is standard output. Give a file name to each of more than one output."
        } else if settings.to.is_none() && format_from_extension(output).is_none() {
            "has an extension that names no format. Give a known extension, or give the format with -t."
        } else if outputs[..index]
            .iter()
            .any(|earlier| same_file(Path::new(earlier), Path::new(output)))
        {
            "is given two times."
        } else if local_inputs(inputs).any(|input| same_file(Path::new(input), Path::new(output))) {
            "is an input file."
        } else {
            continue;
        };
        return Err(crate::opt_err_fmt(format_args!(
            "weavon: the output {output} {problem}"
        )));
    }
    if !outputs.is_empty() && settings.native.loss_report.is_some() {
        return Err(crate::opt_err(
            "weavon: --loss-report needs one output. Give one -o.",
        ));
    }
    let Some(depfile) = &settings.native.depfile else {
        return Ok(());
    };
    let files = output_files(settings);
    if files.is_empty() {
        return Err(crate::opt_err(
            "weavon: --depfile needs an output file. Give -o FILE.",
        ));
    }
    if local_inputs(inputs)
        .chain(files.iter().copied())
        .any(|path| same_file(Path::new(depfile), Path::new(path)))
    {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon: --depfile {depfile} is an input or an output. Give the depfile another name."
        )));
    }
    files
        .iter()
        .try_for_each(|path| escape(path, &mut String::new()))
}

pub(super) fn convert_targets(
    settings: &Settings,
    inputs: &[String],
    data_dir: &str,
    context: &mut Context,
    process_exits: bool,
) -> Result<Converted> {
    let outputs = &settings.native.outputs;
    let mut shared = SharedRead::default();
    let mut converted = Vec::with_capacity(outputs.len());
    for (index, output) in outputs.iter().enumerate() {
        let mut target = settings.clone();
        target.native.outputs.clear();
        target.output_file = Some(output.clone());
        if target.from.is_none() {
            target.from.clone_from(&shared.from);
        }
        shared.last = index + 1 == outputs.len();
        let exits = process_exits && shared.last;
        context.state.output_file = Some(output.as_str().into());
        let captures = Captures {
            shared: Some(&mut shared),
            ..Captures::default()
        };
        let result = pipeline::convert_with_cache(
            &target, inputs, data_dir, context, captures, None, exits, false, None, None,
        )?;
        converted.push((output.clone(), result));
    }
    Ok(Converted::Targets(converted))
}

pub(super) fn write_depfile(
    depfile: &str,
    settings: &Settings,
    inputs: &[String],
    data_dir: &str,
    extra_data_dirs: &[weavon::Text],
    reads: &RecordedReads,
) -> Result<()> {
    use weavon::config::ScriptKind;
    let outputs = output_files(settings);
    let extra: Vec<String> = extra_data_dirs
        .iter()
        .map(|dir| dir.as_str().to_owned())
        .collect();
    let scripts: Vec<String> = settings
        .filters
        .iter()
        .filter_map(|filter| match filter {
            Filter::Lua(path) => Some((ScriptKind::LuaFilter, path)),
            Filter::Json(path) => Some((ScriptKind::JsonFilter, path)),
            Filter::Citeproc => None,
        })
        .chain(
            settings
                .from
                .iter()
                .chain(&settings.to)
                .filter(|name| formats::is_lua_script(name))
                .map(|name| (ScriptKind::Custom, name)),
        )
        .filter_map(|(kind, path)| {
            crate::filter::locate_script(kind, path, data_dir, &extra, &mut weavon::NativeHost)
        })
        .collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    let read: std::collections::BTreeSet<&str> = local_inputs(inputs)
        .chain(scripts.iter().map(String::as_str))
        .chain(reads.read_digests.keys().map(String::as_str))
        .filter(|path| Path::new(path).is_file())
        .map(|path| {
            Path::new(path)
                .strip_prefix(&cwd)
                .ok()
                .and_then(Path::to_str)
                .unwrap_or(path)
        })
        .filter(|path| !outputs.contains(path))
        .collect();
    let mut rule = String::new();
    for (index, path) in outputs.iter().enumerate() {
        if index > 0 {
            rule.push(' ');
        }
        escape(path, &mut rule)?;
    }
    rule.push(':');
    for path in read {
        rule.push(' ');
        escape(path, &mut rule)?;
    }
    rule.push('\n');
    crate::memory::child::record_output(Path::new(depfile));
    replace_atomically(depfile, rule.as_bytes())
}

/// Adds `path` to a Make rule with the escapes of GNU Make and Ninja.
fn escape(path: &str, rule: &mut String) -> Result<()> {
    for c in path.chars() {
        match c {
            '\0' | '\n' | '\r' => {
                return Err(crate::opt_err_fmt(format_args!(
                    "weavon: --depfile cannot hold the file name {path:?}, because a Make rule cannot hold a line break or a NUL character."
                )));
            }
            '$' => rule.push_str("$$"),
            ' ' | '\t' | '#' | ':' | '\\' => {
                rule.push('\\');
                rule.push(c);
            }
            c => rule.push(c),
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::escape;

    fn escaped(path: &str) -> weavon::Result<String> {
        let mut rule = String::new();
        escape(path, &mut rule).map(|()| rule)
    }

    #[test]
    fn a_path_gets_the_escapes_of_make() {
        assert_eq!(escaped("my doc.md").unwrap(), r"my\ doc.md");
        assert_eq!(escaped("cost$1.md").unwrap(), "cost$$1.md");
        assert_eq!(escaped("a#b:c\\d\te").unwrap(), "a\\#b\\:c\\\\d\\\te");
        assert_eq!(escaped("plain/dir.md").unwrap(), "plain/dir.md");
    }

    #[test]
    fn a_line_break_or_nul_in_a_path_is_an_error() {
        for path in ["a\nb.md", "a\rb.md", "a\0b.md"] {
            assert!(
                matches!(escaped(path), Err(weavon::Error::Option(_))),
                "{path:?}"
            );
        }
    }
}
