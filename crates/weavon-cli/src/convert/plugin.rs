use weavon::ast::Pandoc;
use weavon::{CompatMode, Context, FormatSpec, Result, formats};

use super::input::{append, extension_of};
use crate::pack_loader::{Plugin, Wanted};
use crate::settings::Settings;

pub(super) fn read_files_with_plugin(
    plugin: &Plugin,
    inputs: &[String],
    settings: &Settings,
    context: &mut Context,
) -> Result<Pandoc> {
    super::read_sandbox_named_files(settings, context)?;
    let mode = context.compat_mode();
    let max_bytes = context.limits.max_input_size;
    let mut combined = Pandoc::default();
    for path in inputs {
        let source = context
            .host()
            .open_regular_file(path, max_bytes)
            .map_err(|error| {
                crate::native::hints::io_error_for_mode(mode, path, "withBinaryFile", &error)
            })?;
        append(&mut combined, plugin.read(&*source, context)?);
    }
    Ok(combined)
}

pub(super) fn are_local_files(inputs: &[String]) -> bool {
    !inputs.is_empty()
        && !inputs
            .iter()
            .any(|path| path == "-" || super::is_http_url(path))
}

pub(super) fn plugin_for_inputs(inputs: &[String]) -> Result<Option<Plugin>> {
    for path in inputs {
        let extension = extension_of(path);
        let Some(extension) = extension.strip_prefix('.').filter(|text| !text.is_empty()) else {
            continue;
        };
        let plugin = Plugin::find(&Wanted::Extension(extension))?;
        if plugin.is_some() {
            return Ok(plugin);
        }
    }
    Ok(None)
}

pub(super) fn plugin_for_format(from: &str, from_spec: &FormatSpec) -> Result<Option<Plugin>> {
    let name = from_spec.name.as_str();
    if formats::is_lua_script(name) || formats::reader_with_mode(name, CompatMode::Native).is_some()
    {
        return Ok(None);
    }
    Plugin::find(&Wanted::Format(from))
}
