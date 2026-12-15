use weavon_ast::json::JsonValue;

use super::fields::{Object, first_repeat};
use super::{PackError, PackKind, PackName};
use crate::json::Json;
use crate::revision::Sha256Digest;

/// The SPDX identifiers that a licence expression of a pack can name.
///
/// They are the `allow` list of `deny.toml`, and `OFL-1.1` and `CC-BY-4.0`
/// for fonts and data, by the data pack rule of `docs/adr/0004-seams.md`.
/// An expression joins identifiers with `AND`, `OR` and parentheses, and
/// each identifier of it must be on this list.
pub const PERMITTED_LICENCES: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "Zlib",
    "Unlicense",
    "CC0-1.0",
    "MIT-0",
    "Unicode-3.0",
    "OFL-1.1",
    "CC-BY-4.0",
];

/// The manifest of a pack that [`verify_pack`](super::verify_pack) checked.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackManifest {
    /// The name of the pack.
    pub name: PackName,
    /// The version of the pack.
    pub version: String,
    /// The kind of the pack.
    pub kind: PackKind,
    /// The `key_id` of the signing key in the index.
    pub key_id: String,
    /// The Rust target triple of an executable pack. Other kinds have none.
    pub target: Option<String>,
    /// The files, in the order of the manifest.
    pub files: Vec<PackFileEntry>,
}

/// One file of a pack.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PackFileEntry {
    /// The relative path of the file in the pack, with `/` between parts.
    pub path: String,
    /// The offset of the first byte, from the start of the pack file.
    pub offset: u64,
    /// The size, in bytes.
    pub size: u64,
    /// The SHA-256 of the bytes.
    pub sha256: Sha256Digest,
    /// The SPDX licence expression.
    pub licence: String,
    /// The notice that the licence asks for. It can be empty.
    pub notice: String,
}

impl PackManifest {
    /// Returns the file with the path `path`.
    pub fn file(&self, path: &str) -> Option<&PackFileEntry> {
        self.files.iter().find(|file| file.path == path)
    }

    pub(super) fn parse(root: JsonValue<'_>) -> Result<PackManifest, PackError> {
        let invalid = PackError::InvalidManifest;
        let object = Object::new(root, "The manifest").map_err(invalid)?;
        let kind = object.str("kind").map_err(invalid)?;
        let files = object
            .array("files")
            .map_err(invalid)?
            .map(PackFileEntry::parse)
            .collect::<Result<_, _>>()?;
        Ok(PackManifest {
            name: PackName::new(object.str("name").map_err(invalid)?)?,
            version: object.str("version").map_err(invalid)?.to_owned(),
            kind: PackKind::parse(kind).ok_or_else(|| {
                invalid(format!(
                    "The kind {kind:?} is not data, wasm or executable."
                ))
            })?,
            key_id: object.str("key_id").map_err(invalid)?.to_owned(),
            target: object
                .optional_str("target")
                .map_err(invalid)?
                .map(str::to_owned),
            files,
        })
    }

    pub(super) fn to_json(&self) -> String {
        let mut fields = vec![
            ("name", Json::string(self.name.as_str())),
            ("version", Json::string(&self.version)),
            ("kind", Json::string(self.kind.as_str())),
            ("key_id", Json::string(&self.key_id)),
        ];
        if let Some(target) = &self.target {
            fields.push(("target", Json::string(target)));
        }
        let files = self.files.iter().map(PackFileEntry::to_json).collect();
        fields.push(("files", Json::Array(files)));
        let mut out = String::new();
        Json::Object(fields).write(&mut out);
        out
    }

    pub(super) fn check(&self, payload_start: u64, pack_len: u64) -> Result<(), PackError> {
        if self.version.is_empty() || self.key_id.is_empty() {
            return Err(PackError::InvalidManifest(
                "The version and the key_id must not be empty.".to_owned(),
            ));
        }
        match (self.kind, &self.target) {
            (PackKind::Executable, Some(target)) if is_target_triple(target) => {}
            (PackKind::Data | PackKind::Wasm, None) => {}
            _ => return Err(PackError::InvalidTarget(self.kind)),
        }
        for file in &self.files {
            if !is_safe_path(&file.path) {
                return Err(PackError::InvalidPath(file.path.clone()));
            }
            if !is_permitted_licence(&file.licence) {
                return Err(PackError::LicenceRefused {
                    path: file.path.clone(),
                    licence: file.licence.clone(),
                });
            }
        }
        if let Some(path) = first_repeat(self.files.iter().map(|file| file.path.as_str())) {
            return Err(PackError::InvalidManifest(format!(
                "The path {path} occurs two times."
            )));
        }
        let mut ranges = Vec::with_capacity(self.files.len());
        for file in &self.files {
            let end = file
                .offset
                .checked_add(file.size)
                .filter(|&end| file.offset >= payload_start && end <= pack_len)
                .ok_or_else(|| PackError::FileOutOfRange(file.path.clone()))?;
            ranges.push((file.offset, end, file.path.as_str()));
        }
        ranges.sort_unstable();
        match ranges.windows(2).find(|pair| pair[0].1 > pair[1].0) {
            Some(pair) => Err(PackError::OverlappingFiles {
                first: pair[0].2.to_owned(),
                second: pair[1].2.to_owned(),
            }),
            None => Ok(()),
        }
    }
}

impl PackFileEntry {
    pub(super) fn unplaced(
        path: String,
        size: u64,
        sha256: Sha256Digest,
        licence: String,
        notice: String,
    ) -> Self {
        PackFileEntry {
            path,
            offset: 0,
            size,
            sha256,
            licence,
            notice,
        }
    }

    fn parse(value: JsonValue<'_>) -> Result<PackFileEntry, PackError> {
        let invalid = PackError::InvalidManifest;
        let object = Object::new(value, "A file of the manifest").map_err(invalid)?;
        Ok(PackFileEntry {
            path: object.str("path").map_err(invalid)?.to_owned(),
            offset: object.u64("offset").map_err(invalid)?,
            size: object.u64("size").map_err(invalid)?,
            sha256: object.sha256("sha256").map_err(invalid)?,
            licence: object.str("licence").map_err(invalid)?.to_owned(),
            notice: object.str("notice").map_err(invalid)?.to_owned(),
        })
    }

    fn to_json(&self) -> Json {
        Json::Object(vec![
            ("path", Json::string(&self.path)),
            ("offset", Json::Number(self.offset)),
            ("size", Json::Number(self.size)),
            ("sha256", Json::String(self.sha256.to_string())),
            ("licence", Json::string(&self.licence)),
            ("notice", Json::string(&self.notice)),
        ])
    }
}

fn is_safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':'])
        && !path.chars().any(char::is_control)
        && path.split('/').all(|part| !matches!(part, "" | "." | ".."))
}

fn is_target_triple(target: &str) -> bool {
    let parts: Vec<&str> = target.split('-').collect();
    (3..=4).contains(&parts.len())
        && parts.iter().all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.'))
        })
}

fn is_permitted_licence(expression: &str) -> bool {
    let spaced = expression.replace('(', " ( ").replace(')', " ) ");
    let mut operand_next = true;
    let mut depth = 0usize;
    for token in spaced.split_ascii_whitespace() {
        match token {
            "(" if operand_next => depth += 1,
            ")" if !operand_next && depth > 0 => depth -= 1,
            "AND" | "OR" if !operand_next => operand_next = true,
            id if operand_next && PERMITTED_LICENCES.contains(&id) => operand_next = false,
            _ => return false,
        }
    }
    !operand_next && depth == 0
}

#[cfg(test)]
mod tests {
    use super::{is_permitted_licence, is_safe_path};

    #[test]
    fn a_licence_expression_names_only_permitted_licences() {
        for good in [
            "MIT",
            "MIT OR Apache-2.0",
            "(MIT OR Apache-2.0) AND OFL-1.1",
            "CC0-1.0 AND (Zlib)",
        ] {
            assert!(is_permitted_licence(good), "{good}");
        }
        for bad in [
            "",
            "GPL-3.0-only",
            "AGPL-3.0-or-later",
            "LGPL-2.1-only",
            "MPL-2.0",
            "MIT OR GPL-2.0-only",
            "Apache-2.0 WITH LLVM-exception",
            "Apache-2.0+",
            "LicenseRef-Proprietary",
            "mit",
            "MIT AND",
            "OR MIT",
            "(MIT",
            "MIT)",
            "()",
        ] {
            assert!(!is_permitted_licence(bad), "{bad}");
        }
    }

    #[test]
    fn a_path_is_relative_with_no_dot_parts() {
        for good in ["a", "fonts/a.ttf", "a/b/c.d", "..a/b.."] {
            assert!(is_safe_path(good), "{good}");
        }
        for bad in [
            "", "/abs", "a/", "a//b", "../a", "a/../b", "./a", "a/.", "a\\b", "C:a", "a\0b", "a\nb",
        ] {
            assert!(!is_safe_path(bad), "{bad:?}");
        }
    }
}
