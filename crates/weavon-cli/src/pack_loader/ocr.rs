use crate::lists::CollectVec as _;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use weavon::Text;
use weavon::ast::SortCold as _;
use weavon::byte_source::ByteSource;
use weavon::pack::{PackError, PackKind, PackManifest, PackName, VerifiedPack};
use weavon::revision::Sha256Digest;
use weavon::shared::{IntoText, Sha256Hasher};

use super::{Error, Installed, Result, packs_dir};

const CONFIG: &str = "ocr.json";
const PROGRAM: &str = if cfg!(windows) {
    "bin/weavon-ocr.exe"
} else {
    "bin/weavon-ocr"
};
const MANIFEST: &str = "manifest.json";

const SYSTEMS: [&str; 4] = [
    "apple-darwin",
    "pc-windows-msvc",
    "unknown-linux-gnu",
    "unknown-linux-musl",
];

pub(crate) fn target_of_this_computer() -> Option<String> {
    let system = match std::env::consts::OS {
        "macos" => "apple-darwin",
        "windows" => "pc-windows-msvc",
        "linux" if cfg!(target_env = "musl") => "unknown-linux-musl",
        "linux" => "unknown-linux-gnu",
        _ => return None,
    };
    Some(weavon_data::concat3(std::env::consts::ARCH, "-", system))
}

pub(crate) fn names_by_preference() -> Vec<String> {
    let specific = target_of_this_computer().map(|target| weavon_data::concat2("ocr-", &target));
    specific.into_iter().chain(["ocr".to_owned()]).collect_vec()
}

pub(crate) fn is_name_for_this_computer(name: &PackName) -> bool {
    names_by_preference()
        .iter()
        .any(|known| known == name.as_str())
}

pub(crate) fn is_reserved_name(name: &PackName) -> bool {
    let name = name.as_str();
    name == "ocr"
        || name
            .strip_prefix("ocr-")
            .and_then(|target| target.split_once('-'))
            .is_some_and(|(_, system)| SYSTEMS.contains(&system))
}

pub(crate) fn check_pack(pack: &VerifiedPack) -> Result<(), PackError> {
    let manifest = pack.manifest();
    if manifest.kind != PackKind::Executable {
        return Err(PackError::InvalidManifest(say!(
            "The pack {} is a {} pack, not an OCR program.",
            display: manifest.name,
            manifest.kind.as_str()
        )));
    }
    if manifest.target.is_none() || manifest.target != target_of_this_computer() {
        return Err(PackError::InvalidManifest(say!(
            "The pack for the target {} does not run on {} {}.",
            display: format_args!("{:?}", manifest.target.as_deref().unwrap_or_default()),
            std::env::consts::OS,
            std::env::consts::ARCH
        )));
    }
    if let Some(file) = manifest.files.iter().find(|file| {
        let first = file.path.split('/').next().unwrap_or_default();
        first.eq_ignore_ascii_case(MANIFEST)
    }) {
        return Err(PackError::InvalidManifest(say!(
            "The pack has the file {}, and Weavon writes {} in the unpacked folder.",
            file.path,
            MANIFEST
        )));
    }
    match [CONFIG, PROGRAM]
        .into_iter()
        .find(|path| manifest.file(path).is_none())
    {
        Some(path) => Err(PackError::NoSuchFile(path.to_owned())),
        None => Ok(()),
    }
}

pub(crate) fn installed_command() -> (Option<Vec<Text>>, Vec<Error>) {
    let dir = packs_dir();
    let installed = match Installed::open(&dir, is_name_for_this_computer) {
        Ok(Some(installed)) => installed,
        Ok(None) => return (None, Vec::new()),
        Err(refusal) => return (None, vec![refusal.error]),
    };
    let mut refused = Vec::new();
    for known in names_by_preference() {
        let Some(name) = installed.names.iter().find(|name| name.as_str() == known) else {
            continue;
        };
        let folder = installed.load(name).and_then(|loaded| {
            check_pack(&loaded.pack)?;
            let folder = unpacked_dir(&dir, &loaded.pack);
            check_unpacked(&folder, loaded.pack.manifest())?;
            Ok(folder)
        });
        match folder {
            Ok(folder) => return (Some(command(&folder)), refused),
            Err(error) => refused.push(installed.refused(name, &error).into()),
        }
    }
    (None, refused)
}

fn command(folder: &Path) -> Vec<Text> {
    [
        folder.join(PROGRAM).to_string_lossy().as_ref(),
        "--pack",
        folder.to_string_lossy().as_ref(),
    ]
    .map(IntoText::into_text)
    .into()
}

fn unpacked_prefix(name: &PackName) -> String {
    weavon_data::concat2(name.as_str(), ".files-")
}

pub(crate) fn unpacked_dir(packs_dir: &Path, pack: &VerifiedPack) -> PathBuf {
    let digest = pack.pack_sha256().to_string();
    let prefix = unpacked_prefix(&pack.manifest().name);
    let suffix = if pack.manifest().companion_program().is_some() {
        &digest
    } else {
        digest.get(..16).unwrap_or(&digest)
    };
    packs_dir.join(prefix + suffix)
}

pub(crate) fn check_unpacked(
    folder: &Path,
    manifest: &PackManifest,
) -> Result<Option<[u8; 32]>, PackError> {
    let refuse = |path: &Path, problem: &str| {
        let text = weavon_data::concat3(&path.to_string_lossy(), " ", problem);
        PackError::Io(io::Error::new(io::ErrorKind::InvalidData, text))
    };
    if !fs::symlink_metadata(folder)?.is_dir() {
        return Err(refuse(folder, "is not a folder"));
    }
    let json = manifest.to_json();
    let mut expected: Vec<(&str, u64, Sha256Digest)> = manifest
        .files
        .iter()
        .map(|file| (file.path.as_str(), file.size, file.sha256))
        .collect_vec();
    expected.push((
        MANIFEST,
        json.len() as u64,
        Sha256Digest::of(json.as_bytes()),
    ));
    let mut program = None;
    let mut parents = vec![String::new()];
    while let Some(parent) = parents.pop() {
        let mut entries = fs::read_dir(folder.join(&parent))?.collect::<io::Result<Vec<_>>>()?;
        entries.sort_cold_by_key(|entry| entry.file_name());
        for entry in entries {
            let path = weavon_data::concat2(&parent, &entry.file_name().to_string_lossy());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                let inner = weavon_data::concat2(&path, "/");
                if expected.iter().any(|(file, ..)| file.starts_with(&inner)) {
                    parents.push(inner);
                    continue;
                }
            } else if kind.is_file()
                && let Some(at) = expected.iter().position(|(file, ..)| *file == path)
            {
                let (_, size, sha256) = expected.swap_remove(at);
                let digest = check_file(&entry.path(), &path, size, sha256)?;
                if manifest.companion_program() == Some(&path) {
                    program = Some(digest);
                }
                continue;
            }
            return Err(refuse(&entry.path(), cold!("is not a file of the pack")));
        }
    }
    match expected.iter().map(|(path, ..)| *path).min() {
        Some(path) => Err(refuse(&folder.join(path), "is missing")),
        None => Ok(program),
    }
}

fn check_file(
    file: &Path,
    path: &str,
    size: u64,
    sha256: Sha256Digest,
) -> Result<[u8; 32], PackError> {
    let open = weavon::open_regular_nofollow(file)?;
    #[cfg(unix)]
    if path.starts_with("bin/") {
        use std::os::unix::fs::PermissionsExt as _;
        if open.metadata()?.permissions().mode() & 0o111 == 0 {
            let text = say!("{} is not executable", display: file.display());
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, text).into());
        }
    }
    let mut hasher = HashWriter(Sha256Hasher::new());
    let copied = io::copy(&mut io::Read::take(open, size + 1), &mut hasher)?;
    let digest = hasher.0.finish();
    if copied == size && digest == *sha256.as_bytes() {
        Ok(digest)
    } else {
        Err(PackError::FileHashMismatch(path.to_owned()))
    }
}

struct HashWriter(Sha256Hasher);

impl io::Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) struct NewFolder(pub(crate) PathBuf);

pub(crate) fn unpack(
    packs_dir: &Path,
    pack: &VerifiedPack,
    source: &dyn ByteSource,
) -> Result<Option<NewFolder>, PackError> {
    let folder = unpacked_dir(packs_dir, pack);
    if check_unpacked(&folder, pack.manifest()).is_ok() {
        return Ok(None);
    }
    let is_new = fs::symlink_metadata(&folder).is_err();
    let mut staged = folder.clone().into_os_string();
    staged.push(weavon_data::wrap_u64(
        ".",
        u64::from(std::process::id()),
        ".tmp",
    ));
    let staged = PathBuf::from(staged);
    remove_tree(&staged)?;
    let written = write_files(&staged, pack, source)
        .and_then(|()| Ok(remove_tree(&folder)?))
        .and_then(|()| Ok(fs::rename(&staged, &folder)?));
    if let Err(error) = written {
        let _ = remove_tree(&staged);
        return Err(error);
    }
    Ok(is_new.then_some(NewFolder(folder)))
}

fn write_files(
    folder: &Path,
    pack: &VerifiedPack,
    source: &dyn ByteSource,
) -> Result<(), PackError> {
    fs::create_dir_all(folder)?;
    fs::write(folder.join(MANIFEST), pack.manifest().to_json())?;
    for file in &pack.manifest().files {
        let path = folder.join(&file.path);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if file.path.starts_with("bin/") {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o755);
        }
        pack.copy_file(source, &file.path, &mut options.open(&path)?)?;
    }
    Ok(())
}

pub(crate) fn remove_unpacked(
    packs_dir: &Path,
    name: &PackName,
    keep: Option<&VerifiedPack>,
) -> io::Result<()> {
    let keep = keep.map(|pack| unpacked_dir(packs_dir, pack));
    let entries = match fs::read_dir(packs_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let prefix = unpacked_prefix(name);
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with(&prefix) && keep.as_ref() != Some(&path)
        {
            remove_tree(&path)?;
        }
    }
    Ok(())
}

pub(crate) fn remove_tree(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(path),
        Ok(_) => fs::remove_file(path),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_names_of_the_ocr_pack_have_the_target_of_this_computer() {
        let os = if cfg!(target_os = "macos") {
            "apple-darwin"
        } else if cfg!(windows) {
            "pc-windows-msvc"
        } else if cfg!(target_env = "musl") {
            "unknown-linux-musl"
        } else {
            "unknown-linux-gnu"
        };
        let here = format!("{}-{os}", std::env::consts::ARCH);
        assert_eq!(target_of_this_computer().as_ref(), Some(&here));
        assert_eq!(
            names_by_preference(),
            [format!("ocr-{here}").as_str(), "ocr"]
        );
        for (name, reserved, here) in [
            ("ocr", true, true),
            ("ocr-sparc64-unknown-linux-musl", true, false),
            ("ocr-languages", false, false),
        ] {
            let name = PackName::new(name).unwrap();
            assert_eq!(is_reserved_name(&name), reserved, "{name}");
            assert_eq!(is_name_for_this_computer(&name), here, "{name}");
        }
    }
}
