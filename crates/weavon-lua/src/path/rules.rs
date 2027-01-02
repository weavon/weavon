//! The rules of the functions of `pandoc.path`.

use weavon_core::search_path::Platform;

pub(crate) fn is_separator(platform: Platform, c: char) -> bool {
    c == '/' || (platform == Platform::Windows && c == '\\')
}

fn is_windows(platform: Platform) -> bool {
    platform == Platform::Windows
}

fn read_drive_letter(platform: Platform, path: &str) -> Option<(&str, &str)> {
    let mut chars = path.chars();
    let letter = chars.next()?;
    if !letter.is_alphabetic() || chars.next() != Some(':') {
        return None;
    }
    let after = letter.len_utf8() + 1;
    let separators = {
        let tail = path.get(after..).unwrap_or_default();
        tail.len() - trim_separators_start(platform, tail).len()
    };
    Some(path.split_at(after + separators))
}

fn read_drive_share_name(platform: Platform, name: &str) -> (&str, &str) {
    let end = name
        .find(|c| is_separator(platform, c))
        .unwrap_or(name.len());
    let rest = name.get(end..).unwrap_or_default();
    name.split_at(end + rest.len() - trim_separators_start(platform, rest).len())
}

fn read_drive_unc(platform: Platform, path: &str) -> Option<(&str, &str)> {
    let bytes = path.as_bytes();
    let is_sep = |index: usize| {
        bytes
            .get(index)
            .is_some_and(|&byte| is_separator(platform, char::from(byte)))
    };
    if !(is_sep(0) && is_sep(1) && bytes.get(2) == Some(&b'?') && is_sep(3)) {
        return None;
    }
    let after = path.get(4..)?;
    let is_unc = after
        .as_bytes()
        .get(..3)
        .is_some_and(|name| name.eq_ignore_ascii_case(b"UNC"))
        && is_sep(7);
    if is_unc {
        let (share, rest) = read_drive_share_name(platform, path.get(8..)?);
        return Some((path.get(..8 + share.len())?, rest));
    }
    let (letter, rest) = read_drive_letter(platform, after)?;
    Some((path.get(..4 + letter.len())?, rest))
}

fn read_drive_share(platform: Platform, path: &str) -> Option<(&str, &str)> {
    let bytes = path.as_bytes();
    if bytes.len() >= 2
        && is_separator(platform, char::from(bytes[0]))
        && is_separator(platform, char::from(bytes[1]))
    {
        let (share, rest) = read_drive_share_name(platform, path.get(2..)?);
        Some((path.get(..2 + share.len())?, rest))
    } else {
        None
    }
}

fn split_drive(platform: Platform, path: &str) -> (&str, &str) {
    if !is_windows(platform) {
        return path.split_at(path.len() - trim_separators_start(platform, path).len());
    }
    read_drive_letter(platform, path)
        .or_else(|| read_drive_unc(platform, path))
        .or_else(|| read_drive_share(platform, path))
        .unwrap_or(("", path))
}

fn has_drive(platform: Platform, path: &str) -> bool {
    !split_drive(platform, path).0.is_empty()
}

fn is_drive(platform: Platform, path: &str) -> bool {
    !path.is_empty() && split_drive(platform, path).1.is_empty()
}

fn has_trailing_separator(platform: Platform, path: &str) -> bool {
    path.chars()
        .next_back()
        .is_some_and(|c| is_separator(platform, c))
}

fn has_leading_separator(platform: Platform, path: &str) -> bool {
    path.chars()
        .next()
        .is_some_and(|c| is_separator(platform, c))
}

fn trim_separators_start(platform: Platform, path: &str) -> &str {
    path.trim_start_matches(|c| is_separator(platform, c))
}

fn drop_trailing_separator(platform: Platform, path: &str) -> &str {
    if has_trailing_separator(platform, path) && !is_drive(platform, path) {
        let trimmed = path.trim_end_matches(|c| is_separator(platform, c));
        if trimmed.is_empty() {
            path.get(path.len() - 1..).unwrap_or_default()
        } else {
            trimmed
        }
    } else {
        path
    }
}

fn is_incomplete_unc(platform: Platform, drive: &str, rest: &str) -> bool {
    rest.is_empty() && !ends_with_colon_and_separator(platform, drive)
}

fn ends_with_colon_and_separator(platform: Platform, drive: &str) -> bool {
    has_trailing_separator(platform, drive)
        && drive
            .trim_end_matches(|c| is_separator(platform, c))
            .ends_with(':')
}

fn split_file_name_raw(platform: Platform, path: &str) -> (&str, &str) {
    let cut = path
        .rfind(|c| is_separator(platform, c))
        .map_or(0, |index| index + 1);
    let (directory, file) = path.split_at(cut);
    if !is_windows(platform) {
        return (directory, file);
    }
    if directory.is_empty() {
        return read_drive_letter(platform, path).unwrap_or(("", path));
    }
    let bytes = directory.as_bytes();
    if !is_separator(platform, char::from(bytes[0])) {
        return (directory, file);
    }
    let in_drive = bytes.len() == 2
        || read_drive_unc(platform, directory)
            .is_some_and(|(drive, rest)| is_incomplete_unc(platform, drive, rest));
    if in_drive {
        return (path, "");
    }
    let is_question_prefix = bytes.len() == 4
        && is_separator(platform, char::from(bytes[1]))
        && bytes[2] == b'?'
        && is_separator(platform, char::from(bytes[3]));
    if is_question_prefix && let Some((drive, rest)) = read_drive_letter(platform, file) {
        return (&path[..directory.len() + drive.len()], rest);
    }
    (directory, file)
}

fn split_file_name(platform: Platform, path: &str) -> (&str, &str) {
    let (directory, file) = split_file_name_raw(platform, path);
    (
        if directory.is_empty() {
            "./"
        } else {
            directory
        },
        file,
    )
}

pub(crate) fn take_directory(platform: Platform, path: &str) -> String {
    drop_trailing_separator(platform, split_file_name(platform, path).0).to_string()
}

pub(super) fn take_file_name(platform: Platform, path: &str) -> &str {
    split_file_name(platform, path).1
}

fn is_relative_drive(platform: Platform, drive: &str) -> bool {
    is_windows(platform)
        && read_drive_letter(platform, drive)
            .is_some_and(|(letter, _)| !has_trailing_separator(platform, letter))
}

pub(super) fn is_relative(platform: Platform, path: &str) -> bool {
    let drive = split_drive(platform, path).0;
    drive.is_empty() || is_relative_drive(platform, drive)
}

pub(super) fn is_absolute(platform: Platform, path: &str) -> bool {
    !is_relative(platform, path)
}

fn split_path(platform: Platform, path: &str) -> Vec<&str> {
    let (drive, mut rest) = split_drive(platform, path);
    let mut parts = Vec::new();
    if !drive.is_empty() {
        parts.push(drive);
    }
    while !rest.is_empty() {
        let name = rest
            .find(|c| is_separator(platform, c))
            .unwrap_or(rest.len());
        let after = rest.get(name..).unwrap_or_default();
        let end = name + (after.len() - trim_separators_start(platform, after).len());
        let (part, next) = rest.split_at(end);
        parts.push(part);
        rest = next;
    }
    parts
}

pub(super) fn split_directories(platform: Platform, path: &str) -> Vec<String> {
    split_path(platform, path)
        .into_iter()
        .map(|part| drop_trailing_separator(platform, part).to_string())
        .collect()
}

fn is_letter_colon(platform: Platform, path: &str) -> bool {
    is_windows(platform)
        && path.len() == 2
        && read_drive_letter(platform, path).is_some_and(|(drive, _)| drive.len() == 2)
}

fn joins_without_separator(platform: Platform, first: &str) -> bool {
    has_trailing_separator(platform, first) || is_letter_colon(platform, first)
}

fn combine_always(platform: Platform, first: &str, second: &str) -> String {
    if first.is_empty() {
        second.to_string()
    } else if second.is_empty() {
        first.to_string()
    } else if joins_without_separator(platform, first) {
        weavon_data::concat2(first, second)
    } else {
        let mut out = String::with_capacity(first.len() + 1 + second.len());
        out.push_str(first);
        out.push(platform.path_separator());
        out.push_str(second);
        out
    }
}

fn is_rooted(platform: Platform, path: &str) -> bool {
    has_leading_separator(platform, path) || has_drive(platform, path)
}

pub(crate) fn combine(platform: Platform, first: &str, second: &str) -> String {
    if is_rooted(platform, second) {
        second.to_string()
    } else {
        combine_always(platform, first, second)
    }
}

/// Joins the parts in linear time.
pub(super) fn join_path<S: AsRef<str>>(platform: Platform, parts: &[S]) -> String {
    let separator = platform.path_separator().to_string();
    let mut pieces: Vec<&str> = Vec::new();
    let mut rest_is_empty = true;
    for part in parts.iter().rev() {
        let part = part.as_ref();
        crate::steps::add(1);
        let rest_is_rooted = pieces
            .last()
            .is_some_and(|piece| is_rooted(platform, piece));
        if rest_is_rooted || part.is_empty() {
            continue;
        }
        if !rest_is_empty && !joins_without_separator(platform, part) {
            pieces.push(&separator);
        }
        pieces.push(part);
        rest_is_empty = false;
    }
    crate::steps::add(pieces.iter().map(|piece| piece.len()).sum());
    pieces.iter().rev().copied().collect()
}

fn normalise_drive(platform: Platform, drive: &str) -> String {
    if drive.is_empty() {
        return String::new();
    }
    if !is_windows(platform) {
        return platform.path_separator().to_string();
    }
    let separator = platform.path_separator();
    let replaced: String = drive
        .chars()
        .map(|c| {
            if is_separator(platform, c) {
                separator
            } else {
                c
            }
        })
        .collect();
    match read_drive_letter(platform, &replaced) {
        Some((letter, _)) => {
            let initial = letter.chars().next().map_or(' ', upper);
            if letter.len() == initial.len_utf8() + 1 {
                weavon_ast::join_text!(initial, ":")
            } else {
                weavon_ast::join_text!(initial, ":", separator)
            }
        }
        None => replaced,
    }
}

pub(crate) fn normalise(platform: Platform, path: &str) -> String {
    crate::steps::add(path.len());
    let separator = platform.path_separator().to_string();
    let (drive, rest) = split_drive(platform, path);
    let mut parts = split_directories(platform, rest);
    if let Some(first) = parts.first_mut()
        && first.chars().all(|c| is_separator(platform, c))
    {
        first.clone_from(&separator);
    }
    parts.retain(|part| part != ".");
    let joined = join_path(platform, &parts);
    let drive_text = normalise_drive(platform, drive);
    let result = if drive_text.is_empty() && joined.is_empty() {
        ".".to_string()
    } else {
        combine_always(platform, &drive_text, &joined)
    };
    let is_directory = has_trailing_separator(platform, rest)
        || rest
            .strip_suffix('.')
            .is_some_and(|before| has_trailing_separator(platform, before));
    if is_directory
        && !has_trailing_separator(platform, &result)
        && !is_relative_drive(platform, drive)
    {
        result + &separator
    } else {
        result
    }
}

fn upper(c: char) -> char {
    let mut upper = c.to_uppercase();
    match (upper.next(), upper.next()) {
        (Some(single), None) => single,
        _ => c,
    }
}

fn lower(c: char) -> char {
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(single), None) => single,
        _ if c == '\u{130}' => 'i',
        _ => c,
    }
}

fn equal_file_path(platform: Platform, first: &str, second: &str) -> bool {
    let fold = |path: &str| {
        let normal = normalise(platform, path);
        let folded: String = if is_windows(platform) {
            normal.chars().map(lower).collect()
        } else {
            normal
        };
        drop_trailing_separator(platform, &folded).to_string()
    };
    fold(first) == fold(second)
}

fn take_abs(platform: Platform, path: &str) -> String {
    if has_leading_separator(platform, path) && !has_drive(platform, path) {
        return platform.path_separator().to_string();
    }
    split_drive(platform, path)
        .0
        .chars()
        .map(|c| {
            if is_separator(platform, c) {
                platform.path_separator()
            } else if is_windows(platform) {
                lower(c)
            } else {
                c
            }
        })
        .collect()
}

fn drop_abs(platform: Platform, path: &str) -> &str {
    if has_leading_separator(platform, path) && !has_drive(platform, path) {
        path.get(1..).unwrap_or_default()
    } else {
        split_drive(platform, path).1
    }
}

pub(super) fn make_relative(platform: Platform, root: &str, path: &str) -> String {
    if equal_file_path(platform, root, path) {
        return ".".to_string();
    }
    if take_abs(platform, root) != take_abs(platform, path) {
        return path.to_string();
    }
    fn next(platform: Platform, x: &str) -> (&str, &str) {
        let x = trim_separators_start(platform, x);
        let end = x.find(|c| is_separator(platform, c)).unwrap_or(x.len());
        let (a, b) = x.split_at(end);
        (a, trim_separators_start(platform, b))
    }
    let mut x = drop_abs(platform, root);
    let mut y = drop_abs(platform, path);
    loop {
        if x.is_empty() {
            return trim_separators_start(platform, y).to_string();
        }
        let (x1, x2) = next(platform, x);
        let (y1, y2) = next(platform, y);
        crate::steps::add(x1.len() + y1.len() + 1);
        if !equal_file_path(platform, x1, y1) {
            return path.to_string();
        }
        x = x2;
        y = y2;
    }
}

pub(super) fn make_relative_unsafe(platform: Platform, root: &str, path: &str) -> String {
    if equal_file_path(platform, root, path) {
        return ".".to_string();
    }
    if split_drive(platform, root).0 != split_drive(platform, path).0 {
        return path.to_string();
    }
    let path_parts = split_directories(platform, &normalise(platform, path));
    let root_parts = split_directories(platform, &normalise(platform, root));
    let common = path_parts
        .iter()
        .zip(&root_parts)
        .take_while(|(a, b)| a == b)
        .count();
    let mut parts = vec!["..".to_string(); root_parts.len() - common];
    parts.extend(path_parts.into_iter().skip(common));
    join_path(platform, &parts)
}

pub(super) fn split_extension(platform: Platform, path: &str) -> (&str, &str) {
    let (directory, file) = split_file_name_raw(platform, path);
    match file.rfind('.') {
        Some(index) => path.split_at(directory.len() + index),
        None => (path, ""),
    }
}

pub(super) fn add_extension(platform: Platform, file: &str, extension: &str) -> String {
    if extension.is_empty() {
        return file.to_string();
    }
    let (drive, rest) = split_drive(platform, file);
    let result = if extension.starts_with('.') {
        weavon_data::concat2(rest, extension)
    } else {
        weavon_data::concat3(rest, ".", extension)
    };
    combine_always(platform, drive, &result)
}
