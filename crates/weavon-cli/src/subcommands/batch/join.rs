//! `weavon build INPUT... -o FILE`, which joins the inputs into one file.

use super::*;

/// Joins the inputs into the file of `-o`, which `option` gives. One input is
/// a plain conversion that also finds the images in the folder of the input.
#[cold]
#[inline(never)]
pub(super) fn run(
    option: &str,
    arguments: &[String],
    cli: &BookCli,
    loaded: Option<crate::native::config::Loaded>,
    canonical_project_root: &Path,
) -> Result<i32> {
    let folder_option = [
        ("--output-dir", cli.output_dir.is_some()),
        ("--clean-output", cli.clean_output),
        ("--force", cli.force),
    ];
    if let Some((folder, _)) = folder_option.iter().find(|(_, given)| *given) {
        return Err(opt_err!(
            "weavon build: '{}' names one output file, but {} is for an output folder.\nhint: use '-o FILE' to join the inputs into one file, or '--output-dir DIR' to write one file for each input.",
            option,
            folder
        ));
    }
    let project = crate::native::config::ProjectConfig::Loaded(loaded.map(Box::new));
    let run = crate::native_settings("weavon", arguments, project, weavon::NativeHost.as_dyn())?;
    let (mut settings, positional, paths) = match run {
        crate::NativeRun::Exit(code) => return Ok(code),
        crate::NativeRun::Convert(settings, positional, paths) => (settings, positional, paths),
    };
    validate_project_paths(canonical_project_root, &paths)?;
    let inputs = crate::convert::input_files(&settings, positional.clone());
    if inputs.is_empty() {
        return Err(opt_err!(
            "weavon build: '{}' names one output file, so the build needs the INPUT files to join.\nhint: use 'weavon build INPUT... -o FILE' to join files, or '--output-dir DIR' to choose the output folder of a project.",
            option
        ));
    }
    if inputs.len() > 1 {
        settings.native.join = Some(crate::convert::JoinInputs {
            default_from: match cli.from {
                Some(_) => None,
                None => settings.from.take(),
            },
        });
    } else if let Some(input) = inputs.first()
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
