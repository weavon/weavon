//! Path checks of the batch.

use super::*;
use crate::Result;
use crate::native::config::ProjectPaths;
use weavon::LocalResource;
use weavon::config::{is_inline_css, names_css_file};
use weavon::os_path::decode;
use weavon::shared::{IntoText as _, is_data_uri};

/// Resolves `path` to a real canonical path even when trailing directories or
/// files do not exist yet, expanding symlinks (including dangling symlinks and
/// symlinked parent directories) left-to-right with a loop limit.
#[cold]
#[inline(never)]
pub(in crate::subcommands) fn resolve_real_path(path: &Path) -> std::io::Result<PathBuf> {
    const MAX_SYMLINKS: usize = 40;
    enum OwnedComp {
        Root,
        Prefix(OsString),
        Parent,
        Normal(OsString),
    }

    #[cold]
    #[inline(never)]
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
                                say!("{}: too many levels of symbolic links", display: path.display()),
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

#[cold]
#[inline(never)]
pub(in crate::subcommands) fn ensure_within_root(
    canonical_root: &Path,
    candidate: &Path,
    label: &str,
    display: &str,
) -> Result<PathBuf> {
    if candidate.as_os_str().is_empty() {
        return Err(opt_err!("weavon build: empty path for {}.", label));
    }
    let resolved = resolve_real_path(candidate)
        .map_err(|error| crate::io_error(display, "canonicalize", &error))?;
    if !resolved.starts_with(canonical_root) {
        return Err(opt_err!(
            "weavon build: {} '{}' resolves outside allowed root '{}'",
            display: label,
            display,
            canonical_root.display()
        ));
    }
    Ok(resolved)
}

/// Returns `true` for a URL that is not also the path of a local file. The
/// host opens each value that it cannot fetch as a local path.
pub(super) fn is_remote(value: &str) -> bool {
    (is_url_like(value) || is_data_uri(value)) && !Path::new(value).exists()
}

fn not_a_project_file(label: &str, value: &str) -> crate::BoxError {
    opt_err!(
        "weavon build: {} '{}' does not name a file in the project folder.",
        label,
        value
    )
}

/// Checks a resource of a book, which can also be a `file:` URI.
fn ensure_book_resource(canonical_root: &Path, label: &str, value: &str) -> Result<PathBuf> {
    if let LocalResource::FileUri { path, .. } = weavon::local_resource(value, CompatMode::Native) {
        return ensure_within_root(canonical_root, &decode(&path), label, value);
    }
    ensure_project_file(canonical_root, label, value)
}

fn check_project_file_name(label: &str, value: &str) -> Result<()> {
    if value == "-"
        || is_url_like(value)
        || is_data_uri(value)
        || !matches!(
            weavon::local_resource(value, CompatMode::Native),
            LocalResource::Path(_)
        )
    {
        return Err(not_a_project_file(label, value));
    }
    Ok(())
}

/// Checks an input, a cover or a font of `weavon.yaml`, which cannot be a URI.
pub(super) fn ensure_project_file(
    canonical_root: &Path,
    label: &str,
    value: &str,
) -> Result<PathBuf> {
    check_project_file_name(label, value)?;
    ensure_within_root(canonical_root, &decode(value), label, value)
}

/// Checks the EPUB cover and fonts of a project file. The EPUB writer also
/// decodes `%XX` in a name, and it reads a `data:` URI without a file.
#[cold]
#[inline(never)]
fn ensure_epub_assets(
    canonical_root: &Path,
    cover: Option<&str>,
    fonts: &[String],
) -> Result<Vec<PathBuf>> {
    let mut files = Vec::new();
    let covers = cover.into_iter().map(|cover| ("epub-cover-image", cover));
    let fonts = fonts.iter().map(|font| ("epub-fonts", font.as_str()));
    for (label, value) in covers.chain(fonts) {
        if is_data_uri(value) {
            continue;
        }
        files.push(ensure_project_file(canonical_root, label, value)?);
        for path in crate::convert::local_candidates(value, &[]) {
            if !path.as_os_str().is_empty() {
                files.push(ensure_within_root(canonical_root, &path, label, value)?);
            }
        }
    }
    Ok(files)
}

/// Checks the paths of `weavon.yaml` for a build without targets.
pub(super) fn validate_project_paths(canonical_root: &Path, paths: &ProjectPaths) -> Result<()> {
    for input in &paths.inputs {
        check_project_file_name("input-files", input)?;
        let folder = input.contains(['*', '?']).then(|| split_glob(input).0);
        let path = folder.as_deref().unwrap_or(input);
        ensure_within_root(canonical_root, &decode(path), "input-files", input)?;
    }
    let cover = paths.epub_cover_image.as_deref();
    ensure_epub_assets(canonical_root, cover, &paths.epub_fonts)?;
    Ok(())
}

/// Validates canonical project-root containment on all book inputs and resource
/// paths before any file read or write. Returns the canonical paths of all
/// inputs so `--clean` never removes source files.
#[cold]
#[inline(never)]
pub(super) fn validate_book_input_paths(
    canonical_project_root: &Path,
    extended: &ExtendedConfig,
    chapters: &[String],
    targets: &[TargetConfig],
) -> Result<Vec<PathBuf>> {
    let config = &extended.base;
    let mut canonical_inputs = Vec::new();
    if let Some(cfg_path) = &config.config_path
        && let Ok(real) = resolve_real_path(Path::new(cfg_path))
    {
        canonical_inputs.push(real);
    }
    for chapter in chapters {
        let path = ensure_project_file(canonical_project_root, "chapter", chapter)?;
        canonical_inputs.push(path);
    }
    canonical_inputs.extend(ensure_epub_assets(
        canonical_project_root,
        extended.epub_cover_image.as_deref(),
        &extended.epub_fonts,
    )?);
    let mut check = |label: &str, path: &str| -> Result<()> {
        canonical_inputs.push(ensure_book_resource(canonical_project_root, label, path)?);
        Ok(())
    };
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
            && !is_remote(css.trim())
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

#[cold]
#[inline(never)]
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

#[cold]
#[inline(never)]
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

#[cold]
#[inline(never)]
pub(super) fn check_metadata_css(
    meta: &mut weavon::ast::Meta,
    key: &str,
    resource_path: &[weavon::ast::Text],
    roots: &[&Path],
) -> Result<()> {
    for item in normalized_css(meta, key) {
        let css = stringify_meta(item);
        let css = css.trim();
        if key != "css" && !names_css_file(css) {
            continue;
        }
        for path in crate::convert::local_candidates(css, resource_path) {
            if let Ok(real) = path.canonicalize()
                && !roots.iter().any(|root| real.starts_with(root))
                && let Some(root) = roots.first()
            {
                ensure_within_root(root, &path, key, css)?;
            }
        }
    }
    Ok(())
}
