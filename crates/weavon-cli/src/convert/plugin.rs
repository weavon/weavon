use crate::Result;
use crate::lists::CollectVec as _;
use weavon::ast::Pandoc;
use weavon::shared::IntoText;
use weavon::{CompatMode, Context, FormatSpec, LogMessage, formats};

use super::input::{append, extension_of, input_path};
use crate::pack_loader::{Plugin, Wanted};
use crate::settings::Settings;

#[cold]
#[inline(never)]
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
    for input in inputs {
        let path = input_path(input, mode);
        let source = context
            .host()
            .open_regular_file(&path, max_bytes)
            .map_err(|error| {
                crate::native::hints::io_error_for_mode(mode, &path, "withBinaryFile", &error)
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

pub(super) fn plugin_for_inputs(
    inputs: &[String],
    context: &mut Context,
) -> Result<Option<Plugin>> {
    let extensions: Vec<String> = inputs
        .iter()
        .filter_map(|path| extension_of(path).strip_prefix('.').map(str::to_owned))
        .filter(|extension| !extension.is_empty())
        .collect_vec();
    if extensions.is_empty() {
        return Ok(None);
    }
    find(&Wanted::ExtensionsWithoutDot(&extensions), context)
}

pub(super) fn plugin_for_format(
    from: &str,
    from_spec: &FormatSpec,
    context: &mut Context,
) -> Result<Option<Plugin>> {
    let name = from_spec.name.as_str();
    if formats::is_lua_script(name) || formats::reader_with_mode(name, CompatMode::Native).is_some()
    {
        return Ok(None);
    }
    find(&Wanted::FormatSpec(from), context)
}

fn find(wanted: &Wanted<'_>, context: &mut Context) -> Result<Option<Plugin>> {
    let (plugin, warnings) = Plugin::find(wanted)?;
    for warning in warnings {
        context.report(LogMessage::ScriptingWarning(warning.into_text(), None));
    }
    Ok(plugin)
}
