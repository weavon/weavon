//! The font packs of `weavon setup --fonts`.

use crate::Result;
use std::io::Read;

use super::*;
use weavon::shared::IntoText;
pub(super) use weavon::shared::sha256_hex;

/// Maximum allowed size of a downloaded font pack file (64 MiB).
pub(super) const MAX_FONT_PACK_BYTES: u64 = 64 << 20;

pub(super) fn default_fonts_dir() -> PathBuf {
    PathBuf::from(crate::default_user_data_dir()).join("fonts")
}

/// The names that `--fonts` accepts, for the usage errors.
fn font_pack_choices() -> String {
    let mut names: Vec<&str> = FONT_PACKS.iter().map(|pack| pack.id).collect();
    names.extend(FONT_PACK_GROUPS.iter().map(|(group, _)| *group));
    names.extend([OFFICE_GROUP, "all"]);
    weavon_data::concat2(&(names.join(", ")), ", or list")
}

/// Returns the packs that `spec` names: pack names, group names such as
/// `cjk`, `office`, or `all`, separated by commas. Each pack comes once, in
/// the order of [`FONT_PACKS`], then the files of [`OFFICE_FONTS`].
pub(super) fn select_font_packs(spec: &str) -> Result<Vec<&'static FontPackSpec>> {
    let mut wanted: Vec<&str> = Vec::new();
    let mut office = false;
    for raw in spec.split(',') {
        let id = raw.trim().to_ascii_lowercase();
        if id.is_empty() {
            continue;
        }
        if id == "all" {
            wanted.extend(FONT_PACKS.iter().map(|pack| pack.id));
            office = true;
        } else if id == OFFICE_GROUP {
            office = true;
        } else if let Some((_, members)) = FONT_PACK_GROUPS.iter().find(|(group, _)| *group == id) {
            wanted.extend_from_slice(members);
        } else if let Some(pack) = FONT_PACKS.iter().find(|pack| pack.id == id) {
            wanted.push(pack.id);
        } else {
            return Err(usage_error(&format!(
                "unknown font pack '{id}' (choose {})",
                font_pack_choices()
            )));
        }
    }
    let mut selected: Vec<&'static FontPackSpec> = FONT_PACKS
        .iter()
        .filter(|pack| wanted.contains(&pack.id))
        .collect();
    if office {
        selected.extend(OFFICE_FONTS.iter().flat_map(|font| font.files()));
    }
    if selected.is_empty() {
        return Err(usage_error(&weavon::ast::join_text!(
            "expected a font pack name (",
            font_pack_choices(),
            ")"
        )));
    }
    Ok(selected)
}

/// Where `weavon setup --fonts` gets the font files.
pub(super) enum FontSource<'a> {
    /// Downloads each file from its pinned URL.
    Network(&'a mut dyn Host),
    /// Reads each file with its pack file name from a local folder
    /// (`--from DIR`).
    Folder(&'a Path),
}

pub(super) fn install_font_packs(
    spec: &str,
    fonts_dir: &Path,
    force: bool,
    source: FontSource<'_>,
) -> Result<String> {
    if is_list(spec) {
        return Ok(list_font_packs(fonts_dir));
    }
    let packs = select_font_packs(spec)?;
    install_packs(&packs, fonts_dir, force, source)
}

/// Returns `true` for the `--fonts` value `list` or `--list`.
pub(super) fn is_list(spec: &str) -> bool {
    let trimmed = spec.trim();
    trimmed.eq_ignore_ascii_case("list") || trimmed.eq_ignore_ascii_case("--list")
}

/// Returns `true` when `path` is a regular file with the pinned SHA-256
/// digest of `pack`. A symbolic link, a FIFO or a file that is too large is
/// not installed.
pub(super) fn is_installed(pack: &FontPackSpec, path: &Path) -> bool {
    weavon::read_regular_nofollow_file(path, Some(MAX_FONT_PACK_BYTES as usize))
        .is_ok_and(|bytes| sha256_hex(&bytes) == pack.sha256)
}

pub(super) fn list_font_packs(fonts_dir: &Path) -> String {
    let mut out = list_packs(FONT_PACKS, fonts_dir);
    let files: Vec<&FontPackSpec> = OFFICE_FONTS.iter().flat_map(|font| font.files()).collect();
    let installed = files
        .iter()
        .filter(|file| is_installed(file, &fonts_dir.join(file.filename)))
        .count();
    let opens: Vec<&str> = OFFICE_FONTS.iter().map(|font| font.open).collect();
    let offices: Vec<&str> = OFFICE_FONTS.iter().map(|font| font.office).collect();
    let _ = writeln!(
        out,
        "Office fonts ({OFFICE_GROUP}): {} of {} files installed (OFL-1.1, Apache-2.0)\n  {} replace {}",
        installed,
        files.len(),
        opens.join(", "),
        offices.join(", ")
    );
    out
}

pub(super) fn list_packs(packs: &[FontPackSpec], fonts_dir: &Path) -> String {
    let mut out = weavon::ast::join_text!("Font pack folder: ", fonts_dir.display(), "\n");
    for pack in packs {
        let installed = is_installed(pack, &fonts_dir.join(pack.filename));
        let state = if installed {
            "installed"
        } else {
            "not installed"
        };
        let _ = writeln!(
            out,
            "  {:<9} {:<35} [{state}] ({}) - {}",
            pack.id, pack.filename, pack.license, pack.description
        );
    }
    out.push_str("Groups:\n");
    for (group, members) in FONT_PACK_GROUPS {
        let _ = writeln!(out, "  {group:<9} {}", members.join(", "));
    }
    let _ = writeln!(out, "  {:<9} every pack", "all");
    out
}

pub(super) fn install_packs(
    packs: &[&FontPackSpec],
    fonts_dir: &Path,
    force: bool,
    mut source: FontSource<'_>,
) -> Result<String> {
    std::fs::create_dir_all(fonts_dir).map_err(|error| {
        crate::io_error(&fonts_dir.to_string_lossy(), "createDirectory", &error)
    })?;
    let mut out = String::new();
    let mut archives: Vec<(&str, Vec<u8>)> = Vec::new();
    for pack in packs {
        let dest = fonts_dir.join(pack.filename);
        if !force && is_installed(pack, &dest) {
            let _ = writeln!(out, "{}: already installed ({})", pack.id, dest.display());
            continue;
        }
        let body = match &mut source {
            FontSource::Network(host) => match pack.member {
                None => download_pack(pack, &mut **host)?,
                Some(member) => archive_member(pack, member, &mut **host, &mut archives)?,
            },
            FontSource::Folder(folder) => read_local_pack(pack, folder)?,
        };
        let actual = sha256_hex(&body);
        if actual != pack.sha256 {
            return Err(crate::app_err_fmt(format_args!(
                "weavon setup --fonts {}: SHA-256 mismatch (expected {}, got {})",
                pack.id, pack.sha256, actual
            )));
        }
        let tmp = write_private_temp(fonts_dir, pack.filename, &body)
            .map_err(|error| crate::io_error(&fonts_dir.to_string_lossy(), "writeFile", &error))?;
        std::fs::rename(&tmp, &dest).map_err(|error| {
            let _ = std::fs::remove_file(&tmp);
            crate::io_error(&dest.to_string_lossy(), "renameFile", &error)
        })?;
        let _ = writeln!(
            out,
            "{}: installed {} ({} bytes, {}, SHA-256 verified)",
            pack.id,
            dest.display(),
            body.len(),
            pack.license
        );
    }
    Ok(out)
}

/// Returns the font file `member` of the archive at `pack.url`. Each archive
/// downloads once for all of its files.
fn archive_member<'a>(
    pack: &'a FontPackSpec,
    member: &str,
    host: &mut dyn Host,
    archives: &mut Vec<(&'a str, Vec<u8>)>,
) -> Result<Vec<u8>> {
    let index = match archives.iter().position(|(url, _)| *url == pack.url) {
        Some(index) => index,
        None => {
            archives.push((pack.url, download_pack(pack, host)?));
            archives.len() - 1
        }
    };
    font_archive::extract(&archives[index].1, pack.url, member, MAX_FONT_PACK_BYTES).map_err(
        |reason| {
            crate::app_err_fmt(format_args!(
                "weavon setup --fonts {}: {member} in {}: {reason}",
                pack.id, pack.url
            ))
        },
    )
}

/// Returns `true` for the download host of a release file on GitHub. A
/// release URL of `github.com` answers with a redirect to this host.
fn is_github_asset_url(url: &str) -> bool {
    [
        "objects.githubusercontent.com",
        "release-assets.githubusercontent.com",
    ]
    .iter()
    .any(|host| {
        url.strip_prefix("https://")
            .and_then(|rest| rest.strip_prefix(host))
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

pub(super) fn download(
    url: &str,
    what: &str,
    max_bytes: u64,
    host: &mut dyn Host,
) -> Result<Vec<u8>> {
    let http_error = |message: String| Error::Http {
        url: url.into_text(),
        message: message.into_text(),
    };
    let body = open_download(url, what, max_bytes, host)?;
    let mut bytes = Vec::new();
    body.take(max_bytes.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|error| {
            error
                .downcast::<Error>()
                .unwrap_or_else(|error| http_error(error.to_string()))
        })?;
    if bytes.len() as u64 > max_bytes {
        return Err(http_error(weavon::ast::join_text!(
            "the response exceeds ",
            max_bytes,
            " bytes"
        ))
        .into());
    }
    Ok(bytes)
}

/// Starts the download of a file with one request to `url`, and gives its
/// content as a stream of at most `max_bytes` bytes. The request follows no
/// redirect, so a server or a proxy cannot send it to another host. The one
/// exception is a `github.com` URL, whose redirect to the release file host
/// of GitHub gets one more request. The fetch uses [`AddressPolicy::Any`],
/// so `curl` uses the proxy of `HTTPS_PROXY` or `ALL_PROXY` and accepts the
/// addresses of a fake-IP DNS proxy, for example `198.18.0.0/15`.
pub(super) fn open_download(
    url: &str,
    what: &str,
    max_bytes: u64,
    host: &mut dyn Host,
) -> Result<Box<dyn Read>> {
    let http_error = |message: String| Error::Http {
        url: url.into_text(),
        message: message.into_text(),
    };
    if crate::native::offline_from_env() {
        return Err(http_error(weavon::ast::join_text!(
            "WEAVON_OFFLINE is set, so weavon setup cannot download ",
            what,
            ". Unset WEAVON_OFFLINE, or give --from DIR with a folder of the downloaded files"
        ))
        .into());
    }
    if !host.supports_single_hop_fetch() {
        return Err(http_error(weavon::ast::join_text!(
            "cannot download ",
            what,
            " without following redirects"
        ))
        .into());
    }
    let fetch = |host: &mut dyn Host, url: &str| {
        let request = FetchRequest {
            max_bytes,
            addresses: AddressPolicy::Any,
            ..FetchRequest::new(url, &[])
        };
        host.fetch_stream(&request)
    };
    let (mut response, mut body) = fetch(host, url)?;
    if (300..400).contains(&response.status)
        && url.starts_with("https://github.com/")
        && let Some(target) = response
            .location
            .as_deref()
            .filter(|target| is_github_asset_url(target))
            .map(str::to_owned)
    {
        (response, body) = fetch(host, &target)?;
    }
    if (300..400).contains(&response.status) {
        return Err(http_error(format!(
            "Refused HTTP {} redirect for {what} to {}",
            response.status,
            response.location.as_deref().unwrap_or("an unknown URL")
        ))
        .into());
    }
    if !response.is_success() {
        return Err(http_error(weavon::ast::join_text!(
            "HTTP ",
            response.status,
            " while downloading ",
            what
        ))
        .into());
    }
    Ok(body)
}

fn download_pack(pack: &FontPackSpec, host: &mut dyn Host) -> Result<Vec<u8>> {
    let what = weavon_data::concat3("font pack '", pack.id, "'");
    download(pack.url, &what, MAX_FONT_PACK_BYTES, host)
}

/// Reads the file of `pack` from `folder` (`--from DIR`), at most
/// [`MAX_FONT_PACK_BYTES`] bytes.
fn read_local_pack(pack: &FontPackSpec, folder: &Path) -> Result<Vec<u8>> {
    let path = folder.join(pack.filename);
    weavon::read_regular_nofollow_file(&path, Some(MAX_FONT_PACK_BYTES as usize))
        .map_err(|error| {
            let shown = path.display();
            let message = if error.kind() == std::io::ErrorKind::NotFound {
                let step = match pack.member {
                    Some(member) => format!("Extract {member} of {} into that folder", pack.url),
                    None => weavon::ast::join_text!("Download ", pack.url, " to that folder"),
                };
                format!(
                    "weavon setup --fonts {} --from {}: {shown} does not exist.\n{step} first.",
                    pack.id,
                    folder.display(),
                )
            } else {
                format!(
                    "weavon setup --fonts {}: {}",
                    pack.id,
                    at_path(&path, &error)
                )
            };
            Error::App(message.into_text())
        })
        .map_err(Into::into)
}

/// Creates a new file at `path` that only the owner can read and write.
/// The call fails when anything, also a symbolic link, is at `path`, so it
/// never follows a link or overwrites a file.
pub(super) fn create_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    options.open(path)
}

/// Writes `bytes` to a new private file in `dir` with a name that no other
/// process or call uses (`.NAME.part-PID-COUNTER`), and returns its path.
/// A write error removes the file.
pub(super) fn write_private_temp(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    use std::io::Write as _;
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    const ATTEMPTS: usize = 64;
    for _ in 0..ATTEMPTS {
        let count = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".{name}.part-{}-{count}", std::process::id()));
        let mut file = match create_private_file(&path) {
            Ok(file) => file,
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        };
        return match file.write_all(bytes).and_then(|()| file.sync_all()) {
            Ok(()) => Ok(path),
            Err(error) => {
                drop(file);
                let _ = std::fs::remove_file(&path);
                Err(error)
            }
        };
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "no free temporary file name",
    ))
}
