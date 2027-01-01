//! The search for the input files of a batch, with globs, the folder walk and relative paths.

use super::*;

/// Returns an absolute path with no `.` or `..` parts and `/` separators.
#[cold]
#[inline(never)]
pub(super) fn lexical_path(path: &str) -> Vec<String> {
    let path = Path::new(path);
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut parts: Vec<String> = Vec::new();
    for component in absolute.components() {
        match component {
            std::path::Component::ParentDir => {
                parts.pop();
            }
            std::path::Component::Normal(part) => {
                parts.push(weavon::os_path::encode(part).into_owned())
            }
            _ => {}
        }
    }
    parts
}

/// Returns the path of each file below the longest common folder of the
/// files, for example `sub1/x.md` and `sub2/x.md` for the inputs
/// `docs/sub1/x.md` and `docs/sub2/x.md`.
#[cold]
#[inline(never)]
pub(super) fn relative_paths(files: &[(usize, String)]) -> Vec<String> {
    let paths: Vec<Vec<String>> = files
        .iter()
        .map(|(_, input)| lexical_path(input))
        .collect_vec();
    let common = paths.first().map_or(0, |first| {
        let folder = first.at(..first.len().saturating_sub(1));
        paths.iter().fold(folder.len(), |count, path| {
            folder
                .iter()
                .zip(path.iter().take(path.len().saturating_sub(1)))
                .take(count)
                .take_while(|(a, b)| a == b)
                .count()
        })
    });
    paths
        .iter()
        .map(|path| path.get(common..).unwrap_or_default().join("/"))
        .collect_vec()
}

pub(super) fn join(base: &str, relative: &str) -> String {
    if base.is_empty() || base == "." {
        relative.to_owned()
    } else {
        weavon_data::concat3(base.trim_end_matches('/'), "/", relative)
    }
}

pub(super) fn has_document_extension(relative: &str) -> bool {
    file_extension(relative).is_some_and(|extension| {
        let ext = extension.to_ascii_lowercase();
        is_document_extension(&ext)
            || weavon::ast::is_name!(
                ext.as_str(),
                "ics" | "vcf" | "vtt" | "webvtt" | "srt" | "ods" | "odp" | "fods" | "fodp"
            )
    })
}

pub(super) fn file_extension(relative: &str) -> Option<&str> {
    let name = relative.rsplit('/').next().unwrap_or(relative);
    name.rsplit_once('.').map(|(_, extension)| extension)
}

/// Splits a glob pattern into the folder before the first wildcard and the
/// pattern after it.
#[cold]
#[inline(never)]
pub(super) fn split_glob(input: &str) -> (String, String) {
    let parts: Vec<&str> = input.split('/').collect_vec();
    let first = parts
        .iter()
        .position(|part| part.contains(['*', '?']))
        .unwrap_or(parts.len());
    let base = parts[..first].join("/");
    let base = if base.is_empty() && input.starts_with('/') {
        "/".to_owned()
    } else if base.is_empty() {
        ".".to_owned()
    } else {
        base
    };
    (base, parts.at(first..).join("/"))
}

/// Marks a generated output directory so subsequent `weavon build .` walks
/// skip it instead of re-converting generated outputs. Never marks the
/// current working directory or project root.
pub(super) fn mark_weavon_output_dir(output_root: &Path, project_root: Option<&Path>) {
    let cwd_real = std::env::current_dir()
        .ok()
        .and_then(|cwd| resolve_real_path(&cwd).ok());
    if cwd_real.as_deref() == Some(output_root) || project_root == Some(output_root) {
        return;
    }
    if output_root.is_dir() {
        let _ = write_state(&output_root.join(MARKER_FILE), MARKER_TEXT.as_bytes());
    }
}

/// Adds the relative paths of files below `root` to `found` in order.
/// Hidden entries, the output folder, common build folders (`dist`, `target`,
/// `node_modules`), folders marked as earlier Weavon output directories, and
/// links to folders are skipped. Under `--sandbox`, file links stay inside
/// `root` and a symlinked `root` pointing outside the working folder is
/// skipped; otherwise file links stay in the working folder or `root`.
pub(super) fn walk(root: &Path, prefix: &str, skip: Option<&Path>, found: &mut Vec<String>) {
    walk_with_sandbox(root, prefix, skip, found, crate::sandbox_walk_active());
}

#[cold]
#[inline(never)]
fn walk_with_sandbox(
    root: &Path,
    prefix: &str,
    skip: Option<&Path>,
    found: &mut Vec<String>,
    sandbox: bool,
) {
    let Ok(source) = root.canonicalize() else {
        return;
    };
    let cwd = std::env::current_dir()
        .and_then(|dir| dir.canonicalize())
        .ok();
    if sandbox {
        if cwd.as_deref().is_none_or(|dir| !source.starts_with(dir)) && path_has_symlink(root) {
            return;
        }
        walk_dir(root, prefix, skip, found, &source);
        return;
    }
    let boundary = cwd.filter(|dir| source.starts_with(dir)).unwrap_or(source);
    walk_dir(root, prefix, skip, found, &boundary);
}

#[cold]
#[inline(never)]
fn path_has_symlink(path: &Path) -> bool {
    let mut current = PathBuf::new();
    let mut after_root = false;
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => current.push(prefix.as_os_str()),
            Component::RootDir => {
                current.push(component.as_os_str());
                after_root = true;
            }
            Component::CurDir => {}
            Component::ParentDir => {
                current.push(component.as_os_str());
                after_root = false;
            }
            Component::Normal(segment) => {
                let first_after_root = after_root;
                after_root = false;
                current.push(segment);
                if std::fs::symlink_metadata(&current)
                    .is_ok_and(|meta| meta.file_type().is_symlink())
                    && !(first_after_root && is_macos_system_alias(&current))
                {
                    return true;
                }
            }
        }
    }
    false
}

#[cfg(target_os = "macos")]
fn is_macos_system_alias(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(std::ffi::OsStr::to_str) else {
        return false;
    };
    matches!(name, "tmp" | "var" | "etc")
        && std::fs::read_link(path).is_ok_and(|target| target == Path::new("private").join(name))
}

#[cfg(not(target_os = "macos"))]
fn is_macos_system_alias(_path: &Path) -> bool {
    false
}

#[cold]
#[inline(never)]
fn walk_dir(
    dir: &Path,
    prefix: &str,
    skip: Option<&Path>,
    found: &mut Vec<String>,
    boundary: &Path,
) {
    let Ok(read_dir) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<(String, PathBuf, std::fs::FileType)> = Vec::new();
    for entry in read_dir {
        let Ok(entry) = entry else { continue };
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = weavon::os_path::encode(&entry.file_name()).into_owned();
        if !name.starts_with('.') {
            entries.push((name, entry.path(), kind));
        }
    }
    entries.sort_cold_by(|a, b| a.0.cmp(&b.0));
    for (name, path, kind) in entries {
        let is_default_build_dir =
            weavon::ast::is_name!(name.as_str(), "dist" | "target" | "node_modules");
        let relative = if prefix.is_empty() {
            name
        } else {
            weavon_data::concat3(prefix, "/", &name)
        };
        if kind.is_symlink() {
            if let Ok(target) = path.canonicalize()
                && target.starts_with(boundary)
                && target.is_file()
            {
                found.push(relative);
            }
        } else if kind.is_dir() {
            let is_output = is_default_build_dir
                || path.join(MARKER_FILE).is_file()
                || skip.is_some_and(|skip| {
                    std::fs::canonicalize(&path).is_ok_and(|path| path == skip)
                });
            if !is_output {
                walk_dir(&path, &relative, skip, found, boundary);
            }
        } else if kind.is_file() {
            found.push(relative);
        }
    }
}

/// Matches path segments against pattern segments. `**` matches zero or
/// more segments.
pub(super) fn glob_match(pattern: &[&str], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((&"**", rest)) => (0..=path.len()).any(|skip| glob_match(rest, path.at(skip..))),
        Some((first, rest)) => path
            .split_first()
            .is_some_and(|(segment, tail)| segment_match(first, segment) && glob_match(rest, tail)),
    }
}

/// Matches one segment: `*` matches any characters and `?` one character.
#[cold]
#[inline(never)]
pub(super) fn segment_match(pattern: &str, text: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect_vec();
    let text: Vec<char> = text.chars().collect_vec();
    let (mut p, mut t) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        if p < pattern.len() && (pattern.copy_at(p) == '?' || pattern.copy_at(p) == text.copy_at(t))
        {
            p += 1;
            t += 1;
        } else if p < pattern.len() && pattern.copy_at(p) == '*' {
            star = Some((p, t));
            p += 1;
        } else if let Some((star_p, star_t)) = star {
            p = star_p + 1;
            t = star_t + 1;
            star = Some((star_p, star_t + 1));
        } else {
            return false;
        }
    }
    pattern.at(p..).iter().all(|c| *c == '*')
}
