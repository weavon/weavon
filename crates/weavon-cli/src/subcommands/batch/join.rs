//! `weavon build INPUT... -o FILE`, which joins the inputs into one file.

use super::*;

/// Joins the inputs into the file of `-o`, which `option` gives. One input is
/// a plain conversion that also finds the images in the folder of the input.
pub(super) fn run(
    option: &str,
    arguments: &[String],
    cli: &BookCli,
    loaded: Option<crate::native::config::Loaded>,
) -> Result<i32> {
    let folder_option = [
        ("--output-dir", cli.output_dir.is_some()),
        ("--clean-output", cli.clean_output),
        ("--force", cli.force),
    ];
    if let Some((folder, _)) = folder_option.iter().find(|(_, given)| *given) {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon build: '{option}' names one output file, but {folder} is for an output folder.\nhint: use '-o FILE' to join the inputs into one file, or '--output-dir DIR' to write one file for each input."
        )));
    }
    let project = crate::native::config::ProjectConfig::Loaded(loaded.map(Box::new));
    let run = crate::native_settings("weavon", arguments, project, weavon::NativeHost.as_dyn())?;
    let (mut settings, positional) = match run {
        crate::NativeRun::Exit(code) => return Ok(code),
        crate::NativeRun::Convert(settings, positional) => (settings, positional),
    };
    let inputs = settings.input_files.as_ref().map_or(0, Vec::len) + positional.len();
    if inputs == 0 {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon build: '{option}' names one output file, so the build needs the INPUT files to join.\nhint: use 'weavon build INPUT... -o FILE' to join files, or '--output-dir DIR' to choose the output folder of a project."
        )));
    }
    if inputs > 1 {
        settings.native.join = Some(crate::convert::JoinInputs {
            default_from: match cli.from {
                Some(_) => None,
                None => settings.from.take(),
            },
        });
    } else if let Some(input) = settings
        .input_files
        .iter()
        .flatten()
        .chain(&positional)
        .next()
        && !crate::convert::is_http_url(input)
    {
        let folder = crate::native::config::parent_folder(input);
        settings.add_resource_path(vec![folder]);
    }
    crate::subcommands::extract::use_installed_ocr();
    settings.native.json = cli.json;
    crate::convert::native_steps::set_machine_format(settings.native.diagnostics);
    crate::convert::run_native(settings, positional)
}
