use super::*;
use weavon::ast::SortCold as _;
use weavon::error;
use weavon::shared::sha256_hex;

fn record(backup: &Path) -> PathBuf {
    let mut name = OsString::from(".");
    name.push(backup.file_name().unwrap_or_default());
    name.push(".weavon");
    backup.with_file_name(name)
}

#[inline(never)]
fn association(input: &Path, hash: &str, result: &str) -> Result<String> {
    let path = at(input, input.canonicalize())?;
    let digest = sha256_hex(path.as_os_str().as_encoded_bytes());
    let mut out = String::with_capacity(digest.len() + hash.len() + result.len() + 3);
    for line in [digest.as_str(), hash, result] {
        out.push_str(line);
        out.push('\n');
    }
    Ok(out)
}

#[inline(never)]
fn verified_result(input: &Path, backup: &Path, hash: &str) -> Result<String> {
    let data = stable_read(&record(backup), 256).ok_or_else(error::conflict)?;
    let result = std::str::from_utf8(&data)
        .ok()
        .and_then(|s| s.lines().nth(2))
        .ok_or_else(error::conflict)?;
    if result.parse::<weavon::revision::Sha256Digest>().is_err()
        || data != association(input, hash, result)?.as_bytes()
    {
        return Err(error::conflict().into());
    }
    Ok(result.to_owned())
}

impl Wording {
    #[cold]
    #[inline(never)]
    pub(super) fn record_undo(
        &self,
        input: &Path,
        backup: &Path,
        hash: &str,
        result: &str,
    ) -> Result<()> {
        let path = record(backup);
        let hash = hash.to_ascii_lowercase();
        let data = association(input, &hash, result)?;
        let staged = self.stage(&path, data.as_bytes())?;
        match fs::hard_link(&staged.0, &path) {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if verified_result(input, backup, &hash)? != result {
                    at(&path, fs::rename(&staged.0, &path))?;
                }
            }
            result => at(&path, result)?,
        }
        Ok(())
    }
}

fn entries(folder: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "undo"))
        .collect();
    paths.sort_cold();
    paths
}

#[cold]
#[inline(never)]
pub(in crate::subcommands) fn orphans() -> Vec<String> {
    entries(Path::new("."))
        .into_iter()
        .filter(|backup| {
            let Some((stem, hash)) = backup
                .file_stem()
                .and_then(|s| s.to_str())
                .and_then(|s| s.rsplit_once('.'))
            else {
                return true;
            };
            regular(backup).is_none()
                || !fs::read_dir(".")
                    .into_iter()
                    .flatten()
                    .flatten()
                    .any(|entry| {
                        let path = entry.path();
                        path.file_stem().is_some_and(|s| s == stem)
                            && regular(&path).is_some()
                            && verified_result(&path, backup, hash).is_ok()
                    })
        })
        .map(|path| path.display().to_string())
        .collect()
}

#[cfg(feature = "office-edit")]
#[inline(never)]
pub(in crate::subcommands) fn run(wording: &Wording, args: &[String], json: bool) -> Result<i32> {
    let mut list = false;
    let mut prune = false;
    let mut file = None;
    let mut selector = None;
    let mut words = args.iter().map(String::as_str);
    while let Some(word) = words.next() {
        match word {
            "--list" => list = true,
            "--prune" => prune = true,
            "--hash" | "--revision" => {
                selector = Some(
                    words
                        .next()
                        .ok_or_else(|| opt_err!("Give a backup digest."))?,
                )
            }
            name if !name.starts_with('-') && file.is_none() => file = Some(name),
            name if !name.starts_with('-') && selector.is_none() => selector = Some(name),
            _ => return Err(opt_err!("Use edit undo FILE [--list | --prune HASH].")),
        }
    }
    if prune && (list || selector.is_none()) {
        return Err(opt_err!("Select one backup to prune."));
    }
    let file = file.ok_or_else(|| opt_err!("Give the file to restore."))?;
    let path = Path::new(file);
    let _lock = wording.lock(path)?;
    let original = regular(path).ok_or_else(error::conflict)?;
    let current = sha256_hex(&read(path, 256 << 20)?);
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut found = Vec::new();
    for backup in entries(folder) {
        let Some(hash) = backup
            .file_stem()
            .and_then(|s| s.to_str())
            .and_then(|s| s.rsplit_once('.'))
            .map(|(_, hash)| hash)
        else {
            continue;
        };
        if hash.parse::<weavon::revision::Sha256Digest>().is_err()
            || selector.is_some_and(|id| id != hash)
            || backup.file_name() != path.with_extension(join_text!(hash, ".undo")).file_name()
        {
            continue;
        }
        let result = verified_result(path, &backup, hash)?;
        let source = stable_read(&backup, 256 << 20).ok_or_else(error::conflict)?;
        if sha256_hex(&source) != hash {
            return Err(error::conflict().into());
        }
        if list || result == current {
            found.push((hash.to_owned(), backup));
        }
    }
    found.sort_cold();
    let mut restored_sha = None;
    if !list {
        let [(hash, backup)] = found.as_slice() else {
            return Err(error::conflict().into());
        };
        let before = regular(backup).ok_or_else(error::conflict)?;
        let source = read(backup, 256 << 20)?;
        if sha256_hex(&source) != *hash
            || !same_entry(backup, &before)
            || !same_entry(path, &original)
            || sha256_hex(&read(path, 256 << 20)?) != current
        {
            return Err(error::conflict().into());
        }
        if prune {
            at(backup, fs::remove_file(backup))?;
            at(backup, fs::remove_file(record(backup)))?;
        } else {
            let temp = wording.stage(path, &source)?;
            #[cfg(unix)]
            at(path, copy_access_mode(path, &temp.0))?;
            if !same_entry(path, &original) {
                return Err(error::conflict().into());
            }
            at(path, fs::rename(&temp.0, path))?;
            restored_sha = Some(hash.clone());
        }
        wording.sync_parent(path)?;
    }
    let status = if list {
        "listed"
    } else if prune {
        "pruned"
    } else {
        "restored"
    };
    if json {
        let binary_sha256 = super::super::check::current_binary_sha256()?;
        let output_sha256 = restored_sha.as_deref().unwrap_or(&current);
        let mut w = weavon::ast::json::JsonWriter::new();
        w.object(|w| {
            w.field_str("schema", "weavon.edit")
                .field_str("schema_version", "1.0")
                .field_str("destination", file)
                .field_str("status", status)
                .field_str("checker_version", weavon::WEAVON_VERSION)
                .field_str("binary_sha256", &binary_sha256)
                .field_str("input_sha256", &current)
                .field_str("output_sha256", output_sha256);
            w.field("backups", |w| {
                w.array(|w| {
                    for (hash, _) in &found {
                        w.item_str(hash);
                    }
                });
            });
        });
        crate::write_output(w.into_string().as_bytes())?;
    } else if list {
        for (hash, _) in found {
            crate::write_output(join_text!(hash, "\n").as_bytes())?;
        }
    } else {
        super::super::document::note(&join_text!(status, " ", file));
    }
    Ok(0)
}
