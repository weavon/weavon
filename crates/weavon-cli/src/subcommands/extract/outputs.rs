use crate::BoxError;
use crate::Result;
use crate::lists::CollectVec as _;
use std::fs::{self, File, Permissions};
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf, is_separator};

use weavon::error::io_error;
use weavon_pages::{OverlayOptions, Page, PageNumber, render_overlay_svg};
use weavon_understand::PageUnderstanding;

use crate::staged::{TEMPORARY, create_output, temp_path};
use crate::subcommands::document::{check_output_file, first_non_folder};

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

    fn file(&mut self, path: &Path, replaced: Option<Permissions>) -> std::io::Result<File> {
        let file = create_output(path, replaced)?;
        self.files.push(path.to_path_buf());
        Ok(file)
    }

    fn parent_folder(&mut self, path: &Path) -> Result<()> {
        let missing: Vec<&Path> = path
            .ancestors()
            .skip(1)
            .take_while(|folder| !folder.as_os_str().is_empty() && !folder.exists())
            .collect_vec();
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

fn shown_error(path: &Path, operation: &str, error: &std::io::Error) -> BoxError {
    io_error(&path.to_string_lossy(), operation, error).into()
}

pub(super) struct RecordFile<'a> {
    path: &'a str,
    permissions: Option<Permissions>,
    temporary: PathBuf,
}

impl<'a> RecordFile<'a> {
    pub(super) fn new(path: &'a str) -> Result<Self> {
        let permissions = check_output_file(path, "-o takes")?;
        let temporary = temp_path(TEMPORARY, Path::new(path))
            .map_err(|error| crate::io_err(&error.to_string()))?;
        Ok(Self {
            path,
            permissions,
            temporary,
        })
    }

    pub(super) fn create(&mut self, rollback: &mut Rollback) -> Result<File> {
        rollback.parent_folder(&self.temporary)?;
        Ok(rollback
            .file(&self.temporary, self.permissions.take())
            .map_err(|error| io_error(self.path, "withFile", &error))?)
    }

    pub(super) fn publish(&self) -> Result<()> {
        Ok(fs::rename(&self.temporary, self.path)
            .map_err(|error| io_error(self.path, "withFile", &error))?)
    }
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
            return Err(opt_err!(
                "--overlay takes a folder or a .svg file, not '{}'.",
                path
            ));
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
            path.join(weavon_data::wrap_u64(
                "page-",
                u64::from(number.get()),
                ".svg",
            ))
        } else if self.first == Some(number) {
            path.to_path_buf()
        } else {
            let stem = path.file_stem().unwrap_or_default().to_string_lossy();
            path.with_file_name(weavon_data::concat4(
                &stem,
                "-",
                &weavon_data::u64_str(u64::from(number.get())),
                ".svg",
            ))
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
                return Err(opt_err!("-o and --overlay both write {}.", display: file.display()));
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
        let svg =
            render_overlay_svg(page, &boxes, &OverlayOptions::default()).map_err(|error| {
                crate::parse_err(&say!("page {}: {}", display: page.number.get(), error))
            })?;
        let file = self.file(page.number);
        rollback.parent_folder(&file)?;
        rollback
            .file(&file, None)
            .and_then(|mut out| out.write_all(svg.as_bytes()))
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => exists(&file),
                _ => shown_error(&file, "withFile", &error),
            })
    }
}

fn exists(file: &Path) -> BoxError {
    opt_err!("{} exists. Give --overlay a new name.", display: file.display())
}

fn refuse_links_and_files(path: Option<&Path>) -> Result<()> {
    let Some((folder, metadata)) = first_non_folder(path)? else {
        return Ok(());
    };
    let refused = if metadata.is_symlink() {
        "a symbolic link"
    } else {
        "not a folder"
    };
    Err(opt_err!(
        "--overlay takes a folder or a .svg file, but {} is {}.",
        display: folder.display(),
        refused
    ))
}
