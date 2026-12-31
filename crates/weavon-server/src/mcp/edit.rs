use std::ffi::{OsStr, OsString};
use std::fs::Permissions;
use std::io::{self, Write as _};
use std::path::{Component, Path, PathBuf};
use std::rc::Rc;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::SliceExt as _;

#[cfg(unix)]
use nix::errno::Errno;
use weavon::Context;
use weavon_core::revision::Sha256Digest;
use weavon_core::{OpenFolder, PathKind, PinnedRoot};

use super::document::{ITEMS_PER_DEADLINE_CHECK, comma_member, is_docx, parse_bytes};
use super::handlers::{input_format, io_error, leaves_root, outside_root};
use super::lock::{Busy, FolderLock, retry};
use super::tools::{Out, ToolError};
use super::{Args, McpServer, is_binary_format, too_large};
use crate::rpc::quote as q;

#[cfg(feature = "office-edit")]
mod docx;

#[cfg(feature = "office-edit")]
fn not_editable() -> &'static str {
    cold!("edit changes UTF-8 text files and DOCX files only")
}
#[cfg(not(feature = "office-edit"))]
fn not_editable() -> &'static str {
    cold!("edit changes UTF-8 text files only")
}

struct Edited {
    bytes: Vec<u8>,
    changes_json: String,
}

enum Destination {
    NewFile(String),
    Source { expected: Sha256Digest },
}

struct Target {
    folder: Rc<OpenFolder>,
    name: OsString,
    shown: String,
    permissions: Permissions,
}

impl McpServer {
    #[inline(never)]
    pub(super) fn edit(&self, a: Args<'_>, cx: &mut Context) -> Result<Out, ToolError> {
        let path = a.need("path")?;
        let operation = a.str("operation").unwrap_or("replace-text");
        let office = matches!(operation, "cell" | "set-cell" | "commit");
        if !office && operation != "replace-text" {
            return Err(ToolError::option("Unknown edit operation."));
        }
        let (old, new) = if office {
            if a.str("old").is_some() || a.str("new").is_some() || a.flag("replace_all") {
                return Err(ToolError::option("Use value for this operation."));
            }
            ("", "")
        } else {
            (a.need("old")?, a.need("new")?)
        };
        let dry_run = a.flag("dry_run");
        let Some(root) = &self.pinned_root else {
            return Err(ToolError::option(cold!(
                "edit is off in sandbox mode; start weavon mcp with --root"
            )));
        };
        if !dry_run && !self.config.allow_write {
            return Err(ToolError::option(cold!(
                "edit needs --allow-write; `dry_run` writes nothing and needs no --allow-write"
            )));
        }
        if !office && old.is_empty() {
            return Err(ToolError::option(cold!("argument `old` must not be empty")));
        }
        let expected = match a.str("expect_sha256") {
            Some(hex) => Some(hex.parse::<Sha256Digest>().map_err(|_| {
                ToolError::option(cold!(
                    "argument `expect_sha256` must be 64 lowercase hexadecimal digits"
                ))
            })?),
            None => None,
        };
        let destination = match (a.flag("in_place"), a.str("output"), expected) {
            (true, Some(_), _) => {
                return Err(ToolError::option(cold!(
                    "give `output` or `in_place`, not both"
                )));
            }
            (true, None, Some(expected)) => Destination::Source { expected },
            (true, None, None) => {
                return Err(ToolError::option(cold!("`in_place` needs `expect_sha256`")));
            }
            (false, output, _) => {
                Destination::NewFile(output.map_or_else(|| edited_name(path), str::to_owned))
            }
        };
        let bytes = self.read_file(path, cx)?;
        let current = Sha256Digest::of(&bytes);
        if let Some(expected) = expected
            && expected != current
        {
            return Err(stale(path, &expected, &current));
        }
        let target = self.target(root, path, &destination, cx)?;
        let (
            Edited {
                bytes: edited,
                changes_json,
            },
            calculation,
        ) = if office {
            #[cfg(feature = "office-edit")]
            {
                write_office(path, &bytes, a, cx, self.calculator.as_ref())?
            }
            #[cfg(not(feature = "office-edit"))]
            return Err(ToolError::option(
                "This edit needs the office-edit feature.",
            ));
        } else {
            (replace(path, &bytes, old, new, a, cx)?, None)
        };

        let result = Sha256Digest::of(&edited);
        let undo = match &destination {
            Destination::Source { .. } if !dry_run => Some(undo_name(path, &current)),
            _ => None,
        };
        if !dry_run {
            publish(root, path, &destination, &target, &bytes, &edited, cx)?;
        }
        let output = match &destination {
            Destination::NewFile(output) => output.as_str(),
            Destination::Source { .. } => path,
        };
        Ok(Out::Members(say!(
            r#""old_sha256":"{}","new_sha256":"{}","output_path":{},"in_place":{},"dry_run":{}{}{},"changes":[{}]"#,
            &current.to_string(),
            &result.to_string(),
            &q(output),
            if matches!(destination, Destination::Source { .. }) {
                "true"
            } else {
                "false"
            },
            if dry_run { "true" } else { "false" },
            &comma_member("undo_path", undo.as_deref()),
            &comma_member("calculation", calculation),
            &changes_json,
        )))
    }

    #[inline(never)]
    fn target(
        &self,
        root: &PinnedRoot,
        path: &str,
        destination: &Destination,
        cx: &mut Context,
    ) -> Result<Target, ToolError> {
        let (argument, shown) = match destination {
            Destination::NewFile(output) => ("output", output.as_str()),
            Destination::Source { .. } => ("path", path),
        };
        let name = shown.at(shown
            .rfind(std::path::is_separator)
            .map_or(0, |end| end + 1)..);
        let full = self.full_path(shown)?;
        let mut parts = Path::new(name).components();
        let (Some(Component::Normal(_)), None, Some(folder)) =
            (parts.next(), parts.next(), Path::new(&full).parent())
        else {
            return Err(ToolError::option(weavon_data::concat3(
                "argument `",
                argument,
                "` must end with a file name",
            )));
        };
        let folder = folder.to_string_lossy();
        let folder = match cx.host().path_kind(&folder, true) {
            Ok(PathKind::Directory) => cx
                .host()
                .canonical_path(&folder)
                .map_err(|error| error.kind()),
            Ok(PathKind::Missing) => Err(io::ErrorKind::NotFound),
            Ok(_) => Err(io::ErrorKind::NotADirectory),
            Err(error) => Err(error.kind()),
        }
        .map_err(|kind| write_error(shown, kind))?;
        let folder = root
            .open_folder(Path::new(folder.as_str()))
            .map_err(|error| write_error(shown, error.kind()))?;
        let permissions = retry(cx, |cx, busy| {
            match (destination, folder.kind(name.as_ref())) {
                (Destination::NewFile(_), Ok(PathKind::Missing))
                | (Destination::Source { .. }, Ok(PathKind::File)) => {}
                (Destination::NewFile(_), Ok(_)) => return Err(exists(shown)),
                (Destination::Source { .. }, Ok(_)) => {
                    return Err(ToolError::option(weavon_data::concat2(
                        path,
                        " is not a regular file",
                    )));
                }
                (_, Err(error)) => {
                    busy.note(&error);
                    return Err(write_error(shown, error.kind()));
                }
            }
            let source = self.full_path(path)?;
            file_permissions(root, &source, cx).map_err(|error| {
                busy.note(&error);
                io_error(path, error.kind(), cx.limits.max_input_size)
            })
        })?;
        #[cfg(unix)]
        let read_only = std::os::unix::fs::PermissionsExt::mode(&permissions) & 0o200 == 0;
        #[cfg(not(unix))]
        let read_only = permissions.readonly();
        if matches!(destination, Destination::Source { .. }) && read_only {
            return Err(write_error(path, io::ErrorKind::PermissionDenied));
        }
        Ok(Target {
            folder: Rc::new(folder),
            name: name.into(),
            shown: shown.to_owned(),
            permissions: writable(permissions),
        })
    }
}

#[inline(never)]
fn file_permissions(root: &PinnedRoot, path: &str, cx: &mut Context) -> io::Result<Permissions> {
    let path = cx.host().canonical_path(path)?;
    let path = Path::new(path.as_str());
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(io::ErrorKind::IsADirectory.into());
    };
    let file = root.open_folder(folder)?.open_file(name)?;
    Ok(file.metadata()?.permissions())
}

#[inline(never)]
fn publish(
    root: &PinnedRoot,
    path: &str,
    destination: &Destination,
    target: &Target,
    source: &[u8],
    bytes: &[u8],
    cx: &mut Context,
) -> Result<(), ToolError> {
    let temporary = stage(root, cx, target, bytes)?;
    let published = match destination {
        Destination::NewFile(_) => link_or_create(
            root,
            &temporary,
            target,
            bytes,
            OpenFolder::hard_link,
            || Err(exists(&target.shown)),
        ),
        Destination::Source { expected } => {
            let undo = Target {
                folder: Rc::clone(&target.folder),
                name: undo_path(target.name.as_ref(), expected).into(),
                shown: undo_name(path, expected),
                permissions: target.permissions.clone(),
            };
            replace_if_unchanged(
                root,
                expected,
                target,
                cx,
                |cx| save_undo(root, cx, &undo, source),
                || target.folder.rename(&temporary, &target.name),
                sync_folder,
            )
        }
    };
    if published.is_err() {
        let _ = target.folder.remove_file(&temporary);
    }
    published
}

fn replace_if_unchanged(
    root: &PinnedRoot,
    expected: &Sha256Digest,
    target: &Target,
    cx: &mut Context,
    save_undo: impl FnOnce(&mut Context) -> Result<(), ToolError>,
    rename: impl Fn() -> io::Result<()>,
    sync_folder: impl Fn(&OpenFolder) -> io::Result<()>,
) -> Result<(), ToolError> {
    let shown = target.shown.as_str();
    let folder = target.folder.as_ref();
    let _lock = FolderLock::take(folder, shown, cx)?;
    let check_source = |cx: &mut Context, busy: &mut Busy| {
        let current = Sha256Digest::of(&read_target(root, target, cx, busy)?);
        if current == *expected {
            Ok(())
        } else {
            Err(stale(shown, expected, &current))
        }
    };
    retry(cx, check_source)?;
    save_undo(cx)?;
    sync_folder(folder).map_err(|error| write_error(shown, error.kind()))?;
    retry(cx, |cx, busy| {
        check_source(cx, busy)?;
        rename().map_err(|error| {
            busy.note(&error);
            write_error(shown, error.kind())
        })
    })?;
    sync_folder(folder).map_err(|_| not_synced(shown))
}

#[cfg(feature = "office-edit")]
fn parse_json_number(raw: &str) -> Option<f64> {
    let bytes = raw.as_bytes();
    let mut i = usize::from(bytes.first() == Some(&b'-'));
    match bytes.get(i)? {
        b'0' => i += 1,
        b'1'..=b'9' => {
            i += 1;
            while bytes.get(i).is_some_and(u8::is_ascii_digit) {
                i += 1;
            }
        }
        _ => return None,
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
            return None;
        }
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if !bytes.get(i).is_some_and(u8::is_ascii_digit) {
            return None;
        }
        while bytes.get(i).is_some_and(u8::is_ascii_digit) {
            i += 1;
        }
    }
    (i == bytes.len())
        .then(|| raw.parse::<f64>().ok().filter(|n| n.is_finite()))
        .flatten()
}

#[inline(never)]
#[cfg(feature = "office-edit")]
fn write_office(
    path: &str,
    bytes: &[u8],
    a: Args<'_>,
    cx: &Context,
    calculator: Option<&super::CalculatorService>,
) -> Result<(Edited, Option<&'static str>), ToolError> {
    use weavon::edit::{self, CellValue, Decision, calculation::Calculation};
    let ops = if a.str("operation") == Some("commit") {
        let raw = a.need("value")?;
        edit::commit_ops(path, bytes, a.str("address"), raw, 16 << 20)?
    } else {
        let value = match a.str("type") {
            Some("empty") => match a.str("value") {
                None | Some("") => CellValue::Empty,
                Some(_) => return Err(ToolError::option("Invalid cell type.")),
            },
            kind => {
                let raw = a.need("value")?;
                match kind {
                    Some("text") => CellValue::Text(raw.into()),
                    Some("formula") => CellValue::Formula(raw.into()),
                    Some("number") => CellValue::Number(
                        raw.parse::<f64>()
                            .ok()
                            .filter(|n| n.is_finite())
                            .ok_or_else(|| ToolError::option("Invalid number."))?,
                    ),
                    Some("bool") => CellValue::Bool(
                        raw.parse()
                            .map_err(|_| ToolError::option("Invalid boolean."))?,
                    ),
                    None => parse_json_number(raw)
                        .map_or_else(|| CellValue::Text(raw.into()), CellValue::Number),
                    _ => return Err(ToolError::option("Invalid cell type.")),
                }
            }
        };
        vec![edit::cell_op(a.need("address")?, value)?]
    };
    if ops.is_empty() {
        return Err(ToolError::option("The checkout has no changes."));
    }
    cx.check_deadline()?;
    let mut calc = Calculation::new(
        calculator.map(|c| c.service.as_ref() as &dyn edit::calculation::Calculator),
        a.flag("recalculate"),
        calculator.map_or(0, |c| c.max_steps),
    );
    let Decision::Complete(result) = edit::execute_calculated(
        bytes,
        path,
        &ops,
        &Default::default(),
        a.need("operation")?,
        &mut calc,
    )?
    else {
        return Err(ToolError::new("E_AMBIGUOUS", "Ambiguous selection."));
    };
    cx.check_deadline()?;
    if !fits(result.bytes.len(), cx) {
        return Err(over_limit("edited file", cx));
    }
    let changes = result.receipt.changes_json();
    let changes_json = changes
        .trim()
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or_default()
        .to_owned();
    Ok((
        Edited {
            bytes: result.bytes,
            changes_json,
        },
        calc.status(),
    ))
}

fn replace(
    path: &str,
    bytes: &[u8],
    old: &str,
    new: &str,
    a: Args<'_>,
    cx: &mut Context,
) -> Result<Edited, ToolError> {
    if is_docx(a, bytes, path) {
        #[cfg(feature = "office-edit")]
        return docx::replace(path, bytes, old, new, a, cx);
        #[cfg(not(feature = "office-edit"))]
        return Err(ToolError::option(cold!(
            "a DOCX edit needs a build with the office-edit feature"
        )));
    }
    if has_binary_format(a, bytes, path) {
        return Err(ToolError::option(not_editable()));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ToolError::option(not_editable()))?;
    let parsed = parse_bytes(Some(path), bytes, a, cx);
    let (parsed, range) = if let Some(address) = a.str("address") {
        if a.str("expect_sha256").is_none() {
            return Err(ToolError::option(cold!("`address` needs `expect_sha256`")));
        }
        let analysis = a.need("analysis_id")?;
        let doc = parsed?;
        if doc.revision().analysis.segmentation_version != analysis {
            return Err(ToolError::new(
                "E_ADDRESS_STALE",
                cold!("The block analysis changed. Read the file again."),
            )
            .untrusted());
        }
        let index = doc.resolve_block(address)?;
        let range = doc
            .block_range(index)
            .ok_or_else(|| ToolError::option(cold!("This block has no source range.")))?;
        (Some(doc), raw_range(text, range))
    } else {
        if a.str("analysis_id").is_some() {
            return Err(ToolError::option(cold!("`analysis_id` needs `address`")));
        }
        (parsed.ok(), 0..text.len())
    };
    let scope = a.str("address").unwrap_or(path);
    let selection = text
        .get(range.clone())
        .ok_or_else(|| ToolError::option(cold!("The source range is invalid.")))?;
    let replaced = match selection.matches(old).count() {
        0 => return Err(no_match(scope)),
        count if count > 1 && !a.flag("replace_all") => return Err(ambiguous(scope, count)),
        count => count,
    };
    let size = new
        .len()
        .checked_mul(replaced)
        .and_then(|added| (text.len() - old.len() * replaced).checked_add(added))
        .filter(|&size| fits(size, cx))
        .ok_or_else(|| over_limit("edited file", cx))?;
    let mut edited = String::with_capacity(size);
    let mut changes = String::new();
    let mut cursor = DecodeCursor::new(text);
    let mut copied = 0;
    for (number, (offset, _)) in selection.match_indices(old).enumerate() {
        let offset = offset + range.start;
        if number % ITEMS_PER_DEADLINE_CHECK == 0 {
            cx.check_deadline()?;
        }
        edited.push_str(text.at(copied..offset));
        edited.push_str(new);
        copied = offset + old.len();
        let Place {
            line,
            decoded_offset,
        } = cursor.advance(offset);
        let address = parsed.as_ref().and_then(|p| {
            p.block_at(decoded_offset)
                .and_then(|index| p.address(index))
        });
        if number > 0 {
            changes.push(',');
        }
        changes.push_str(&weavon_data::concat4(
            r#"{"line":"#,
            &line.to_string(),
            &comma_member("address", address.as_deref()),
            "}",
        ));
        if !fits(changes.len(), cx) {
            return Err(over_limit("list of changes", cx));
        }
    }
    edited.push_str(text.at(copied..));
    Ok(Edited {
        bytes: edited.into_bytes(),
        changes_json: changes,
    })
}

/// The name of the undo copy that an edit in place keeps, as the command
/// line names it. `a.md` with the SHA-256 `HASH` gets `a.HASH.undo`.
fn undo_name(path: &str, hash: &Sha256Digest) -> String {
    undo_path(Path::new(path), hash)
        .to_string_lossy()
        .into_owned()
}

fn undo_path(path: &Path, hash: &Sha256Digest) -> PathBuf {
    path.with_extension(weavon_data::concat2(&hash.to_string(), ".undo"))
}

/// Saves `source` as the undo copy.
#[inline(never)]
fn save_undo(
    root: &PinnedRoot,
    cx: &mut Context,
    undo: &Target,
    source: &[u8],
) -> Result<(), ToolError> {
    let temporary = stage(root, cx, undo, source)?;
    link_or_create(
        root,
        &temporary,
        undo,
        source,
        OpenFolder::hard_link,
        || {
            let regular = matches!(undo.folder.kind(&undo.name), Ok(PathKind::File));
            if !regular {
                return Err(ToolError::new(
                    "E_IO",
                    say!(
                        "{} exists and is not a regular file; move it, then repeat the edit",
                        &undo.shown
                    ),
                ));
            }
            read_back(undo, &undo.name, source).map_err(|_| {
                ToolError::new(
                    "E_IO",
                    say!(
                        "{} exists and holds other data; move it, then repeat the edit",
                        &undo.shown
                    ),
                )
            })
        },
    )
}

/// Writes `bytes` to a new temporary file next to `target` and checks that
/// the file reads back the same.
#[inline(never)]
fn stage(
    root: &PinnedRoot,
    cx: &mut Context,
    target: &Target,
    bytes: &[u8],
) -> Result<OsString, ToolError> {
    let random = cx.host().random_bytes(8);
    let random = random.iter().fold(0, |n, &byte| n << 8 | u64::from(byte));
    let mut name = String::from(".wv.");
    weavon_data::push_hex(&mut name, random, 16, false);
    name.push_str(".tmp");
    let temporary = OsString::from(name);
    let refused = |error: io::Error| write_error(&target.shown, error.kind());
    root.check_place(&target.folder).map_err(refused)?;
    create(target, &temporary, bytes).map_err(refused)?;
    read_back(target, &temporary, bytes)
        .and_then(|()| root.check_place(&target.folder).map_err(refused))
        .inspect_err(|_| {
            let _ = target.folder.remove_file(&temporary);
        })?;
    Ok(temporary)
}

fn has_binary_format(a: Args<'_>, bytes: &[u8], path: &str) -> bool {
    weavon::is_binary_input(bytes)
        || input_format(a, bytes, Some(path)).is_ok_and(|format| is_binary_format(&format))
}

fn fits(size: usize, cx: &Context) -> bool {
    u64::try_from(size).is_ok_and(|size| size <= cx.limits.max_output_size)
}

/// Makes the new file `target` a hard link to `temporary`, then removes
/// `temporary`. When `target` exists, `existing` gives the result. Only a
/// file system with no hard links gets a new file in place of the link.
fn link_or_create(
    root: &PinnedRoot,
    temporary: &OsStr,
    target: &Target,
    bytes: &[u8],
    hard_link: fn(&OpenFolder, &OsStr, &OsStr) -> io::Result<()>,
    existing: impl Fn() -> Result<(), ToolError>,
) -> Result<(), ToolError> {
    let (folder, name) = (&target.folder, target.name.as_os_str());
    let refused = |error: io::Error| write_error(&target.shown, error.kind());
    let linked = hard_link(folder, temporary, name);
    let _ = folder.remove_file(temporary);
    match linked {
        Err(error) if no_hard_links(&error) => {}
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return existing(),
        linked => return linked.map_err(refused),
    }
    root.check_place(folder).map_err(refused)?;
    match create(target, name, bytes) {
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => return existing(),
        created => created.map_err(refused)?,
    }
    read_back(target, name, bytes).inspect_err(|_| {
        let _ = folder.remove_file(name);
    })
}

/// On a file system with no hard links, such as FAT or exFAT, Linux gives
/// `EPERM` and macOS gives `ENOTSUP`.
fn no_hard_links(error: &io::Error) -> bool {
    #[cfg(unix)]
    if let Some(code) = error.raw_os_error()
        && [Errno::EPERM, Errno::ENOTSUP, Errno::EOPNOTSUPP].contains(&Errno::from_raw(code))
    {
        return true;
    }
    matches!(
        error.kind(),
        io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
    )
}

fn read_target(
    root: &PinnedRoot,
    target: &Target,
    cx: &mut Context,
    busy: &mut Busy,
) -> Result<Vec<u8>, ToolError> {
    let limit = cx.limits.max_input_size;
    let max_input = usize::try_from(limit).unwrap_or(usize::MAX);
    root.check_place(&target.folder)
        .and_then(|()| target.folder.read_file(&target.name, max_input))
        .map_err(|error| {
            busy.note(&error);
            io_error(&target.shown, error.kind(), limit)
        })
}

/// A folder with no read permission does not open, and a file system can
/// refuse to sync a folder. The edit continues with no sync in these cases.
#[cfg(unix)]
fn sync_folder(folder: &OpenFolder) -> io::Result<()> {
    folder
        .open_to_list()
        .and_then(|folder| folder.sync_all())
        .or_else(|error| {
            let cannot_sync = error.raw_os_error().is_some_and(|code| {
                [
                    Errno::EACCES,
                    Errno::EINVAL,
                    Errno::ENOTSUP,
                    Errno::EOPNOTSUPP,
                ]
                .contains(&Errno::from_raw(code))
            });
            if cannot_sync { Ok(()) } else { Err(error) }
        })
}

#[cfg(not(unix))]
fn sync_folder(_: &OpenFolder) -> io::Result<()> {
    Ok(())
}

#[inline(never)]
fn read_back(target: &Target, name: &OsStr, bytes: &[u8]) -> Result<(), ToolError> {
    let shown = target.shown.as_str();
    let max_bytes = bytes.len().saturating_add(1);
    match target.folder.read_file(name, max_bytes) {
        Ok(written) if written == bytes => Ok(()),
        Ok(_) => Err(ToolError::new(
            "E_IO",
            say!("{}: the written file does not read back the same", shown),
        )),
        Err(error) => Err(write_error(shown, error.kind())),
    }
}

#[inline(never)]
fn create(target: &Target, name: &OsStr, bytes: &[u8]) -> io::Result<()> {
    let mut file = target.folder.create_file(name, 0o600)?;
    let written = file.write_all(bytes).and_then(|()| {
        // A file system without Unix permissions can refuse the change.
        let _ = file.set_permissions(target.permissions.clone());
        file.sync_all()
    });
    if written.is_err() {
        drop(file);
        let _ = target.folder.remove_file(name);
    }
    written
}

fn writable(source: Permissions) -> Permissions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        Permissions::from_mode((source.mode() & 0o777) | 0o200)
    }
    #[cfg(not(unix))]
    {
        let mut permissions = source;
        #[allow(
            clippy::permissions_set_readonly_false,
            reason = "Windows has no mode bits; copy outputs must stay writable"
        )]
        permissions.set_readonly(false);
        permissions
    }
}

fn raw_range(text: &str, range: std::ops::Range<usize>) -> std::ops::Range<usize> {
    let bom = if text.starts_with('\u{feff}') { 3 } else { 0 };
    let mut raw = range.start + bom..range.end + bom;
    for (at, _) in text.match_indices("\r\n") {
        if at >= raw.end {
            break;
        }
        if at < raw.start {
            raw.start += 1;
        }
        raw.end += 1;
    }
    raw
}

pub(super) fn map_spans(raw: &str, diagnostics: &mut [weavon::Diagnostic]) {
    let mut offsets: Vec<_> = diagnostics
        .iter_mut()
        .filter_map(|d| d.primary.as_mut())
        .flat_map(|span| [&mut span.start, &mut span.end])
        .collect();
    offsets.sort_cold_by_key(|offset| **offset);
    let mut cursor = DecodeCursor::new(raw);
    for offset in offsets {
        *offset = cursor.advance(*offset as usize).decoded_offset as u32;
    }
}

struct DecodeCursor<'t> {
    bytes: &'t [u8],
    at: usize,
    line: usize,
    removed: usize,
}

struct Place {
    line: usize,
    decoded_offset: usize,
}

impl<'t> DecodeCursor<'t> {
    fn new(text: &'t str) -> Self {
        DecodeCursor {
            bytes: text.as_bytes(),
            at: 0,
            line: 1,
            removed: if text.starts_with('\u{feff}') { 3 } else { 0 },
        }
    }

    fn advance(&mut self, raw_offset: usize) -> Place {
        let walked = self.bytes.get(self.at..raw_offset).unwrap_or_default();
        for (index, byte) in walked.iter().enumerate() {
            match byte {
                b'\r' if self.bytes.get(self.at + index + 1) == Some(&b'\n') => self.removed += 1,
                b'\n' | b'\r' => self.line += 1,
                _ => {}
            }
        }
        self.at = self.at.max(raw_offset);
        Place {
            line: self.line,
            decoded_offset: raw_offset.saturating_sub(self.removed),
        }
    }
}

fn edited_name(path: &str) -> String {
    let name = path.rfind(std::path::is_separator).map_or(0, |end| end + 1);
    match path.at(name..).rfind('.') {
        Some(dot) if dot > 0 => {
            let (stem, extension) = path.split_at(name + dot);
            weavon_data::concat3(stem, ".edited", extension)
        }
        _ => weavon_data::concat2(path, ".edited"),
    }
}

#[cold]
#[inline(never)]
fn over_limit(what: &str, cx: &Context) -> ToolError {
    ToolError::limit(too_large(
        what,
        cx.limits.max_output_size,
        cx.limits.max_input_size,
    ))
}

#[cold]
#[inline(never)]
fn no_match(scope: &str) -> ToolError {
    ToolError::new(
        "E_NO_MATCH",
        weavon_data::concat2(scope, " does not hold `old`"),
    )
}

#[cold]
#[inline(never)]
fn ambiguous(scope: &str, count: usize) -> ToolError {
    ToolError::new(
        "E_AMBIGUOUS",
        say!(
            "{} holds `old` {} times; give more text in `old`, or set `replace_all`",
            scope,
            &count.to_string(),
        ),
    )
}

#[cold]
#[inline(never)]
fn exists(shown: &str) -> ToolError {
    ToolError::option(say!(
        "{} exists; give another `output`, or `in_place` with `expect_sha256`",
        shown
    ))
}

#[cold]
#[inline(never)]
fn not_synced(shown: &str) -> ToolError {
    ToolError::new(
        "E_IO",
        say!(
            "{} has the edit, but its folder did not sync to the disk; read the file again",
            shown
        ),
    )
}

#[cold]
#[inline(never)]
fn stale(path: &str, expected: &Sha256Digest, current: &Sha256Digest) -> ToolError {
    ToolError::new(
        "E_ADDRESS_STALE",
        say!(
            "the SHA-256 of {} is {}, not the expected {}",
            path,
            &current.to_string(),
            &expected.to_string(),
        ),
    )
    .untrusted()
}

#[cold]
#[inline(never)]
pub(super) fn write_error(path: &str, kind: io::ErrorKind) -> ToolError {
    let reason = match kind {
        io::ErrorKind::PermissionDenied if leaves_root(path) => return outside_root(path),
        io::ErrorKind::PermissionDenied => cold!("permission denied"),
        io::ErrorKind::ReadOnlyFilesystem => cold!("the file system is read-only"),
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => cold!("the disk is full"),
        io::ErrorKind::IsADirectory => cold!("is a folder"),
        io::ErrorKind::NotFound => cold!("its folder does not exist"),
        io::ErrorKind::InvalidFilename => cold!("the file name is too long or not valid"),
        io::ErrorKind::Unsupported => cold!("the file system cannot make the file"),
        _ => cold!("cannot be written"),
    };
    ToolError::new("E_IO", weavon_data::concat3(path, ": ", reason))
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::mcp::lock::access_denied;
    use crate::mcp::{MIB, McpConfig, structured, temp_root};

    pub(super) fn writer(root: &std::path::Path) -> McpServer {
        McpServer::new(McpConfig {
            root: Some(root.to_path_buf()),
            allow_write: true,
            ..McpConfig::default()
        })
        .unwrap()
    }

    pub(super) fn sha256(bytes: &[u8]) -> String {
        Sha256Digest::of(bytes).to_string()
    }

    pub(super) fn names(root: &std::path::Path) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    pub(super) fn refusal(root: &Value) -> (&str, &str) {
        let diagnostic = &root["diagnostics"][0];
        (
            diagnostic["code"].as_str().unwrap(),
            diagnostic["message"].as_str().unwrap(),
        )
    }

    fn target(server: &McpServer, file: &Path, shown: &str) -> Target {
        let folder = std::fs::canonicalize(file.parent().unwrap()).unwrap();
        let folder = server.pinned_root.as_ref().unwrap().open_folder(&folder);
        Target {
            folder: Rc::new(folder.unwrap()),
            name: file.file_name().unwrap().to_owned(),
            shown: shown.to_owned(),
            permissions: std::fs::metadata(file).unwrap().permissions(),
        }
    }

    #[cfg(feature = "office-edit")]
    #[test]
    fn checkout_can_only_commit_to_the_same_selection() {
        let root = temp_root("edit-commit");
        let source = include_bytes!(
            "../../../../conformance/fixtures/reader-baseline/xlsx-inline-cells.xlsx"
        );
        std::fs::write(root.join("book.xlsx"), source).unwrap();
        let server = writer(&root);
        let (failed, view) = structured(
            &server,
            "read",
            json!({"path":"book.xlsx","checkout":true,"address":"Stock/B2"}),
        );
        assert!(!failed, "{view}");
        let (header, _) = view["text"]
            .as_str()
            .unwrap()
            .split_once("#s01.B2 ")
            .unwrap();
        let edited = format!("{header}#s01.B2 number 42\n");
        let mut args = json!({"path":"book.xlsx","operation":"commit","value":edited,"address":"Stock/A2","output":"changed.xlsx"});
        assert!(structured(&server, "edit", args.clone()).0);
        assert!(!root.join("changed.xlsx").exists());
        args["address"] = json!("Stock/B2");
        let (failed, receipt) = structured(&server, "edit", args);
        assert!(!failed, "{receipt}");
        let (failed, view) = structured(
            &server,
            "read",
            json!({"path":"changed.xlsx","address":"Stock/B2"}),
        );
        assert!(!failed, "{view}");
        assert_eq!(view["text"], "42");
        std::fs::remove_dir_all(root).unwrap();
    }

    #[cfg(feature = "office-edit")]
    #[test]
    fn both_cell_operations_use_the_pinned_copy_publisher() {
        let root = temp_root("edit-cell");
        let source = include_bytes!(
            "../../../../conformance/fixtures/reader-baseline/xlsx-inline-cells.xlsx"
        );
        std::fs::write(root.join("book.xlsx"), source).unwrap();
        let server = writer(&root);
        for op in ["cell", "set-cell"] {
            let (failed, receipt) = structured(
                &server,
                "edit",
                json!({"operation":op,"path":"book.xlsx","address":"Stock/B2","value":"42","type":"number","output":format!("{op}.xlsx")}),
            );
            assert!(!failed, "{receipt}");
            assert_eq!(receipt["changes"].as_array().unwrap().len(), 1);
        }
        assert_eq!(
            std::fs::read(root.join("cell.xlsx")).unwrap(),
            std::fs::read(root.join("set-cell.xlsx")).unwrap()
        );
        assert_eq!(
            std::fs::read(root.join("book.xlsx")).unwrap(),
            source.as_slice()
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    const TEXT: &str = "# Terms\n\nPay in 30 days.\n";

    #[test]
    fn an_edit_of_a_file_that_is_not_editable_names_what_edit_changes() {
        let root = temp_root("edit-binary");
        let server = writer(&root);
        for name in ["a.docx", "a.png"] {
            std::fs::write(root.join(name), b"\x89 30").unwrap();
        }
        std::fs::write(root.join("text.DOCX"), "Pay in 30 days.").unwrap();
        let refused = |path: &str| {
            let args = json!({"path": path, "old": "30", "new": "60"});
            let (failed, refused) = structured(&server, "edit", args);
            assert!(failed, "{refused}");
            let (code, message) = refusal(&refused);
            (code.to_owned(), message.to_owned())
        };
        let (code, message) = refused("a.png");
        assert_eq!(code, "E_OPTION");
        assert!(message.contains("UTF-8 text files"), "{message}");
        assert!(!message.contains("office-edit"), "{message}");
        for docx in ["a.docx", "text.DOCX"] {
            let (code, message) = refused(docx);
            if cfg!(feature = "office-edit") {
                assert_eq!(code, "E_PARSE", "{message}");
            } else {
                assert_eq!(code, "E_OPTION");
                assert!(message.contains("office-edit"), "{message}");
            }
        }
        assert_eq!(names(&root), ["a.docx", "a.png", "text.DOCX"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_edit_refuses_a_pdf_that_is_also_valid_utf8() {
        let root = temp_root("edit-ascii-pdf");
        let pdf = std::fs::read(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../weavon-c/tests/parity/addresses/report.pdf"),
        )
        .unwrap();
        assert!(pdf.is_ascii());
        let late_header = [b"\n".as_slice(), &pdf].concat();
        let server = writer(&root);
        for (name, bytes) in [
            ("report.pdf", &pdf),
            ("report.txt", &pdf),
            ("late.pdf", &late_header),
        ] {
            std::fs::write(root.join(name), bytes).unwrap();
            let args = json!({"path": name, "old": "30 days", "new": "60 days"});
            let (failed, refused) = structured(&server, "edit", args);
            assert!(failed, "{name}: {refused}");
            assert_eq!(refusal(&refused), ("E_OPTION", not_editable()), "{name}");
        }
        assert_eq!(names(&root), ["late.pdf", "report.pdf", "report.txt"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_edit_writes_a_checked_copy_and_does_not_replace_a_file() {
        let root = temp_root("edit-copy");
        std::fs::write(root.join("a.md"), TEXT).unwrap();
        let server = writer(&root);
        let args = json!({"path": "a.md", "old": "30 days", "new": "45 days"});
        let (failed, receipt) = structured(&server, "edit", args.clone());
        assert!(!failed, "{receipt}");
        let edited = TEXT.replace("30 days", "45 days");
        assert_eq!(
            std::fs::read_to_string(root.join("a.edited.md")).unwrap(),
            edited
        );
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), TEXT);
        assert_eq!(
            receipt,
            json!({
                "schema": "weavon.mcp.edit",
                "schema_version": "1.0",
                "untrusted": true,
                "old_sha256": sha256(TEXT.as_bytes()),
                "new_sha256": sha256(edited.as_bytes()),
                "output_path": "a.edited.md",
                "in_place": false,
                "dry_run": false,
                "changes": [{"address": "a.md#b2", "line": 3}]
            })
        );
        let (failed, again) = structured(&server, "edit", args);
        assert!(failed, "{again}");
        assert_eq!(refusal(&again).0, "E_OPTION");
        assert!(
            refusal(&again).1.starts_with("a.edited.md exists"),
            "{again}"
        );
        for output in ["a.md", "."] {
            let args = json!({"path": "a.md", "old": "30", "new": "60", "output": output});
            let (failed, refused) = structured(&server, "edit", args);
            assert!(failed, "{output}: {refused}");
        }
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), TEXT);
        assert_eq!(names(&root), ["a.edited.md", "a.md"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_address_limits_the_edit_to_one_block_of_one_revision() {
        let root = temp_root("edit-block");
        let original = "\u{feff}# Terms\r\n\r\n30 days.\r\n\r\n30 days.\r\n";
        std::fs::write(root.join("a.md"), original).unwrap();
        let server = writer(&root);
        let (_, read) = structured(&server, "read", json!({"address":"a.md#b3"}));
        let rev = &read["revision"];
        let args = json!({"path":"a.md","address":"b3","expect_sha256":rev["source_sha256"],
            "analysis_id":rev["analysis_id"],"old":"30 days","new":"45 days"});
        for (key, value, code) in [
            ("address", Some("b1"), "E_NO_MATCH"),
            ("address", Some("other.md#b3"), "E_ADDRESS"),
            ("address", None, "E_OPTION"),
            ("analysis_id", None, "E_OPTION"),
            ("analysis_id", Some("older"), "E_ADDRESS_STALE"),
            ("expect_sha256", None, "E_OPTION"),
        ] {
            let mut request = args.clone();
            if let Some(value) = value {
                request[key] = json!(value);
            } else {
                request.as_object_mut().unwrap().remove(key);
            }
            let (failed, result) = structured(&server, "edit", request);
            assert!(failed, "{result}");
            assert_eq!(refusal(&result).0, code, "{result}");
            assert_eq!(names(&root), ["a.md"]);
        }
        let (failed, result) = structured(&server, "edit", args);
        assert!(!failed, "{result}");
        assert_eq!(result["changes"], json!([{"line":5,"address":"a.md#b3"}]));
        assert_eq!(
            std::fs::read_to_string(root.join("a.edited.md")).unwrap(),
            "\u{feff}# Terms\r\n\r\n30 days.\r\n\r\n45 days.\r\n"
        );
        assert_eq!(
            std::fs::read_to_string(root.join("a.md")).unwrap(),
            original
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_clause_number_edits_a_section_of_one_block_and_no_other() {
        let root = temp_root("edit-clause");
        let original = "4.1 Pay in 30 days.\n\n4.2 A late payment has a fee.\n\nPay in 30 days.\n";
        std::fs::write(root.join("a.md"), original).unwrap();
        let server = writer(&root);
        let (_, read) = structured(&server, "read", json!({"address":"a.md#h4.1"}));
        assert_eq!(read["text"], "4.1 Pay in 30 days.");
        let rev = &read["revision"];
        let edit = |address: &str| {
            let args = json!({"path":"a.md","address":address,"expect_sha256":rev["source_sha256"],
                "analysis_id":rev["analysis_id"],"old":"30 days","new":"45 days"});
            structured(&server, "edit", args)
        };
        for (address, reason) in [
            (
                "h4.2",
                "the address `h4.2` names more than one block; \
                 give the address of one block that `inspect` lists",
            ),
            ("h9", "a.md has no heading or clause with the number 9."),
        ] {
            let (failed, result) = edit(address);
            assert!(failed, "{result}");
            assert_eq!(refusal(&result), ("E_ADDRESS", reason), "{result}");
            assert_eq!(names(&root), ["a.md"]);
        }
        let (failed, result) = edit("h4.1");
        assert!(!failed, "{result}");
        assert_eq!(
            std::fs::read_to_string(root.join("a.edited.md")).unwrap(),
            original.replacen("30 days", "45 days", 1)
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_block_edit_names_the_block_where_old_is_missing_or_repeated() {
        let root = temp_root("edit-block-miss");
        std::fs::write(root.join("e.md"), "# A\n\nbeta\n\ngamma gamma\n\ndelta\n").unwrap();
        let server = writer(&root);
        let (_, read) = structured(&server, "read", json!({"address":"e.md#b3"}));
        let rev = &read["revision"];
        let edit = |old: &str| {
            let args = json!({"path":"e.md","address":"e.md#b3","expect_sha256":rev["source_sha256"],
                "analysis_id":rev["analysis_id"],"old":old,"new":"x"});
            let (failed, result) = structured(&server, "edit", args);
            assert!(failed, "{result}");
            let (code, message) = refusal(&result);
            (code.to_owned(), message.to_owned())
        };
        assert_eq!(
            edit("beta"),
            ("E_NO_MATCH".into(), "e.md#b3 does not hold `old`".into())
        );
        assert_eq!(
            edit("gamma"),
            (
                "E_AMBIGUOUS".into(),
                "e.md#b3 holds `old` 2 times; give more text in `old`, or set `replace_all`".into()
            )
        );
        assert_eq!(names(&root), ["e.md"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_edit_in_place_needs_the_current_sha256() {
        let root = temp_root("edit-in-place");
        std::fs::write(root.join("a.md"), TEXT).unwrap();
        let server = writer(&root);
        let stale_hash = sha256(b"another text");
        let refusals = [
            (json!({"in_place": true}), "E_OPTION"),
            (
                json!({"in_place": true, "expect_sha256": "ABC"}),
                "E_OPTION",
            ),
            (
                json!({"in_place": true, "expect_sha256": stale_hash}),
                "E_ADDRESS_STALE",
            ),
            (
                json!({"in_place": true, "expect_sha256": sha256(TEXT.as_bytes()), "output": "b.md"}),
                "E_OPTION",
            ),
        ];
        for (extra, code) in refusals {
            let mut args = json!({"path": "a.md", "old": "30", "new": "60"});
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let (failed, refused) = structured(&server, "edit", args.clone());
            assert!(failed, "{args}: {refused}");
            assert_eq!(refusal(&refused).0, code, "{args}: {refused}");
        }
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), TEXT);
        let args = json!({"path": "a.md", "old": "30", "new": "60", "in_place": true, "expect_sha256": sha256(TEXT.as_bytes())});
        let (failed, receipt) = structured(&server, "edit", args.clone());
        assert!(!failed, "{receipt}");
        assert_eq!(receipt["in_place"], true);
        assert_eq!(receipt["output_path"], "a.md");
        let edited = std::fs::read(root.join("a.md")).unwrap();
        assert_eq!(edited, TEXT.replace("30", "60").as_bytes());
        assert_eq!(receipt["new_sha256"], sha256(&edited).as_str());
        let undo = format!("a.{}.undo", sha256(TEXT.as_bytes()));
        assert_eq!(receipt["undo_path"], undo.as_str());
        assert_eq!(std::fs::read_to_string(root.join(&undo)).unwrap(), TEXT);
        let (failed, repeated) = structured(&server, "edit", args.clone());
        assert!(failed, "{repeated}");
        assert_eq!(refusal(&repeated).0, "E_ADDRESS_STALE");
        assert_eq!(names(&root), [undo.as_str(), "a.md"]);

        std::fs::copy(root.join(&undo), root.join("a.md")).unwrap();
        let (failed, again) = structured(&server, "edit", args.clone());
        assert!(!failed, "{again}");
        assert_eq!(again["undo_path"], undo.as_str());
        assert_eq!(names(&root), [undo.as_str(), "a.md"]);

        std::fs::write(root.join("a.md"), TEXT).unwrap();
        std::fs::write(root.join(&undo), "other data").unwrap();
        let (failed, refused) = structured(&server, "edit", args.clone());
        assert!(failed, "{refused}");
        assert_eq!(
            refusal(&refused),
            (
                "E_IO",
                format!("{undo} exists and holds other data; move it, then repeat the edit")
                    .as_str()
            )
        );
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), TEXT);
        assert_eq!(names(&root), [undo.as_str(), "a.md"]);

        #[cfg(unix)]
        {
            std::fs::write(root.join("same.md"), TEXT).unwrap();
            std::fs::remove_file(root.join(&undo)).unwrap();
            std::os::unix::fs::symlink("same.md", root.join(&undo)).unwrap();
            let (failed, refused) = structured(&server, "edit", args);
            assert!(failed, "{refused}");
            assert_eq!(refusal(&refused).0, "E_IO", "{refused}");
            assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), TEXT);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn concurrent_edits_in_place_keep_each_reported_change() {
        const WORKERS: usize = 4;
        const EDITS: usize = 12;
        let root = temp_root("edit-concurrent");
        let file = root.join("log.md");
        std::fs::write(&file, "# Log\n\nEND\n").unwrap();
        let start = std::sync::Barrier::new(WORKERS);
        std::thread::scope(|scope| {
            for worker in 0..WORKERS {
                let (root, file, start) = (&root, &file, &start);
                scope.spawn(move || {
                    let server = writer(root);
                    start.wait();
                    for number in 0..EDITS {
                        loop {
                            let text = retry(&mut Context::pure(), |_, busy| {
                                std::fs::read(file).map_err(|error| {
                                    busy.note(&error);
                                    write_error("log.md", error.kind())
                                })
                            });
                            let hash = sha256(&text.unwrap());
                            let args = json!({"path": "log.md", "old": "END", "new": format!("w{worker}-{number}.\nEND"),
                                "in_place": true, "expect_sha256": hash});
                            let (failed, reply) = structured(&server, "edit", args);
                            if !failed {
                                break;
                            }
                            assert_eq!(refusal(&reply).0, "E_ADDRESS_STALE", "{reply}");
                        }
                    }
                });
            }
        });
        let text = std::fs::read_to_string(&file).unwrap();
        let lost: Vec<String> = (0..WORKERS * EDITS)
            .map(|index| format!("w{}-{}.", index / EDITS, index % EDITS))
            .filter(|change| text.lines().filter(|line| line == change).count() != 1)
            .collect();
        assert_eq!(lost, Vec::<String>::new(), "{text}");
        let mut undo_copies = 0;
        for name in names(&root).iter().filter(|name| *name != "log.md") {
            let saved = std::fs::read(root.join(name)).unwrap();
            assert_eq!(name, &format!("log.{}.undo", sha256(&saved)));
            undo_copies += 1;
        }
        assert_eq!(undo_copies, WORKERS * EDITS);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn of_concurrent_edits_of_one_revision_one_edit_succeeds() {
        const WORKERS: usize = 4;
        let root = temp_root("edit-one-revision");
        let file = root.join("a.md");
        let hash = sha256(TEXT.as_bytes());
        for round in 0..10 {
            std::fs::write(&file, TEXT).unwrap();
            let start = std::sync::Barrier::new(WORKERS);
            let written: Vec<String> = std::thread::scope(|scope| {
                let workers: Vec<_> = (0..WORKERS)
                    .map(|worker| {
                        let (root, start, hash) = (&root, &start, &hash);
                        scope.spawn(move || {
                            let server = writer(root);
                            let new = format!("{worker}{worker}");
                            let args = json!({"path": "a.md", "old": "30", "new": new,
                                "in_place": true, "expect_sha256": hash});
                            start.wait();
                            let (failed, reply) = structured(&server, "edit", args);
                            assert!(!failed || refusal(&reply).0 == "E_ADDRESS_STALE", "{reply}");
                            (!failed).then(|| TEXT.replace("30", &new))
                        })
                    })
                    .collect();
                workers
                    .into_iter()
                    .filter_map(|worker| worker.join().unwrap())
                    .collect()
            });
            assert_eq!(
                written,
                [std::fs::read_to_string(&file).unwrap()],
                "{round}"
            );
        }
        let undo = format!("a.{hash}.undo");
        assert_eq!(names(&root), [undo.as_str(), "a.md"]);
        assert_eq!(std::fs::read_to_string(root.join(undo)).unwrap(), TEXT);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_replacement_of_a_busy_file_waits_and_keeps_a_later_change() {
        type Rename = fn(&Path, &Path) -> io::Result<()>;
        let root = temp_root("edit-busy");
        let (file, staged) = (root.join("a.md"), root.join("staged"));
        let server = writer(&root);
        let mut cx = server.context(None, crate::mcp::tools::find("edit").unwrap());
        let busy_once: Rename = |from, to| {
            if std::fs::remove_file(to.with_file_name("busy")).is_ok() {
                return Err(access_denied());
            }
            std::fs::rename(from, to)
        };
        let changed_while_busy: Rename = |_, to| {
            std::fs::write(to, "changed")?;
            Err(access_denied())
        };
        let always_busy: Rename = |_, _| Err(access_denied());
        for (rename, refusal, text) in [
            (busy_once, None, "new"),
            (changed_while_busy, Some("E_ADDRESS_STALE"), "changed"),
            (always_busy, Some("permission denied"), TEXT),
        ] {
            std::fs::write(&file, TEXT).unwrap();
            std::fs::write(&staged, "new").unwrap();
            std::fs::write(root.join("busy"), "").unwrap();
            let target = target(&server, &file, "a.md");
            let expected = Sha256Digest::of(TEXT.as_bytes());
            let replaced = replace_if_unchanged(
                server.pinned_root.as_ref().unwrap(),
                &expected,
                &target,
                &mut cx,
                |_| Ok(()),
                || rename(&staged, &file),
                sync_folder,
            );
            match refusal {
                None => assert!(replaced.is_ok(), "{replaced:?}"),
                Some(reason) => assert!(format!("{replaced:?}").contains(reason), "{replaced:?}"),
            }
            assert_eq!(std::fs::read_to_string(&file).unwrap(), text);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    const SAVED: &str = "saved by a different program";

    fn replace_with_change_during_undo(
        root: &Path,
        shown: &str,
        path: &str,
        change: impl FnOnce(),
    ) -> String {
        let (path, staged) = (root.join(path), root.join("staged"));
        std::fs::write(&staged, "new").unwrap();
        let server = writer(root);
        let mut cx = server.context(None, crate::mcp::tools::find("edit").unwrap());
        let target = target(&server, &path, shown);
        let replaced = replace_if_unchanged(
            server.pinned_root.as_ref().unwrap(),
            &Sha256Digest::of(TEXT.as_bytes()),
            &target,
            &mut cx,
            |_| {
                change();
                Ok(())
            },
            || std::fs::rename(&staged, &path),
            sync_folder,
        );
        format!("{replaced:?}")
    }

    #[test]
    fn an_edit_in_place_keeps_a_save_made_during_the_undo_copy() {
        let root = temp_root("edit-save-during-undo");
        let file = root.join("a.md");
        std::fs::write(&file, TEXT).unwrap();
        let replaced = replace_with_change_during_undo(&root, "a.md", "a.md", || {
            std::fs::write(&file, SAVED).unwrap();
        });
        assert_eq!(std::fs::read_to_string(&file).unwrap(), SAVED);
        assert!(replaced.contains("E_ADDRESS_STALE"), "{replaced}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_in_place_keeps_a_save_when_a_link_to_its_folder_changes() {
        let root = temp_root("edit-folder-link");
        for folder in ["one", "two"] {
            std::fs::create_dir(root.join(folder)).unwrap();
            std::fs::write(root.join(folder).join("a.md"), TEXT).unwrap();
        }
        let link = root.join("link");
        std::os::unix::fs::symlink("one", &link).unwrap();
        let replaced = replace_with_change_during_undo(&root, "link/a.md", "one/a.md", || {
            std::fs::write(root.join("one/a.md"), SAVED).unwrap();
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink("two", &link).unwrap();
        });
        let text = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();
        assert_eq!(text("one/a.md"), SAVED);
        assert_eq!(text("two/a.md"), TEXT);
        assert!(replaced.contains("E_ADDRESS_STALE"), "{replaced}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_in_place_refuses_a_file_that_becomes_a_link() {
        let root = temp_root("edit-file-link");
        let file = root.join("a.md");
        std::fs::write(&file, TEXT).unwrap();
        std::fs::write(root.join("other.md"), TEXT).unwrap();
        let replaced = replace_with_change_during_undo(&root, "a.md", "a.md", || {
            std::fs::remove_file(&file).unwrap();
            std::os::unix::fs::symlink("other.md", &file).unwrap();
        });
        assert_eq!(
            std::fs::read_link(&file).ok().as_deref(),
            Some(Path::new("other.md"))
        );
        assert_eq!(
            std::fs::read_to_string(root.join("other.md")).unwrap(),
            TEXT
        );
        assert!(replaced.contains("is not a readable file"), "{replaced}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_in_place_refuses_a_path_that_moves_outside_the_root() {
        let dir = temp_root("edit-moved-outside");
        let root = dir.join("root");
        for folder in ["root/parent/folder", "outside/folder"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
            std::fs::write(dir.join(folder).join("a.md"), TEXT).unwrap();
        }
        let path = "parent/folder/a.md";
        let replaced = replace_with_change_during_undo(&root, path, path, || {
            std::fs::rename(root.join("parent"), root.join("moved")).unwrap();
            std::os::unix::fs::symlink("../outside", root.join("parent")).unwrap();
        });
        for file in ["outside/folder/a.md", "root/moved/folder/a.md"] {
            assert_eq!(std::fs::read_to_string(dir.join(file)).unwrap(), TEXT);
        }
        assert!(replaced.contains("permission denied"), "{replaced}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_lock_and_a_sync_open_only_a_real_folder_and_do_not_wait() {
        use nix::sys::stat::Mode;
        type Open = fn(&Path) -> bool;
        let dir = std::fs::canonicalize(temp_root("edit-real-folder")).unwrap();
        let path = |name: &str| dir.join(name);
        std::fs::create_dir(path("folder")).unwrap();
        nix::unistd::mkfifo(&path("pipe"), Mode::S_IRUSR | Mode::S_IWUSR).unwrap();
        std::os::unix::fs::symlink("folder", path("folder-link")).unwrap();
        std::os::unix::fs::symlink("pipe", path("pipe-link")).unwrap();
        fn open(folder: &Path) -> io::Result<OpenFolder> {
            PinnedRoot::new(folder.parent().unwrap())?.open_folder(folder)
        }
        let sync: Open = |folder| open(folder).is_ok_and(|folder| sync_folder(&folder).is_ok());
        let lock: Open = |folder| {
            open(folder)
                .is_ok_and(|folder| FolderLock::take(&folder, "a.md", &mut Context::pure()).is_ok())
        };
        for (function, open) in [("sync", sync), ("lock", lock)] {
            let opened = ["folder", "folder-link", "pipe", "pipe-link"].map(|name| {
                let (sender, receiver) = std::sync::mpsc::channel();
                let folder = path(name);
                std::thread::spawn(move || sender.send(open(&folder)));
                receiver.recv_timeout(std::time::Duration::from_secs(10))
            });
            assert_eq!(opened, [true, false, false, false].map(Ok), "{function}");
        }
        assert_eq!(names(&path("folder")), [""; 0]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_edit_in_place_syncs_its_folder_with_the_undo_copy_and_then_with_the_edit() {
        let root = temp_root("edit-sync-folder");
        let (file, staged) = (root.join("a.md"), root.join("staged"));
        let server = writer(&root);
        let mut cx = server.context(None, crate::mcp::tools::find("edit").unwrap());
        let expected = Sha256Digest::of(TEXT.as_bytes());
        let text = |path: &Path| std::fs::read_to_string(path).unwrap_or_default();
        let before = (TEXT.to_owned(), TEXT.to_owned());
        let after = (TEXT.to_owned(), "new".to_owned());
        for (failed_sync, refusal, states) in [
            (None, None, vec![before.clone(), after.clone()]),
            (
                Some(1),
                Some("a.md: cannot be written"),
                vec![before.clone()],
            ),
            (Some(2), Some("a.md has the edit"), vec![before, after]),
        ] {
            std::fs::write(&file, TEXT).unwrap();
            std::fs::write(&staged, "new").unwrap();
            let undo_copy = undo_path(&file, &expected);
            let undo = Target {
                name: undo_copy.file_name().unwrap().to_owned(),
                ..target(&server, &file, "undo")
            };
            let _ = std::fs::remove_file(&undo_copy);
            let synced = std::cell::RefCell::new(Vec::new());
            let replaced = replace_if_unchanged(
                server.pinned_root.as_ref().unwrap(),
                &expected,
                &target(&server, &file, "a.md"),
                &mut cx,
                |cx| {
                    let root = server.pinned_root.as_ref().unwrap();
                    save_undo(root, cx, &undo, TEXT.as_bytes())
                },
                || std::fs::rename(&staged, &file),
                |folder| {
                    let mut synced = synced.borrow_mut();
                    synced.push((text(&undo_copy), text(&file)));
                    if failed_sync == Some(synced.len()) {
                        return Err(io::Error::other("the sync failed"));
                    }
                    sync_folder(folder)
                },
            );
            match refusal {
                None => assert!(replaced.is_ok(), "{replaced:?}"),
                Some(reason) => assert!(format!("{replaced:?}").contains(reason), "{replaced:?}"),
            }
            assert_eq!(synced.into_inner(), states);
            assert_eq!(text(&file), states.last().unwrap().1);
            assert_eq!(text(&undo_copy), TEXT);
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_in_place_works_in_a_folder_that_does_not_open() {
        use std::os::unix::fs::PermissionsExt as _;
        let root = temp_root("edit-closed-folder");
        std::fs::write(root.join("a.md"), TEXT).unwrap();
        let server = writer(&root);
        let mode = |bits| {
            std::fs::set_permissions(&root, Permissions::from_mode(bits)).unwrap();
        };
        mode(0o300);
        let args = json!({"path": "a.md", "old": "30", "new": "60", "in_place": true, "expect_sha256": sha256(TEXT.as_bytes())});
        let (failed, receipt) = structured(&server, "edit", args);
        mode(0o700);
        assert!(!failed, "{receipt}");
        let undo = receipt["undo_path"].as_str().unwrap();
        assert_eq!(std::fs::read_to_string(root.join(undo)).unwrap(), TEXT);
        assert_eq!(
            std::fs::read_to_string(root.join("a.md")).unwrap(),
            TEXT.replace("30", "60")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_edit_refuses_an_ambiguous_or_missing_match_unless_it_replaces_all() {
        let root = temp_root("edit-match");
        std::fs::write(root.join("a.md"), "x and x\n\nx\n").unwrap();
        std::fs::write(root.join("b.bin"), b"x \xff\n").unwrap();
        let server = writer(&root);
        let refusals = [
            (
                json!({"path": "a.md", "old": "x", "new": "y"}),
                "E_AMBIGUOUS",
            ),
            (
                json!({"path": "a.md", "old": "z", "new": "y"}),
                "E_NO_MATCH",
            ),
            (json!({"path": "a.md", "old": "", "new": "y"}), "E_OPTION"),
            (json!({"path": "b.bin", "old": "x", "new": "y"}), "E_OPTION"),
        ];
        for (args, code) in refusals {
            let (failed, refused) = structured(&server, "edit", args.clone());
            assert!(failed, "{args}: {refused}");
            assert_eq!(refusal(&refused).0, code, "{args}: {refused}");
        }
        let args =
            json!({"path": "a.md", "old": "x", "new": "y", "replace_all": true, "output": "c.md"});
        let (failed, receipt) = structured(&server, "edit", args);
        assert!(!failed, "{receipt}");
        let places: Vec<(&str, u64)> = receipt["changes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|change| {
                (
                    change["address"].as_str().unwrap(),
                    change["line"].as_u64().unwrap(),
                )
            })
            .collect();
        assert_eq!(places, [("a.md#b1", 1), ("a.md#b1", 1), ("a.md#b2", 3)]);
        assert_eq!(
            std::fs::read_to_string(root.join("c.md")).unwrap(),
            "y and y\n\ny\n"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_dry_run_writes_nothing_and_an_edit_needs_a_root_and_write_access() {
        let root = temp_root("edit-access");
        std::fs::write(root.join("a.md"), TEXT).unwrap();
        let read_only = McpServer::new(McpConfig {
            root: Some(root.clone()),
            ..McpConfig::default()
        })
        .unwrap();
        let args = json!({"path": "a.md", "old": "30", "new": "60"});
        let (failed, refused) = structured(&read_only, "edit", args.clone());
        assert!(failed, "{refused}");
        assert!(refusal(&refused).1.contains("--allow-write"), "{refused}");
        let mut dry = args.clone();
        dry["dry_run"] = json!(true);
        let (failed, receipt) = structured(&read_only, "edit", dry);
        assert!(!failed, "{receipt}");
        assert_eq!(receipt["dry_run"], true);
        assert_eq!(receipt["output_path"], "a.edited.md");
        assert_eq!(
            receipt["new_sha256"],
            sha256(TEXT.replace("30", "60").as_bytes()).as_str()
        );
        assert_eq!(names(&root), ["a.md"]);
        let sandbox = McpServer::new(McpConfig::default()).unwrap();
        let (failed, refused) = structured(&sandbox, "edit", args);
        assert!(failed, "{refused}");
        assert!(refusal(&refused).1.contains("sandbox mode"), "{refused}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_does_not_write_outside_the_root_or_through_a_link() {
        let dir = temp_root("edit-escape");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(dir.join("outside.md"), TEXT).unwrap();
        std::fs::write(root.join("a.md"), TEXT).unwrap();
        std::os::unix::fs::symlink("../outside.md", root.join("link.md")).unwrap();
        std::os::unix::fs::symlink("a.md", root.join("inner.md")).unwrap();
        let server = writer(&root);
        let hash = sha256(TEXT.as_bytes());
        let attempts = [
            json!({"path": "a.md", "old": "30", "new": "60", "output": "../out.md"}),
            json!({"path": "a.md", "old": "30", "new": "60", "output": "link.md"}),
            json!({"path": "a.md", "old": "30", "new": "60", "output": "missing/out.md"}),
            json!({"path": "a.md", "old": "30", "new": "60", "output": dir.join("out.md")}),
            json!({"path": "../outside.md","old": "30", "new": "60", "in_place": true, "expect_sha256": hash}),
            json!({"path": "link.md", "old": "30", "new": "60", "in_place": true, "expect_sha256": hash}),
            json!({"path": "inner.md", "old": "30", "new": "60", "in_place": true, "expect_sha256": hash}),
        ];
        for args in attempts {
            let (failed, refused) = structured(&server, "edit", args.clone());
            assert!(failed, "{args}: {refused}");
        }
        assert_eq!(
            std::fs::read_to_string(dir.join("outside.md")).unwrap(),
            TEXT
        );
        assert_eq!(std::fs::read_to_string(root.join("a.md")).unwrap(), TEXT);
        assert_eq!(names(&dir), ["outside.md", "root"]);
        assert_eq!(names(&root), ["a.md", "inner.md", "link.md"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn an_agent_changes_one_clause_of_300_contracts_in_few_calls() {
        let root = temp_root("contracts");
        let clause = "Clause 4.2: Payment is due in 30 days.";
        let target = "contracts/c-138.md";
        std::fs::create_dir_all(root.join("contracts")).unwrap();
        let mut originals = Vec::new();
        for number in 0..300 {
            let name = format!(
                "contracts/c-{number:03}.{}",
                if number % 2 == 0 { "md" } else { "txt" }
            );
            let body = if name == target {
                format!("# Contract 138\n\nClause 4.1: Terms apply.\n\n{clause}\n")
            } else {
                format!("# Contract {number}\n\nClause 4.2: Delivery is due in {number} days.\n")
            };
            std::fs::write(root.join(&name), &body).unwrap();
            originals.push((name, body));
        }
        let server = writer(&root);
        let calls = std::cell::Cell::new(0);
        let call = |tool: &str, args: Value| {
            calls.set(calls.get() + 1);
            structured(&server, tool, args)
        };

        let (failed, found) = call("find", json!({"query": "Clause 4.2: Payment", "path": "."}));
        assert!(!failed, "{found}");
        assert_eq!(found["matches"].as_array().unwrap().len(), 1, "{found}");
        let hit = &found["matches"][0];
        assert_eq!(hit["path"], target);
        assert_eq!(hit["text"], clause);
        let address = hit["address"].as_str().unwrap().to_owned();
        assert_eq!(address, "contracts/c-138.md#b3");

        let (failed, read) = call("read", json!({"address": address, "tokens": 200}));
        assert!(!failed, "{read}");
        assert_eq!(read["text"], clause);
        assert_eq!(read["untrusted"], true);
        assert!(read["tokens"].as_u64().unwrap() <= 200);
        let revision = read["revision"]["source_sha256"]
            .as_str()
            .unwrap()
            .to_owned();

        let change = json!({"path": target, "old": "30 days", "new": "45 days"});
        let (failed, copy) = call("edit", change.clone());
        assert!(!failed, "{copy}");
        assert_eq!(copy["output_path"], "contracts/c-138.edited.md");
        assert_eq!(copy["changes"][0]["address"], "contracts/c-138.md#b3");

        let mut in_place = change.clone();
        in_place["in_place"] = json!(true);
        in_place["expect_sha256"] = json!(revision);
        let (failed, receipt) = call("edit", in_place.clone());
        assert!(!failed, "{receipt}");
        assert_eq!(receipt["old_sha256"], revision.as_str());
        assert_eq!(calls.get(), 4);

        let (failed, stale) = call("edit", in_place);
        assert!(failed, "{stale}");
        assert_eq!(stale["diagnostics"][0]["code"], "E_ADDRESS_STALE");

        for (name, body) in &originals {
            let now = std::fs::read_to_string(root.join(name)).unwrap();
            if name == target {
                assert_eq!(now, body.replace("30 days", "45 days"));
            } else {
                assert_eq!(&now, body, "{name}");
            }
        }
        let copy = std::fs::read_to_string(root.join("contracts/c-138.edited.md")).unwrap();
        assert!(copy.contains("Payment is due in 45 days."), "{copy}");
        let undo = format!("contracts/c-138.{revision}.undo");
        assert_eq!(receipt["undo_path"], undo.as_str());
        assert_eq!(
            std::fs::read_to_string(root.join(undo)).unwrap(),
            format!("# Contract 138\n\nClause 4.1: Terms apply.\n\n{clause}\n")
        );
        assert_eq!(names(&root.join("contracts")).len(), 302);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_edit_that_grows_the_file_past_the_output_limit_writes_nothing() {
        let root = temp_root("edit-limit");
        std::fs::write(root.join("a.md"), "a".repeat(1000)).unwrap();
        let server = McpServer::new(McpConfig {
            root: Some(root.clone()),
            allow_write: true,
            max_input: MIB,
            ..McpConfig::default()
        })
        .unwrap();
        let new = "b".repeat(usize::try_from(MIB).unwrap() / 2);
        for dry_run in [false, true] {
            let args = json!({"path": "a.md", "old": "a", "new": new, "replace_all": true, "dry_run": dry_run});
            let (failed, refused) = structured(&server, "edit", args);
            assert!(failed, "{refused:.300}");
            let (code, message) = refusal(&refused);
            assert_eq!(code, "E_LIMIT");
            assert!(
                message.starts_with("the edited file is larger than 2097152 bytes"),
                "{message}"
            );
        }
        let args = json!({"path": "a.md", "old": "a", "new": "bb", "replace_all": true});
        let (failed, receipt) = structured(&server, "edit", args);
        assert!(!failed, "{receipt:.300}");
        assert_eq!(receipt["changes"].as_array().unwrap().len(), 1000);
        assert_eq!(names(&root), ["a.edited.md", "a.md"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_edit_stops_at_the_deadline() {
        let root = temp_root("edit-deadline");
        std::fs::write(root.join("a.md"), "x\n\n".repeat(100)).unwrap();
        let server = writer(&root);
        let tool = crate::mcp::tools::find("edit").unwrap();
        let mut cx = server.context(Some(std::time::Instant::now()), tool);
        let args = br#"{"path":"a.md","old":"x","new":"y","replace_all":true}"#;
        let tape = crate::rpc::parse(args).unwrap();
        let error = server
            .edit(crate::mcp::Args(Some(tape.root())), &mut cx)
            .err()
            .unwrap();
        let reply = crate::mcp::tools::failure(error, crate::mcp::ProtocolVersion::LATEST);
        assert!(reply.contains(r#""code":"E_TIMEOUT""#), "{reply}");
        assert_eq!(names(&root), ["a.md"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_edit_gives_the_line_and_block_that_find_gives_for_each_line_end() {
        let root = temp_root("edit-decode");
        let crlf = format!("# T\r\n\r\n{}TARGET\r\n", "P\r\n\r\n".repeat(5));
        let files = [
            ("bom.md", "\u{feff}A\n\nB\n".to_owned(), "A", "bom.md#b1", 1),
            (
                "bom-b.md",
                "\u{feff}A\n\nB\n".to_owned(),
                "B",
                "bom-b.md#b2",
                3,
            ),
            ("crlf.md", crlf, "TARGET", "crlf.md#b7", 13),
            (
                "cr.md",
                "# T\r\rP\r\rTARGET\r".to_owned(),
                "TARGET",
                "cr.md#b3",
                5,
            ),
            (
                "mixed.md",
                "# T\r\n\rP\r\r\nTARGET\n".to_owned(),
                "TARGET",
                "mixed.md#b3",
                5,
            ),
        ];
        let server = writer(&root);
        for (name, text, old, address, line) in files {
            std::fs::write(root.join(name), &text).unwrap();
            let args = json!({"path": name, "old": old, "new": "Z", "output": "out.md"});
            let (failed, receipt) = structured(&server, "edit", args);
            assert!(!failed, "{name}: {receipt}");
            let change = json!({"address": address, "line": line});
            assert_eq!(receipt["changes"], json!([change]), "{name}");
            let (_, found) = structured(&server, "find", json!({"query": old, "path": name}));
            assert_eq!(found["matches"][0]["line"], line, "{name}: {found}");
            assert_eq!(found["matches"][0]["address"], address, "{name}: {found}");
            assert_eq!(
                std::fs::read(root.join("out.md")).unwrap(),
                text.replace(old, "Z").into_bytes(),
                "{name}"
            );
            std::fs::remove_file(root.join("out.md")).unwrap();
        }
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_dry_run_checks_the_place_to_write() {
        let dir = temp_root("edit-dry-place");
        let root = dir.join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.md"), TEXT).unwrap();
        std::fs::write(root.join("a.edited.md"), TEXT).unwrap();
        let server = McpServer::new(McpConfig {
            root: Some(root.clone()),
            ..McpConfig::default()
        })
        .unwrap();
        let no_name = "argument `output` must end with a file name";
        let attempts = [
            (
                json!({"output": "../outside.md"}),
                "../outside.md: outside the workspace root, permission denied",
            ),
            (json!({}), "a.edited.md exists"),
            (
                json!({"output": "a.md/out.md"}),
                "a.md/out.md: cannot be written",
            ),
            (
                json!({"output": "missing/out.md"}),
                "missing/out.md: its folder does not exist",
            ),
            (json!({"output": "out.md/"}), no_name),
            (json!({"output": "missing/."}), no_name),
            (json!({"output": ""}), no_name),
        ];
        #[cfg(unix)]
        let attempts = {
            std::os::unix::fs::symlink("a.md", root.join("inner.md")).unwrap();
            let hash = sha256(TEXT.as_bytes());
            let link = json!({"path": "inner.md", "in_place": true, "expect_sha256": hash});
            attempts
                .into_iter()
                .chain([(link, "inner.md is not a regular file")])
        };
        for (extra, reason) in attempts {
            let mut args = json!({"path": "a.md", "old": "30", "new": "60", "dry_run": true});
            args.as_object_mut()
                .unwrap()
                .extend(extra.as_object().unwrap().clone());
            let (failed, refused) = structured(&server, "edit", args.clone());
            assert!(failed, "{args}: {refused}");
            assert!(refusal(&refused).1.starts_with(reason), "{args}: {refused}");
        }
        assert_eq!(names(&dir), ["root"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_keeps_the_permission_bits_and_writes_no_read_only_file() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("edit-mode");
        let server = writer(&root);
        let mode = |name: &str| {
            std::fs::metadata(root.join(name))
                .unwrap()
                .permissions()
                .mode()
                & 0o7777
        };
        let set_mode = |name: &str, bits| {
            std::fs::set_permissions(root.join(name), std::fs::Permissions::from_mode(bits))
                .unwrap();
        };
        let hash = sha256(TEXT.as_bytes());
        for (name, bits, kept) in [
            ("secret.md", 0o600, 0o600),
            ("script.md", 0o755, 0o755),
            ("setuid.md", 0o4755, 0o755),
        ] {
            std::fs::write(root.join(name), TEXT).unwrap();
            set_mode(name, bits);
            let args = json!({"path": name, "old": "30", "new": "60", "in_place": true, "expect_sha256": hash});
            let (failed, receipt) = structured(&server, "edit", args);
            assert!(!failed, "{name}: {receipt}");
            assert_eq!(mode(name), kept, "{name}");
            let args = json!({"path": name, "old": "60", "new": "90"});
            let (failed, receipt) = structured(&server, "edit", args);
            assert!(!failed, "{name}: {receipt}");
            assert_eq!(
                mode(receipt["output_path"].as_str().unwrap()),
                kept,
                "{name}"
            );
        }
        for (name, bits, copied) in [("locked.md", 0o444, 0o644), ("group.md", 0o464, 0o664)] {
            std::fs::write(root.join(name), TEXT).unwrap();
            set_mode(name, bits);
            for dry_run in [false, true] {
                let args = json!({"path": name, "old": "30", "new": "60", "in_place": true, "expect_sha256": hash, "dry_run": dry_run});
                let (failed, refused) = structured(&server, "edit", args);
                assert!(failed, "{name}: {refused}");
                let denied = format!("{name}: permission denied");
                assert_eq!(refusal(&refused), ("E_IO", denied.as_str()));
            }
            assert_eq!(std::fs::read_to_string(root.join(name)).unwrap(), TEXT);
            assert_eq!(mode(name), bits, "{name}");
            let args = json!({"path": name, "old": "30", "new": "60"});
            let (failed, copy) = structured(&server, "edit", args);
            assert!(!failed, "{name}: {copy}");
            assert_eq!(
                mode(copy["output_path"].as_str().unwrap()),
                copied,
                "{name}"
            );
        }
        let copy_hash = sha256(TEXT.replace("30", "60").as_bytes());
        let args = json!({"path": "locked.edited.md", "old": "60", "new": "90", "in_place": true, "expect_sha256": copy_hash});
        let (failed, receipt) = structured(&server, "edit", args);
        assert!(!failed, "{receipt}");
        assert!(names(&root).iter().all(|name| !name.starts_with(".wv.")));
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn only_a_file_system_with_no_hard_links_gets_a_new_file() {
        use std::os::unix::fs::PermissionsExt;
        type HardLink = fn(&OpenFolder, &OsStr, &OsStr) -> io::Result<()>;
        let dir = temp_root("edit-no-links");
        std::fs::create_dir_all(dir.join("root/sub")).unwrap();
        std::fs::create_dir_all(dir.join("outside")).unwrap();
        let folder = std::fs::canonicalize(dir.join("root/sub")).unwrap();
        let server = writer(&dir.join("root"));
        let pinned = server.pinned_root.as_ref().unwrap();
        let make = |name: &str, hard_link: HardLink| {
            let staged = folder.join(".staged");
            std::fs::write(&staged, b"new").unwrap();
            let target = Target {
                folder: Rc::new(pinned.open_folder(&folder).unwrap()),
                name: name.into(),
                shown: name.to_owned(),
                permissions: Permissions::from_mode(0o640),
            };
            let staged = OsStr::new(".staged");
            link_or_create(pinned, staged, &target, b"new", hard_link, || {
                Err(exists(name))
            })
            .is_ok()
        };
        let no_links: [HardLink; 4] = [
            |_, _, _| Err(io::Error::from_raw_os_error(Errno::EPERM as i32)),
            |_, _, _| Err(io::Error::from_raw_os_error(Errno::ENOTSUP as i32)),
            |_, _, _| Err(io::Error::from_raw_os_error(Errno::EOPNOTSUPP as i32)),
            |_, _, _| Err(io::ErrorKind::Unsupported.into()),
        ];
        for (number, hard_link) in no_links.into_iter().enumerate() {
            let name = format!("new-{number}.md");
            assert!(make(&name, hard_link), "{name}");
            assert_eq!(std::fs::read(folder.join(&name)).unwrap(), b"new");
            let mode = std::fs::metadata(folder.join(&name))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o7777, 0o640, "{name}");
        }
        let failures: [HardLink; 6] = [
            |_, _, _| Err(io::ErrorKind::NotFound.into()),
            |_, _, _| Err(io::Error::from_raw_os_error(Errno::EACCES as i32)),
            |_, _, _| Err(io::Error::from_raw_os_error(Errno::EXDEV as i32)),
            |_, _, _| Err(io::Error::from_raw_os_error(Errno::EROFS as i32)),
            |_, _, _| Err(io::Error::from_raw_os_error(Errno::ENOSPC as i32)),
            |_, _, _| Err(io::Error::other("the link failed")),
        ];
        for (number, hard_link) in failures.into_iter().enumerate() {
            assert!(!make("failed.md", hard_link), "{number}");
            assert!(!folder.join("failed.md").exists(), "{number}");
        }
        std::os::unix::fs::symlink("../../outside/link.md", folder.join("link.md")).unwrap();
        for name in ["new-0.md", "link.md"] {
            assert!(!make(name, no_links[0]), "{name}");
        }
        assert_eq!(std::fs::read(folder.join("new-0.md")).unwrap(), b"new");
        let swap_the_folder: HardLink = |folder, _, _| {
            let folder = folder.path();
            std::fs::rename(folder, folder.with_file_name("moved"))?;
            let outside = folder.parent().unwrap().with_file_name("outside");
            std::os::unix::fs::symlink(outside, folder)?;
            Err(io::Error::from_raw_os_error(Errno::EPERM as i32))
        };
        assert!(!make("swapped.md", swap_the_folder));
        assert_eq!(names(&dir.join("outside")), Vec::<String>::new());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn an_edit_of_a_long_name_works_and_a_write_error_names_the_write() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_root("edit-name");
        let hash = sha256(TEXT.as_bytes());
        let fits = format!("{}.md", "n".repeat(181));
        let too_long = format!("{}.md", "l".repeat(240));
        for name in [&fits, &too_long] {
            std::fs::write(root.join(name), TEXT).unwrap();
        }
        let server = writer(&root);
        let args = json!({"path": fits, "old": "30", "new": "60", "in_place": true, "expect_sha256": hash});
        let (failed, receipt) = structured(&server, "edit", args);
        assert!(!failed, "{receipt}");
        let undo = format!("{}.{hash}.undo", "n".repeat(181));
        assert_eq!(undo.len(), 251);
        assert_eq!(std::fs::read_to_string(root.join(undo)).unwrap(), TEXT);

        let args = json!({"path": too_long, "old": "30", "new": "60", "in_place": true, "expect_sha256": hash});
        let (failed, refused) = structured(&server, "edit", args);
        assert!(failed, "{refused}");
        let message = format!(
            "{}.{hash}.undo: the file name is too long or not valid",
            "l".repeat(240)
        );
        assert_eq!(refusal(&refused), ("E_IO", message.as_str()));
        assert_eq!(std::fs::read_to_string(root.join(&too_long)).unwrap(), TEXT);
        assert_eq!(names(&root).len(), 3, "{:?}", names(&root));
        let args = json!({"path": too_long, "old": "30", "new": "60"});
        let (failed, receipt) = structured(&server, "edit", args);
        assert!(!failed, "{receipt}");
        std::fs::create_dir_all(root.join("shut")).unwrap();
        std::fs::write(root.join("shut/a.md"), TEXT).unwrap();
        std::fs::set_permissions(root.join("shut"), std::fs::Permissions::from_mode(0o555))
            .unwrap();
        let args = json!({"path": "shut/a.md", "old": "30", "new": "60"});
        let (failed, refused) = structured(&server, "edit", args);
        std::fs::set_permissions(root.join("shut"), std::fs::Permissions::from_mode(0o755))
            .unwrap();
        assert!(failed, "{refused}");
        assert_eq!(
            refusal(&refused),
            ("E_IO", "shut/a.edited.md: permission denied")
        );
        assert_eq!(names(&root.join("shut")), ["a.md"]);
        std::fs::remove_dir_all(&root).unwrap();
    }
}
