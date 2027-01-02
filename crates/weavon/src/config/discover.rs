use super::*;

/// Finds the project file for a folder. It walks up from `start_dir` until it
/// finds `weavon.yaml` or `.weavon.yaml`, or until it stops at a folder that
/// holds `.git`, after the home folder (`HOME` or `USERPROFILE`), or at the
/// root. A relative `start_dir` starts at the working folder of the host
/// when the host knows it. Each check goes through the host, so the
/// sandbox applies. A file that is not a regular file, such as a FIFO, does
/// not count, and the result names it in [`Discovery::skipped`].
pub fn discover_config(start_dir: &str, host: &mut dyn Host) -> Discovery {
    let mut dir = if is_absolute_path(start_dir) {
        join_path("", start_dir)
    } else {
        match host.working_directory() {
            Ok(cwd) => join_path(&cwd, start_dir),
            Err(_) => join_path("", start_dir),
        }
    };
    let home = ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(|name| host.environment_variable(name))
        .find(|value| !value.is_empty())
        .map(|value| join_path("", &value))
        .filter(|value| value != "/");
    let mut skipped = Vec::new();
    let path = loop {
        let mut found = None;
        let sep = if dir.starts_with(r"\\?\") { "\\" } else { "/" };
        let base = if dir.is_empty() || dir == "." {
            ""
        } else {
            dir.trim_end_matches(std::path::is_separator)
        };
        let child = |name: &str| {
            if base.is_empty() && (dir.is_empty() || dir == ".") {
                name.to_owned()
            } else {
                weavon_data::concat3(base, sep, name)
            }
        };
        for name in CONFIG_FILE_NAMES {
            let path = child(name);
            let kind = host.path_kind(&path, false);
            let regular = match kind {
                Ok(PathKind::Missing | PathKind::Directory) => false,
                Ok(PathKind::SymbolicLink) => host
                    .canonical_path(&path)
                    .is_ok_and(|target| matches!(host.is_regular_file(&target), Ok(true))),
                Ok(PathKind::File) | Err(_) => matches!(host.is_regular_file(&path), Ok(true)),
            };
            if regular {
                found = Some(path);
                break;
            }
            if matches!(kind, Ok(PathKind::File | PathKind::SymbolicLink)) {
                skipped.push(path);
            }
        }
        if found.is_some() {
            break found;
        }
        let git = child(".git");
        if matches!(
            host.path_kind(&git, false),
            Ok(PathKind::Directory | PathKind::File | PathKind::SymbolicLink)
        ) || home.as_deref() == Some(dir.as_str())
            || weavon_ast::is_name!(dir.as_str(), "/" | "" | "." | "..")
            || dir.ends_with("/..")
        {
            break None;
        }
        let parent = match parent_dir(&dir) {
            parent if parent.is_empty() => ".".to_owned(),
            parent => parent,
        };
        if parent == dir {
            break None;
        }
        dir = parent;
    };
    Discovery { path, skipped }
}

/// Finds the project file for a folder, as [`discover_config`] does, and
/// returns only its path.
pub fn discover_config_path(start_dir: &str, host: &mut dyn Host) -> Option<String> {
    discover_config(start_dir, host).path
}
