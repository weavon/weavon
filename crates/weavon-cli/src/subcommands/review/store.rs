//! Private local storage. A returned document supplies only a validated review ID.
use super::{Result, failed, rm};
use std::{fs, io::Write, path::PathBuf};

pub(super) fn fresh() -> Result<(rm::ReviewId, rm::ReviewKey)> {
    let mut id = [0; 16];
    let mut bytes = [0; 32];
    getrandom::fill(&mut id).map_err(failed)?;
    getrandom::fill(&mut bytes).map_err(failed)?;
    let id = format!("rev_{:032x}", u128::from_be_bytes(id))
        .parse()
        .map_err(failed)?;
    Ok((id, rm::ReviewKey::from_random_bytes(bytes).map_err(failed)?))
}
fn root(id: &rm::ReviewId) -> Result<PathBuf> {
    let home = std::env::var_os("WEAVON_REVIEW_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::home_dir().map(|p| p.join(".weavon/reviews")))
        .ok_or_else(|| failed("No local review folder."))?;
    Ok(home.join(id.as_str()))
}
fn authenticate(key: &rm::ReviewKey, data: &[u8]) -> [u8; 32] {
    let mut mac = rm::HmacSha256::new(key.to_key_file().as_bytes());
    mac.update(data);
    mac.finalize()
}
pub(super) fn save(
    record: &rm::LocalSidecarManifest,
    key: &rm::ReviewKey,
    sent_doc: &weavon::ast::Pandoc,
) -> Result<()> {
    let folder = root(&record.record().review_id)?;
    if let Some(parent) = folder.parent() {
        fs::create_dir_all(parent).map_err(failed)?;
    }
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(&folder).map_err(failed)?;
    let write = |name: &str, data: &[u8]| -> std::io::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let mut f = options.open(folder.join(name))?;
        f.write_all(data)?;
        f.sync_all()
    };
    let json = record.to_json();
    let sent_json = weavon::ast::json::to_json(sent_doc);
    write("key", key.to_key_file().as_bytes()).map_err(failed)?;
    write("manifest.json", json.as_bytes()).map_err(failed)?;
    write("tag", &authenticate(key, json.as_bytes())).map_err(failed)?;
    write("sent.json", sent_json.as_bytes()).map_err(failed)?;
    write("sent.tag", &authenticate(key, sent_json.as_bytes())).map_err(failed)?;
    Ok(())
}
pub(super) fn load(
    id: &rm::ReviewId,
) -> Result<(
    rm::LocalSidecarManifest,
    rm::ReviewKey,
    Option<weavon::ast::Pandoc>,
)> {
    let folder = root(id)?;
    let read = |name: &str, max: u64| -> Result<Vec<u8>> {
        let path = folder.join(name);
        let meta = fs::symlink_metadata(&path)
            .map_err(|_| failed("Missing local review sidecar or key."))?;
        if !meta.is_file() || meta.len() > max {
            return Err(failed("Invalid local review file."));
        }
        fs::read(path).map_err(failed)
    };
    let key = rm::ReviewKey::from_key_file(std::str::from_utf8(&read("key", 66)?).map_err(failed)?)
        .map_err(failed)?;
    let json = read("manifest.json", 64 << 20)?;
    let tag = read("tag", 32)?;
    if !rm::constant_time_eq(
        &authenticate(&key, &json),
        tag.as_slice().try_into().map_err(failed)?,
    ) {
        return Err(failed("The local review manifest was changed."));
    }
    let record = rm::LocalSidecarManifest::from_json(std::str::from_utf8(&json).map_err(failed)?)
        .map_err(failed)?;
    if record.record().review_id != *id || !record.is_intact() {
        return Err(failed("The manifest is for another review."));
    }
    let has_sent = fs::symlink_metadata(folder.join("sent.json")).is_ok()
        || fs::symlink_metadata(folder.join("sent.tag")).is_ok();
    let sent_doc = if has_sent {
        let sent_json = read("sent.json", 64 << 20)?;
        let sent_tag = read("sent.tag", 32)?;
        if !rm::constant_time_eq(
            &authenticate(&key, &sent_json),
            sent_tag.as_slice().try_into().map_err(failed)?,
        ) {
            return Err(failed("The local review snapshot was changed."));
        }
        let doc = weavon::ast::json::from_json_with_limit(
            std::str::from_utf8(&sent_json).map_err(failed)?,
            crate::CLI_MAX_NESTING_DEPTH,
        )
        .map_err(failed)?;
        Some(doc)
    } else {
        None
    };
    Ok((record, key, sent_doc))
}
