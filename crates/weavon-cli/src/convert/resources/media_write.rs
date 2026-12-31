use std::collections::HashMap;
use std::path::{Path, is_separator};

use weavon::shared::IntoText;
use weavon::{Context, LogMessage};

use super::sandbox_host;
use crate::Result;
use crate::convert::{input_path, is_http_url, output, same_file, write_error};
use crate::lists::CollectVec as _;
use crate::settings::Settings;

/// Writes each entry of `context.media` under `dir` and returns the new
/// target of each media key and each image URL.
#[cold]
#[inline(never)]
pub(super) fn write_media_entries(
    dir: &str,
    url_to_key: HashMap<String, String>,
    settings: &Settings,
    mut staged: Option<&mut Vec<output::StagedMedia>>,
    context: &mut Context,
) -> Result<HashMap<String, String>> {
    let entries: Vec<(String, weavon::MediaItem)> = context
        .media
        .iter()
        .map(|(k, v)| (k.to_string(), v.clone()))
        .collect_vec();
    let clean_dir = dir.trim_end_matches(is_separator);
    let mut rewrites: HashMap<String, String> = HashMap::new();

    for (key, item) in entries {
        let safe_key = weavon_archive::media::sanitize_media_path(&key, &item.contents);
        let ast_target = if clean_dir.is_empty() {
            weavon_data::concat2("/", &safe_key)
        } else {
            weavon_data::concat3(clean_dir, "/", &safe_key)
        };
        let log_target = ast_target.strip_prefix("./").unwrap_or(ast_target.as_str());
        context.report(LogMessage::Extracting(log_target.into_text()));
        if staged.is_some() && context.media.get(&ast_target).is_none() {
            context.media.insert(ast_target.clone(), item.clone());
        }
        if let Some(staged) = staged.as_deref_mut() {
            output::write_media(Some(staged), dir, &safe_key, item.contents, context)
        } else {
            write_extracted_media(dir, &safe_key, &item.contents, settings, context)
        }
        .map_err(|err| write_error(&ast_target, "withBinaryFile", &err))?;
        rewrites.insert(key, ast_target.clone());
        rewrites.insert(safe_key.into_string(), ast_target);
    }

    for (orig_url, key) in url_to_key {
        if let Some(target) = rewrites.get(&key).cloned() {
            rewrites.insert(orig_url, target);
        }
    }
    Ok(rewrites)
}

#[cold]
#[inline(never)]
fn write_extracted_media(
    dir: &str,
    rel_path: &str,
    contents: &[u8],
    settings: &Settings,
    context: &mut Context,
) -> std::io::Result<()> {
    crate::memory::child::record_output(&Path::new(dir).join(rel_path));
    match context.host().write_media_file(dir, rel_path, contents) {
        Ok(()) => Ok(()),
        Err(error)
            if error.kind() == std::io::ErrorKind::AlreadyExists
                && context.compat_mode().is_compat()
                && remove_replaceable_compat_media(dir, rel_path, settings, context) =>
        {
            context.host().write_media_file(dir, rel_path, contents)
        }
        Err(error) => Err(error),
    }
}

fn is_input_media_target(dir: &str, rel_path: &str, context: &Context) -> bool {
    let target = Path::new(dir).join(rel_path);
    let mode = context.compat_mode();
    context.state.input_files.iter().any(|input| {
        let raw = input.as_str();
        if raw == "-" || is_http_url(raw) {
            return false;
        }
        let path = input_path(raw, mode);
        same_file(&weavon::os_path::decode(&path), &target)
    })
}

#[cold]
#[inline(never)]
fn remove_replaceable_compat_media(
    dir: &str,
    rel_path: &str,
    settings: &Settings,
    context: &mut Context,
) -> bool {
    if is_input_media_target(dir, rel_path, context) {
        return false;
    }
    let Ok(pinned) = weavon::PinnedRoot::new(Path::new(dir)) else {
        return false;
    };
    if settings.sandbox || context.host().is_sandboxed() {
        let Ok(base) =
            sandbox_host::sandbox_media_write_root(dir, settings.native.current_folder_only)
        else {
            return false;
        };
        if base == "." {
            let Ok(cwd) = std::env::current_dir().and_then(|path| path.canonicalize()) else {
                return false;
            };
            if !pinned.path().starts_with(&cwd) {
                return false;
            }
        }
    }
    let (parent_rel, filename) = match rel_path.rsplit_once('/') {
        Some((parent, name)) => (parent, name),
        None => ("", rel_path),
    };
    let folder_path = if parent_rel.is_empty() {
        pinned.path().to_path_buf()
    } else {
        pinned.path().join(parent_rel)
    };
    let Ok(folder) = pinned.open_folder(&folder_path) else {
        return false;
    };
    let Ok(file) = folder.open_file(filename.as_ref()) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if meta.nlink() != 1 {
            return false;
        }
    }
    drop(file);
    folder.remove_file(filename.as_ref()).is_ok()
}
