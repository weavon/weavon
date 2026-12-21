//! Path checks and the atomic file write of the batch.

use super::*;
use crate::CliResult;
use crate::settings::{VarJson, VarValue};
use weavon::config::{is_inline_css, names_css_file};
use weavon::shared::IntoText as _;

static ATOMIC_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Resolves `path` to a real canonical path even when trailing directories or
/// files do not exist yet, expanding symlinks (including dangling symlinks and
/// symlinked parent directories) left-to-right with a loop limit.
pub(in crate::subcommands) fn resolve_real_path(path: &Path) -> std::io::Result<PathBuf> {
    const MAX_SYMLINKS: usize = 40;
    enum OwnedComp {
        Root,
        Prefix(OsString),
        Parent,
        Normal(OsString),
    }

    fn push_components_front(path: &Path, queue: &mut VecDeque<OwnedComp>) {
        let mut items = Vec::new();
        for comp in path.components() {
            match comp {
                Component::Prefix(p) => items.push(OwnedComp::Prefix(p.as_os_str().to_os_string())),
                Component::RootDir => items.push(OwnedComp::Root),
                Component::CurDir => {}
                Component::ParentDir => items.push(OwnedComp::Parent),
                Component::Normal(seg) => items.push(OwnedComp::Normal(seg.to_os_string())),
            }
        }
        for item in items.into_iter().rev() {
            queue.push_front(item);
        }
    }

    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()?.join(path)
    };
    let mut queue = VecDeque::new();
    push_components_front(&abs, &mut queue);

    let mut resolved = PathBuf::new();
    let mut symlinks = 0usize;
    while let Some(comp) = queue.pop_front() {
        match comp {
            OwnedComp::Prefix(p) => resolved.push(p),
            OwnedComp::Root => resolved.push(std::path::MAIN_SEPARATOR_STR),
            OwnedComp::Parent => {
                resolved.pop();
            }
            OwnedComp::Normal(seg) => {
                resolved.push(&seg);
                match std::fs::symlink_metadata(&resolved) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        symlinks += 1;
                        if symlinks > MAX_SYMLINKS {
                            return Err(std::io::Error::new(
                                std::io::ErrorKind::InvalidInput,
                                weavon::ast::join_text!(
                                    path.display(),
                                    ": too many levels of symbolic links"
                                ),
                            ));
                        }
                        let target = std::fs::read_link(&resolved)?;
                        resolved.pop();
                        if target.is_absolute() {
                            resolved.clear();
                        }
                        push_components_front(&target, &mut queue);
                    }
                    Ok(_) => {}
                    Err(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
                        ) => {}
                    Err(err) => return Err(err),
                }
            }
        }
    }

    // Canonicalize the deepest existing ancestor so platform-specific path
    // normalization (e.g. case-insensitive filesystems) matches `canonicalize`.
    let mut tail = Vec::new();
    let mut ancestor = resolved.as_path();
    while !ancestor.as_os_str().is_empty() {
        if let Ok(canonical) = std::fs::canonicalize(ancestor) {
            let mut full = canonical;
            for part in tail.into_iter().rev() {
                full.push(part);
            }
            return Ok(full);
        }
        match (ancestor.file_name(), ancestor.parent()) {
            (Some(name), Some(parent)) if parent != ancestor => {
                tail.push(name.to_os_string());
                ancestor = parent;
            }
            _ => break,
        }
    }
    Ok(resolved)
}

pub(in crate::subcommands) fn ensure_within_root(
    canonical_root: &Path,
    candidate: &Path,
    label: &str,
    display: &str,
) -> Result<PathBuf> {
    if candidate.as_os_str().is_empty() {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon build: empty path for {label}."
        )));
    }
    let resolved = resolve_real_path(candidate)
        .map_err(|error| weavon::error::io_error(display, "canonicalize", &error))?;
    if !resolved.starts_with(canonical_root) {
        return Err(crate::opt_err_fmt(format_args!(
            "weavon build: {label} '{display}' resolves outside allowed root '{}'",
            canonical_root.display()
        )));
    }
    Ok(resolved)
}

/// Returns `true` for a URL that is not also the path of a local file. The
/// host opens each value that it cannot fetch as a local path.
fn is_remote(value: &str) -> bool {
    is_url_like(value) && !Path::new(value).exists()
}

/// Validates canonical project-root containment on all book inputs and resource
/// paths before any file read or write. Returns the canonical paths of all
/// inputs so `--clean` never removes source files.
pub(super) fn validate_book_input_paths(
    canonical_project_root: &Path,
    config: &ResolvedConfig,
    chapters: &[String],
    targets: &[TargetConfig],
) -> CliResult<Vec<PathBuf>> {
    let mut canonical_inputs = Vec::new();
    if let Some(cfg_path) = &config.config_path
        && let Ok(real) = resolve_real_path(Path::new(cfg_path))
    {
        canonical_inputs.push(real);
    }
    let mut check = |label: &str, path: &str| -> Result<()> {
        let path = ensure_within_root(canonical_project_root, Path::new(path), label, path)?;
        canonical_inputs.push(path);
        Ok(())
    };
    for ch in chapters {
        check("chapter", ch)?;
    }
    for bib in &config.bibliography {
        if !is_remote(bib) {
            check("bibliography", bib)?;
        }
    }
    if let Some(csl) = &config.csl
        && !is_remote(csl)
    {
        check("csl", csl)?;
    }
    for (src_label, css) in [
        ("metadata.pdf-css", config.metadata.get("pdf-css")),
        ("variables.pdf-css", config.variables.get("pdf-css")),
    ] {
        if let Some(css) = css
            && names_css_file(css)
        {
            check(src_label, css.trim())?;
        }
    }
    let mut check_files = |prefix: &str,
                           template: &Option<String>,
                           reference_doc: &Option<String>,
                           css: &[String],
                           syntax_definitions: &[String]|
     -> Result<()> {
        let mut check_each = |label: &str, paths: &[String]| -> Result<()> {
            for path in paths {
                check(&weavon_data::concat2(prefix, label), path)?;
            }
            Ok(())
        };
        check_each("template", template.as_slice())?;
        check_each("reference-doc", reference_doc.as_slice())?;
        for css in css {
            if !is_inline_css(css) && !is_remote(css) {
                check_each("css", std::slice::from_ref(css))?;
            }
        }
        check_each("syntax-definitions", syntax_definitions)
    };
    check_files(
        "",
        &config.template,
        &config.reference_doc,
        &config.css,
        &config.syntax_definitions,
    )?;
    for target in targets {
        check_files(
            &weavon_data::concat3("targets.", &target.format, "."),
            &target.template,
            &target.reference_doc,
            &target.css,
            &target.syntax_definitions,
        )?;
    }
    if let Some(out) = &config.output_file {
        ensure_within_root(canonical_project_root, Path::new(out), "output-file", out)?;
    }
    Ok(canonical_inputs)
}

pub(super) fn normalized_css<'a>(
    meta: &'a mut weavon::ast::Meta,
    key: &str,
) -> &'a mut [MetaValue] {
    let items = match meta.0.get_mut(key) {
        Some(MetaValue::MetaList(items)) => items.as_mut_slice(),
        Some(item) => std::slice::from_mut(item),
        None => &mut [],
    };
    for item in &mut *items {
        // A Windows path in the front matter has raw TeX, for example `\Users`.
        let css = weavon_pdf::embedded_font_meta_text(item);
        if stringify_meta(item).trim() != css.trim() {
            *item = MetaValue::MetaString(css.into_text());
        }
    }
    items
}

pub(super) fn metadata_css_key(format: &str) -> Option<&'static str> {
    match FormatId::from_name(format)? {
        FormatId::Pdf => Some("pdf-css"),
        FormatId::Epub | FormatId::Epub2 | FormatId::Epub3 => Some("css"),
        _ => None,
    }
}

pub(super) fn resolve_metadata_css(
    meta: &mut weavon::ast::Meta,
    key: &str,
    project_dir: &str,
    canonical_project_root: &Path,
) {
    let items = normalized_css(meta, key);
    if resolve_real_path(Path::new("")).is_ok_and(|folder| folder == canonical_project_root) {
        return;
    }
    for item in items {
        let css = stringify_meta(item);
        let css = css.trim();
        if css.is_empty() || is_url_like(css) || key != "css" && !names_css_file(css) {
            continue;
        }
        let path = Path::new(project_dir).join(css);
        let only_in_current_folder = !path.exists() && Path::new(css).exists();
        if !only_in_current_folder {
            *item = MetaValue::MetaString(path.to_string_lossy().into_owned().into_text());
        }
    }
}

pub(super) fn check_metadata_css(
    meta: &mut weavon::ast::Meta,
    key: &str,
    resource_path: &[weavon::ast::Text],
    project_root: &Path,
    asset_roots: &[PathBuf],
) -> Result<()> {
    for item in normalized_css(meta, key) {
        let css = stringify_meta(item);
        let css = css.trim();
        if key != "css" && !names_css_file(css) {
            continue;
        }
        for path in local_candidates(css, resource_path) {
            if let Ok(real) = path.canonicalize()
                && !asset_roots.iter().any(|root| real.starts_with(root))
            {
                ensure_within_root(project_root, &path, key, css)?;
            }
        }
    }
    Ok(())
}

fn local_candidates(name: &str, resource_path: &[weavon::ast::Text]) -> Vec<PathBuf> {
    let local = |url| weavon::local_resource(url, CompatMode::Native);
    let (whole, part) = (local(name), local(split_url_suffix(name).0));
    let names = [
        name,
        whole.path().unwrap_or(name),
        part.path().unwrap_or(name),
    ];
    let mut paths: Vec<PathBuf> = names.iter().map(PathBuf::from).collect();
    for folder in resource_path {
        for name in names {
            paths.push(Path::new(&**folder).join(name));
        }
    }
    paths
}

/// Permits the files in `roots` and in the data folders, and the files that
/// `--css`, `--reference-doc`, the EPUB options, `-M` and `-V` name.
pub(super) fn writer_read_policy(
    settings: &Settings,
    roots: &[&Path],
    context: &Context,
) -> weavon::CapabilityPolicy {
    let state = &context.state;
    let mut policy = weavon::CapabilityPolicy::deny_all();
    for root in roots {
        policy.read_roots.push(root.to_string_lossy().into_owned());
    }
    for folder in state.user_data_dir.iter().chain(&state.data_dirs) {
        if !folder.is_empty() {
            policy.read_roots.push(folder.to_string());
        }
    }
    let mut allow = |name: &str| {
        for path in local_candidates(name, &state.resource_path) {
            if path.is_file() {
                let path = path.to_string_lossy().into_owned();
                policy.allowed_read_files.insert(path);
            }
        }
    };
    for name in settings.css.iter().chain(&settings.epub_fonts) {
        allow(name);
    }
    for name in [
        &settings.reference_doc,
        &settings.epub_cover_image,
        &settings.epub_metadata,
    ] {
        allow(name.as_deref().unwrap_or_default());
    }
    for (_, value) in &settings.metadata {
        let values = match value {
            MetaValue::MetaList(items) => items.as_slice(),
            value => std::slice::from_ref(value),
        };
        for value in values {
            allow(&stringify_meta(value));
        }
    }
    for (_, value) in &settings.variables {
        let values = match value {
            VarValue::Text(text) => {
                allow(text);
                continue;
            }
            VarValue::Json(VarJson::Array(items)) => items.as_slice(),
            VarValue::Json(value) => std::slice::from_ref(value),
        };
        for value in values {
            if let VarJson::String(text) = value {
                allow(text);
            }
        }
    }
    policy
}

/// Writes `bytes` atomically via a unique sibling temp file and rename so a
/// failed or cancelled write never leaves a truncated output behind.
pub(in crate::subcommands) fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    std::fs::create_dir_all(parent).map_err(|error| {
        weavon::error::io_error(&parent.to_string_lossy(), "createDirectory", &error)
    })?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("weavon-out");
    let seq = ATOMIC_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".{name}.weavon-tmp-{}-{seq}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp)
        .map_err(|error| weavon::error::io_error(&tmp.to_string_lossy(), "withFile", &error))?;
    if let Err(error) = file.write_all(bytes).and_then(|()| file.flush()) {
        drop(file);
        let _ = std::fs::remove_file(&tmp);
        return Err(weavon::error::io_error(
            &path.to_string_lossy(),
            "withFile",
            &error,
        ));
    }
    drop(file);
    if let Err(error) = std::fs::rename(&tmp, path) {
        #[cfg(windows)]
        {
            if path.exists()
                && std::fs::remove_file(path).is_ok()
                && std::fs::rename(&tmp, path).is_ok()
            {
                return Ok(());
            }
        }
        let _ = std::fs::remove_file(&tmp);
        return Err(weavon::error::io_error(
            &path.to_string_lossy(),
            "renameFile",
            &error,
        ));
    }
    Ok(())
}
