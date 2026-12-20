use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{ErrorKind, Write as _};
use std::path::{Component, Path, PathBuf, is_separator};

use weavon::error::io_error;
use weavon::{Error, Result};
use weavon_pages::{OverlayOptions, Page, PageNumber, render_overlay_svg};
use weavon_understand::PageUnderstanding;

use crate::subcommands::publish::temp_path;

#[derive(Default)]
pub(super) struct Rollback {
    files: Vec<PathBuf>,
    folders: Vec<PathBuf>,
}

impl Rollback {
    pub(super) fn cancel(mut self) {
        self.files.clear();
        self.folders.clear();
    }

    fn file(&mut self, path: &Path) -> std::io::Result<File> {
        let file = OpenOptions::new().write(true).create_new(true).open(path)?;
        self.files.push(path.to_path_buf());
        Ok(file)
    }

    fn parent_folder(&mut self, path: &Path) -> Result<()> {
        let missing: Vec<&Path> = path
            .ancestors()
            .skip(1)
            .take_while(|folder| !folder.as_os_str().is_empty() && !folder.exists())
            .collect();
        for folder in missing.into_iter().rev() {
            match fs::create_dir(folder) {
                Ok(()) => self.folders.push(folder.to_path_buf()),
                Err(error) if error.kind() == ErrorKind::AlreadyExists && folder.is_dir() => {}
                Err(error) => return Err(shown_error(folder, "createDirectory", &error)),
            }
        }
        Ok(())
    }
}

impl Drop for Rollback {
    fn drop(&mut self) {
        for file in &self.files {
            let _ = fs::remove_file(file);
        }
        for folder in self.folders.iter().rev() {
            let _ = fs::remove_dir(folder);
        }
    }
}

fn shown_error(path: &Path, operation: &str, error: &std::io::Error) -> Error {
    io_error(&path.to_string_lossy(), operation, error)
}

pub(super) struct RecordFile<'a> {
    path: &'a str,
    permissions: Option<Permissions>,
    temporary: PathBuf,
}

impl<'a> RecordFile<'a> {
    pub(super) fn new(path: &'a str) -> Result<Self> {
        let permissions = match fs::symlink_metadata(path) {
            Ok(metadata) if !metadata.is_file() => return Err(not_a_file(path)),
            Ok(metadata) if metadata.permissions().readonly() => {
                let denied = ErrorKind::PermissionDenied.into();
                return Err(io_error(path, "withFile", &denied));
            }
            Ok(metadata) => Some(metadata.permissions()),
            Err(_) if path.is_empty() || path.ends_with(is_separator) => {
                return Err(not_a_file(path));
            }
            Err(_) => None,
        };
        let temporary =
            temp_path(Path::new(path)).map_err(|error| Error::Io(error.to_string().into()))?;
        Ok(Self {
            path,
            permissions,
            temporary,
        })
    }

    pub(super) fn create(&mut self, rollback: &mut Rollback) -> Result<File> {
        rollback.parent_folder(&self.temporary)?;
        rollback
            .file(&self.temporary)
            .and_then(|file| {
                if let Some(permissions) = self.permissions.take() {
                    file.set_permissions(permissions)?;
                }
                Ok(file)
            })
            .map_err(|error| io_error(self.path, "withFile", &error))
    }

    pub(super) fn publish(&self) -> Result<()> {
        fs::rename(&self.temporary, self.path)
            .map_err(|error| io_error(self.path, "withFile", &error))
    }
}

fn not_a_file(path: &str) -> Error {
    crate::opt_err_fmt(format_args!(
        "-o takes a new file or a regular file, not '{path}'."
    ))
}

pub(super) struct Overlay<'a> {
    pub(super) path: &'a str,
    folder: bool,
    first: Option<PageNumber>,
}

impl<'a> Overlay<'a> {
    pub(super) fn new(path: &'a str) -> Result<Self> {
        let target = Path::new(path);
        let is_svg = |name: &std::ffi::OsStr| name.eq_ignore_ascii_case("svg");
        let is_folder = path.ends_with(is_separator) || target.is_dir();
        let allowed = match target.extension() {
            Some(extension) => is_svg(extension) != is_folder,
            None => target
                .file_name()
                .is_none_or(|name| !name.eq_ignore_ascii_case(".svg")),
        };
        if path.is_empty() || path == "-" || !allowed {
            return Err(crate::opt_err_fmt(format_args!(
                "--overlay takes a folder or a .svg file, not '{path}'."
            )));
        }
        let folder = !target.extension().is_some_and(is_svg);
        refuse_links_and_files(if folder {
            Some(target)
        } else {
            target.parent()
        })?;
        Ok(Self {
            path,
            folder,
            first: None,
        })
    }

    pub(super) fn file(&self, number: PageNumber) -> PathBuf {
        let path = Path::new(self.path);
        if self.folder {
            path.join(format!("page-{}.svg", number.get()))
        } else if self.first == Some(number) {
            path.to_path_buf()
        } else {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            path.with_file_name(format!("{stem}-{}.svg", number.get()))
        }
    }

    pub(super) fn plan(&mut self, numbers: &[PageNumber], records: Option<&str>) -> Result<()> {
        self.first = numbers.first().copied();
        let records = records.map(Path::new);
        for &number in numbers {
            let file = self.file(number);
            if file.symlink_metadata().is_ok() {
                return Err(exists(&file));
            }
            if let Some(records) = records
                && let (Some(name), Some(other)) = (file.file_name(), records.file_name())
                && name.eq_ignore_ascii_case(other)
                && crate::convert::same_file(&file, records)
            {
                return Err(crate::opt_err_fmt(format_args!(
                    "-o and --overlay both write {}.",
                    file.display()
                )));
            }
        }
        Ok(())
    }

    pub(super) fn write(
        &self,
        input: &str,
        page: &Page,
        found: &PageUnderstanding,
        rollback: &mut Rollback,
    ) -> Result<()> {
        let boxes = found.overlay_boxes(input)?;
        let svg = render_overlay_svg(page, &boxes, &OverlayOptions::default())
            .map_err(|error| Error::Parse(format!("page {}: {error}", page.number.get()).into()))?;
        let file = self.file(page.number);
        rollback.parent_folder(&file)?;
        rollback
            .file(&file)
            .and_then(|mut out| out.write_all(svg.as_bytes()))
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => exists(&file),
                _ => shown_error(&file, "withFile", &error),
            })
    }
}

fn exists(file: &Path) -> Error {
    crate::opt_err_fmt(format_args!(
        "{} exists. Give --overlay a new name.",
        file.display()
    ))
}

fn refuse_links_and_files(path: Option<&Path>) -> Result<()> {
    let mut folder = PathBuf::new();
    for component in path.into_iter().flat_map(Path::components) {
        // A link directly below the root, as `/tmp` on macOS, belongs to the system.
        let below_root = cfg!(unix) && folder.has_root() && folder.parent().is_none();
        folder.push(component);
        if !matches!(component, Component::Normal(_)) {
            continue;
        }
        let refused = match fs::symlink_metadata(&folder) {
            Ok(metadata) if metadata.is_dir() || metadata.is_symlink() && below_root => continue,
            Ok(metadata) if metadata.is_symlink() => "a symbolic link",
            Ok(_) => "not a folder",
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(shown_error(&folder, "createDirectory", &error)),
        };
        return Err(crate::opt_err_fmt(format_args!(
            "--overlay takes a folder or a .svg file, but {} is {refused}.",
            folder.display()
        )));
    }
    Ok(())
}
