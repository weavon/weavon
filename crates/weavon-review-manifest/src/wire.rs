//! The `weavon.review_manifest` JSON of both manifest forms.

use std::str::FromStr;

use weavon_base::json::{JsonKind, JsonRef};

use crate::crypto::HmacTag;
use crate::ids::{InvalidValue, ParaId, is_positive_number};
use crate::json::{self, Writer, parse};
use crate::manifest::{
    CustomXmlPackaging, EmbeddedCustomXmlManifest, EmbeddedEntry, ExportOptions,
    LocalSidecarManifest, MAX_REVISION_ID, ManifestError, ManifestProblem, REVISION_ID_RANGE,
    ReviewManifest, SendRecord, SidecarBlock, SnapshotRef, check_unique,
};

/// The XML namespace of an embedded manifest.
pub const MANIFEST_NAMESPACE: &str = "https://weavon.org/ns/review-manifest/1.0";

/// The `schema` value of a manifest.
pub const MANIFEST_SCHEMA: &str = "weavon.review_manifest";

const SCHEMA_VERSION: &str = "1.0";
const EMBEDDED: &str = "embedded_custom_xml";
const SIDECAR: &str = "local_sidecar";
const DIGEST_BASIS: &str = "exported_docx_readback_v1";
const VERBATIM_KINDS: [&str; 2] = ["code_block", "raw_block"];

fn write_header(w: &mut Writer<'_>, packaging: &str) {
    w.str("schema", MANIFEST_SCHEMA);
    w.str("schema_version", SCHEMA_VERSION);
    w.str("packaging", packaging);
}

impl EmbeddedCustomXmlManifest {
    /// Returns the canonical JSON of the manifest: one line with the fields in
    /// schema order. The same manifest always gives the same bytes.
    pub fn to_json(&self) -> String {
        let mut out = String::new();
        Writer::object(&mut out, |w| {
            write_header(w, EMBEDDED);
            w.str("review_id", self.review_id().as_str());
            w.str("weavon_version", self.weavon_version().as_str());
            w.sub_object("custom_xml_packaging", |p| {
                p.display(
                    "item_path",
                    &format_args!("customXml/item{}.xml", self.packaging().item()),
                );
                p.str("namespace_uri", MANIFEST_NAMESPACE);
                p.bool("strip_on_redact", true);
                let profiles = self.packaging().strip_on_filing_profiles();
                if !profiles.is_empty() {
                    p.array("strip_on_filing_profiles", |arr| {
                        for profile in profiles {
                            arr.str(profile.as_str());
                        }
                    });
                }
            });
            w.array("entries", |arr| {
                for entry in self.entries() {
                    arr.object(|e| {
                        e.str("block_id", entry.block_id.as_str());
                        e.str("kind", entry.kind.as_str());
                        e.opt_u32("para_id_hint", entry.para_id_hint.map(ParaId::get));
                        if let Some(tag) = &entry.exported_hmac_sha256 {
                            e.display("exported_hmac_sha256", tag);
                        }
                    });
                }
            });
        });
        out
    }

    /// Reads the JSON of an embedded manifest.
    ///
    /// # Errors
    ///
    /// Returns an error when the text is not a valid embedded manifest.
    pub fn from_json(text: &str) -> Result<Self, ManifestError> {
        match ReviewManifest::from_json(text)? {
            ReviewManifest::EmbeddedCustomXml(manifest) => Ok(manifest),
            ReviewManifest::LocalSidecar(_) => Err(wrong_packaging(EMBEDDED)),
        }
    }
}

impl LocalSidecarManifest {
    /// Returns the canonical JSON of the manifest: one line with the fields in
    /// schema order. The same manifest always gives the same bytes.
    pub fn to_json(&self) -> String {
        let record = self.record();
        let options = &record.export_options;
        let mut out = String::new();
        Writer::object(&mut out, |w| {
            write_header(w, SIDECAR);
            w.str("review_id", record.review_id.as_str());
            w.str("weavon_version", record.weavon_version.as_str());
            w.str("source_format", record.source_format.as_str());
            w.display("source_digest", &record.source_digest);
            w.str("digest_basis", DIGEST_BASIS);
            w.display("content_tree_digest", &self.content_tree_digest());
            if let Some(digest) = &record.exported_docx_digest {
                w.display("exported_docx_digest", digest);
            }
            w.display("hmac_key_ref", self.hmac_key_ref());
            w.sub_object("export_options", |o| {
                o.str("compat_mode", options.compat_mode.as_str());
                o.str("track_changes", options.track_changes.as_str());
                o.bool("number_sections", options.number_sections);
                o.bool("toc", options.toc);
                if !options.extensions.is_empty() {
                    o.array("extensions", |arr| {
                        for ext in &options.extensions {
                            arr.str(ext);
                        }
                    });
                }
                if let Some(digest) = &options.reference_doc_digest {
                    o.display("reference_doc_digest", digest);
                }
                if let Some(digest) = &options.template_digest {
                    o.display("template_digest", digest);
                }
            });
            w.sub_object("normalization", |n| {
                n.str("unicode_form", "NFC");
                n.str("prose_whitespace", "collapse_inline");
                n.str("verbatim_whitespace", "preserve_verbatim");
                n.array("verbatim_block_kinds", |arr| {
                    for kind in VERBATIM_KINDS {
                        arr.str(kind);
                    }
                });
                n.str("hash_algorithm", "sha256");
            });
            w.array("blocks", |arr| {
                for (order, block) in self.blocks().iter().enumerate() {
                    arr.object(|b| {
                        b.u64("order", order as u64);
                        b.str("block_id", block.block_id.as_str());
                        b.str("locator", block.locator.as_str());
                        b.str("kind", block.kind.as_str());
                        b.display("exported_digest_sha256", &block.exported_digest_sha256);
                        b.display("exported_hmac_sha256", &block.exported_hmac_sha256);
                        if let Some(loc) = &block.source_locator {
                            b.str("source_locator", loc.as_str());
                        }
                        b.opt_u32("para_id_hint", block.para_id_hint.map(ParaId::get));
                    });
                }
            });
            if let Some(snapshot) = &record.snapshot_ref {
                w.sub_object("snapshot_ref", |s| match snapshot {
                    SnapshotRef::GitObject { oid } => {
                        s.str("kind", "git_object");
                        s.display("oid", oid);
                    }
                    SnapshotRef::LocalSnapshot { relative_path } => {
                        s.str("kind", "local_snapshot");
                        s.display("relative_path", relative_path);
                    }
                    SnapshotRef::SentCopy {
                        exported_docx_digest,
                    } => {
                        s.str("kind", "sent_copy");
                        s.display("exported_docx_digest", exported_docx_digest);
                    }
                });
            }
            if !record.prior_author_revision_ids.is_empty() {
                w.array("prior_author_revision_ids", |arr| {
                    for &id in &record.prior_author_revision_ids {
                        arr.u64(u64::from(id));
                    }
                });
            }
        });
        out
    }

    /// Reads the JSON of a local sidecar manifest.
    ///
    /// # Errors
    ///
    /// Returns an error when the text is not a valid sidecar manifest.
    pub fn from_json(text: &str) -> Result<Self, ManifestError> {
        match ReviewManifest::from_json(text)? {
            ReviewManifest::LocalSidecar(manifest) => Ok(*manifest),
            ReviewManifest::EmbeddedCustomXml(_) => Err(wrong_packaging(SIDECAR)),
        }
    }
}

fn wrong_packaging(expected: &'static str) -> ManifestError {
    ManifestError::invalid("$.packaging", InvalidValue::new(expected))
}

impl ReviewManifest {
    /// Reads the JSON of a manifest of any form.
    ///
    /// The parser accepts only the fields of the form that `packaging` names.
    /// It rejects a duplicate key.
    ///
    /// # Errors
    ///
    /// Returns an error when the text is not a valid manifest.
    pub fn from_json(text: &str) -> Result<Self, ManifestError> {
        let parsed = parse(text).map_err(|error| {
            let (offset, detail) = (error.offset, error.detail);
            ManifestError::new("$", ManifestProblem::Syntax { offset, detail })
        })?;
        let mut root = Fields::new("$".to_owned(), parsed.root())?;
        root.constant("schema", MANIFEST_SCHEMA)?;
        root.constant("schema_version", SCHEMA_VERSION)?;
        let packaging = root.text("packaging")?;
        match packaging.as_str() {
            EMBEDDED => read_embedded(root).map(ReviewManifest::EmbeddedCustomXml),
            SIDECAR => read_sidecar(root).map(|m| ReviewManifest::LocalSidecar(Box::new(m))),
            _ => Err(wrong_packaging("embedded_custom_xml or local_sidecar")),
        }
    }

    /// Returns the canonical JSON of the manifest.
    pub fn to_json(&self) -> String {
        match self {
            ReviewManifest::EmbeddedCustomXml(manifest) => manifest.to_json(),
            ReviewManifest::LocalSidecar(manifest) => manifest.to_json(),
        }
    }
}

#[inline(never)]
fn read_embedded(mut root: Fields<'_>) -> Result<EmbeddedCustomXmlManifest, ManifestError> {
    let review_id = root.parsed("review_id")?;
    let weavon_version = root.parsed("weavon_version")?;
    let mut packaging = root.object("custom_xml_packaging")?;
    let entries_raw = root.objects("entries")?;
    root.finish()?;

    let item_path = packaging.text("item_path")?;
    let item = item_path
        .strip_prefix("customXml/item")
        .and_then(|rest| rest.strip_suffix(".xml"))
        .filter(|number| is_positive_number(number))
        .ok_or_else(|| {
            let expected = InvalidValue::new("customXml/itemN.xml with N from 1");
            ManifestError::invalid(packaging.path("item_path"), expected)
        })?;
    packaging.constant("namespace_uri", MANIFEST_NAMESPACE)?;
    if !packaging.boolean("strip_on_redact")? {
        let path = packaging.path("strip_on_redact");
        return Err(ManifestError::invalid(path, InvalidValue::new("true")));
    }
    let profiles =
        packaging.unique_list("strip_on_filing_profiles", |item| string(item)?.parse())?;
    packaging.finish()?;

    let mut entries = Vec::with_capacity(entries_raw.len());
    for mut entry in entries_raw {
        let read = EmbeddedEntry {
            block_id: entry.parsed("block_id")?,
            kind: entry.parsed("kind")?,
            para_id_hint: entry.para_id_hint()?,
            exported_hmac_sha256: entry.optional("exported_hmac_sha256", HmacTag::parse)?,
        };
        entry.finish()?;
        entries.push(read);
    }
    let packaging = CustomXmlPackaging::from_parts(item.to_owned(), profiles);
    EmbeddedCustomXmlManifest::new(review_id, weavon_version, packaging, entries)
}

#[inline(never)]
fn check_normalization(mut fields: Fields<'_>) -> Result<(), ManifestError> {
    let fail = |path: String| {
        Err(ManifestError::invalid(
            path,
            InvalidValue::new("the normalization of schema version 1.0"),
        ))
    };
    let ok_str = |fields: &mut Fields<'_>, key: &str, expected: &str| {
        matches!(
            fields.take_optional(key).map(|v| v.kind()),
            Some(JsonKind::String(s)) if s == expected
        )
    };
    if !ok_str(&mut fields, "unicode_form", "NFC")
        || !ok_str(&mut fields, "prose_whitespace", "collapse_inline")
        || !ok_str(&mut fields, "verbatim_whitespace", "preserve_verbatim")
        || !ok_str(&mut fields, "hash_algorithm", "sha256")
    {
        return fail(fields.path);
    }
    let Some(kinds) = fields.take_optional("verbatim_block_kinds") else {
        return fail(fields.path);
    };
    let JsonKind::Array(len) = kinds.kind() else {
        return fail(fields.path);
    };
    if len != VERBATIM_KINDS.len() {
        return fail(fields.path);
    }
    for (idx, expected) in VERBATIM_KINDS.iter().enumerate() {
        if !matches!(
            kinds.element(idx).map(|v| v.kind()),
            Some(JsonKind::String(s)) if s == *expected
        ) {
            return fail(fields.path);
        }
    }
    fields.finish()
}

#[inline(never)]
fn read_sidecar(mut root: Fields<'_>) -> Result<LocalSidecarManifest, ManifestError> {
    root.constant("digest_basis", DIGEST_BASIS)?;
    check_normalization(root.object("normalization")?)?;
    let hmac_key_ref = root.parsed("hmac_key_ref")?;
    let content_tree_digest = root.parsed("content_tree_digest")?;
    let blocks_raw = root.objects("blocks")?;
    let mut options = root.object("export_options")?;
    let snapshot_ref = match root.take_optional("snapshot_ref") {
        Some(value) => Some(read_snapshot(Fields::new(
            root.path("snapshot_ref"),
            value,
        )?)?),
        None => None,
    };
    let record = SendRecord {
        review_id: root.parsed("review_id")?,
        weavon_version: root.parsed("weavon_version")?,
        source_format: root.parsed("source_format")?,
        source_digest: root.parsed("source_digest")?,
        exported_docx_digest: root.optional("exported_docx_digest", str::parse)?,
        export_options: ExportOptions {
            compat_mode: options.parsed("compat_mode")?,
            track_changes: options.parsed("track_changes")?,
            number_sections: options.boolean("number_sections")?,
            toc: options.boolean("toc")?,
            extensions: options.unique_list("extensions", |v| Ok(string(v)?.to_owned()))?,
            reference_doc_digest: options.optional("reference_doc_digest", str::parse)?,
            template_digest: options.optional("template_digest", str::parse)?,
        },
        snapshot_ref,
        prior_author_revision_ids: {
            let mut ids = std::collections::BTreeSet::new();
            for id in root.unique_list("prior_author_revision_ids", revision_id)? {
                ids.insert(id);
            }
            ids
        },
    };
    options.finish()?;
    root.finish()?;

    let mut blocks = Vec::with_capacity(blocks_raw.len());
    for (order, mut block) in blocks_raw.into_iter().enumerate() {
        if block.integer("order")? != order as u64 {
            let expected = InvalidValue::new("the position of the block, from 0");
            return Err(ManifestError::invalid(block.path("order"), expected));
        }
        let read = SidecarBlock {
            block_id: block.parsed("block_id")?,
            locator: block.parsed("locator")?,
            kind: block.parsed("kind")?,
            exported_digest_sha256: block.parsed("exported_digest_sha256")?,
            exported_hmac_sha256: block.required("exported_hmac_sha256", HmacTag::parse)?,
            source_locator: block.optional("source_locator", str::parse)?,
            para_id_hint: block.para_id_hint()?,
        };
        block.finish()?;
        blocks.push(read);
    }
    LocalSidecarManifest::from_parts(record, hmac_key_ref, content_tree_digest, blocks)
}

#[inline(never)]
fn read_snapshot(mut fields: Fields<'_>) -> Result<SnapshotRef, ManifestError> {
    let kind = fields.text("kind")?;
    let snapshot = match kind.as_str() {
        "git_object" => SnapshotRef::GitObject {
            oid: fields.parsed("oid")?,
        },
        "local_snapshot" => SnapshotRef::LocalSnapshot {
            relative_path: fields.parsed("relative_path")?,
        },
        "sent_copy" => SnapshotRef::SentCopy {
            exported_docx_digest: fields.parsed("exported_docx_digest")?,
        },
        _ => {
            let expected = InvalidValue::new("git_object, local_snapshot or sent_copy");
            return Err(ManifestError::invalid(fields.path("kind"), expected));
        }
    };
    fields.finish().map(|()| snapshot)
}

/// The fields of an object that the reader did not take yet.
struct Fields<'a> {
    path: String,
    left: Vec<(&'a str, JsonRef<'a>)>,
}

impl<'a> Fields<'a> {
    #[inline(never)]
    fn new(path: String, value: JsonRef<'a>) -> Result<Self, ManifestError> {
        match value.kind() {
            JsonKind::Object(len) => {
                let mut left = Vec::with_capacity(len);
                for i in 0..len {
                    if let Some(pair) = value.field(i) {
                        left.push(pair);
                    }
                }
                Ok(Fields { path, left })
            }
            _ => Err(ManifestError::invalid(path, InvalidValue::new("an object"))),
        }
    }

    #[inline(never)]
    fn path(&self, key: &str) -> String {
        format!("{}.{key}", self.path)
    }

    #[inline(never)]
    fn take_optional(&mut self, key: &str) -> Option<JsonRef<'a>> {
        let index = self.left.iter().position(|(name, _)| *name == key)?;
        Some(self.left.swap_remove(index).1)
    }

    #[inline(never)]
    fn take(&mut self, key: &str) -> Result<JsonRef<'a>, ManifestError> {
        self.take_optional(key).ok_or_else(|| self.missing(key))
    }

    #[inline(never)]
    fn missing(&self, key: &str) -> ManifestError {
        ManifestError::new(self.path(key), ManifestProblem::Missing)
    }

    #[inline(never)]
    fn finish(self) -> Result<(), ManifestError> {
        match self.left.first() {
            Some((key, _)) => Err(ManifestError::new(self.path(key), ManifestProblem::Unknown)),
            None => Ok(()),
        }
    }

    #[inline(never)]
    fn invalid(&self, key: &str, expected: &'static str) -> ManifestError {
        ManifestError::invalid(self.path(key), InvalidValue::new(expected))
    }

    #[inline(never)]
    fn invalid_value(&self, key: &str, error: InvalidValue) -> ManifestError {
        ManifestError::invalid(self.path(key), error)
    }

    #[inline(never)]
    fn optional_str(&mut self, key: &str) -> Result<Option<&'a str>, ManifestError> {
        match self.take_optional(key) {
            None => Ok(None),
            Some(node) => match node.kind() {
                JsonKind::String(text) => Ok(Some(text)),
                _ => Err(self.invalid(key, "a string")),
            },
        }
    }

    #[inline(never)]
    fn required_str(&mut self, key: &str) -> Result<&'a str, ManifestError> {
        self.optional_str(key)?.ok_or_else(|| self.missing(key))
    }

    fn optional<T>(
        &mut self,
        key: &str,
        read: fn(&str) -> Result<T, InvalidValue>,
    ) -> Result<Option<T>, ManifestError> {
        match self.optional_str(key)? {
            None => Ok(None),
            Some(text) => read(text)
                .map(Some)
                .map_err(|error| self.invalid_value(key, error)),
        }
    }

    fn required<T>(
        &mut self,
        key: &str,
        read: fn(&str) -> Result<T, InvalidValue>,
    ) -> Result<T, ManifestError> {
        let text = self.required_str(key)?;
        read(text).map_err(|error| self.invalid_value(key, error))
    }

    fn parsed<T: FromStr<Err = InvalidValue>>(&mut self, key: &str) -> Result<T, ManifestError> {
        self.required(key, str::parse)
    }

    #[inline(never)]
    fn text(&mut self, key: &str) -> Result<String, ManifestError> {
        self.required_str(key).map(str::to_owned)
    }

    #[inline(never)]
    fn constant(&mut self, key: &str, expected: &'static str) -> Result<(), ManifestError> {
        let text = self.required_str(key)?;
        if text == expected {
            Ok(())
        } else {
            Err(self.invalid(key, expected))
        }
    }

    #[inline(never)]
    fn boolean(&mut self, key: &str) -> Result<bool, ManifestError> {
        match self.take(key)?.kind() {
            JsonKind::Bool(value) => Ok(value),
            _ => Err(self.invalid(key, "true or false")),
        }
    }

    #[inline(never)]
    fn integer(&mut self, key: &str) -> Result<u64, ManifestError> {
        json::integer(self.take(key)?).ok_or_else(|| self.invalid(key, "an integer"))
    }

    #[inline(never)]
    fn para_id_hint(&mut self) -> Result<Option<ParaId>, ManifestError> {
        const KEY: &str = "para_id_hint";
        const EXPECTED: &str = "an integer from 1 to 2147483647";
        match self.take_optional(KEY) {
            None => Ok(None),
            Some(node) => json::integer(node)
                .and_then(|value| u32::try_from(value).ok())
                .and_then(|value| ParaId::new(value).ok())
                .map(Some)
                .ok_or_else(|| self.invalid(KEY, EXPECTED)),
        }
    }

    #[inline(never)]
    fn object(&mut self, key: &str) -> Result<Fields<'a>, ManifestError> {
        let value = self.take(key)?;
        Fields::new(self.path(key), value)
    }

    #[inline(never)]
    fn objects(&mut self, key: &str) -> Result<Vec<Fields<'a>>, ManifestError> {
        let arr = self.take(key)?;
        let JsonKind::Array(len) = arr.kind() else {
            return Err(self.invalid(key, "an array"));
        };
        let path = self.path(key);
        let mut out = Vec::with_capacity(len);
        for index in 0..len {
            let item = arr
                .element(index)
                .ok_or_else(|| self.invalid(key, "an array"))?;
            out.push(Fields::new(format!("{path}[{index}]"), item)?);
        }
        Ok(out)
    }

    /// Returns the items of an optional list. A list that is there has one or
    /// more items, and no item occurs two times.
    fn unique_list<T: Ord>(
        &mut self,
        key: &str,
        read: fn(JsonRef<'_>) -> Result<T, InvalidValue>,
    ) -> Result<Vec<T>, ManifestError> {
        let Some(value) = self.take_optional(key) else {
            return Ok(Vec::new());
        };
        let path = self.path(key);
        let JsonKind::Array(len) = value.kind() else {
            return Err(self.invalid(key, "an array"));
        };
        if len == 0 {
            return Err(ManifestError::new(path, ManifestProblem::Empty));
        }
        let item_path = |index| format!("{path}[{index}]");
        let mut items = Vec::with_capacity(len);
        for index in 0..len {
            let item = value
                .element(index)
                .ok_or_else(|| self.invalid(key, "an array"))?;
            items
                .push(read(item).map_err(|error| ManifestError::invalid(item_path(index), error))?);
        }
        check_unique(items.iter().enumerate(), item_path)?;
        Ok(items)
    }
}

fn string(value: JsonRef<'_>) -> Result<&str, InvalidValue> {
    match value.kind() {
        JsonKind::String(text) => Ok(text),
        _ => Err(InvalidValue::new("a string")),
    }
}

fn revision_id(value: JsonRef<'_>) -> Result<u32, InvalidValue> {
    json::integer(value)
        .and_then(|id| u32::try_from(id).ok())
        .filter(|id| *id <= MAX_REVISION_ID)
        .ok_or(REVISION_ID_RANGE)
}
