//! The `weavon.review_manifest` JSON of both manifest forms.

use std::borrow::Cow;
use std::fmt::Display;
use std::hash::Hash;
use std::str::FromStr;

use crate::crypto::HmacTag;
use crate::ids::{InvalidValue, ParaId, is_positive_number};
use crate::json::{Json, parse};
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

/// An object under construction. An optional field with no value is absent.
struct Object(Vec<(Cow<'static, str>, Json)>);

impl Object {
    fn new() -> Self {
        Object(Vec::new())
    }

    fn manifest(packaging: &str) -> Self {
        Self::new()
            .text("schema", MANIFEST_SCHEMA)
            .text("schema_version", SCHEMA_VERSION)
            .text("packaging", packaging)
    }

    fn field(mut self, key: &'static str, value: Json) -> Self {
        self.0.push((Cow::Borrowed(key), value));
        self
    }

    fn text(self, key: &'static str, value: impl Display) -> Self {
        self.field(key, Json::string(value))
    }

    fn optional_text(self, key: &'static str, value: Option<impl Display>) -> Self {
        match value {
            Some(value) => self.text(key, value),
            None => self,
        }
    }

    fn optional_integer(self, key: &'static str, value: Option<u32>) -> Self {
        match value {
            Some(value) => self.field(key, Json::Integer(value.into())),
            None => self,
        }
    }

    fn optional_list(self, key: &'static str, items: Vec<Json>) -> Self {
        if items.is_empty() {
            self
        } else {
            self.field(key, Json::Array(items))
        }
    }

    fn done(self) -> Json {
        Json::Object(self.0)
    }
}

impl EmbeddedCustomXmlManifest {
    /// Returns the canonical JSON of the manifest: one line with the fields in
    /// schema order. The same manifest always gives the same bytes.
    pub fn to_json(&self) -> String {
        let packaging = Object::new()
            .text(
                "item_path",
                format_args!("customXml/item{}.xml", self.packaging().item()),
            )
            .text("namespace_uri", MANIFEST_NAMESPACE)
            .field("strip_on_redact", Json::Bool(true))
            .optional_list(
                "strip_on_filing_profiles",
                self.packaging()
                    .strip_on_filing_profiles()
                    .iter()
                    .map(Json::string)
                    .collect(),
            );
        let entries = self.entries().iter().map(|entry| {
            Object::new()
                .text("block_id", &entry.block_id)
                .text("kind", entry.kind)
                .optional_integer("para_id_hint", entry.para_id_hint.map(ParaId::get))
                .optional_text("exported_hmac_sha256", entry.exported_hmac_sha256)
                .done()
        });
        Object::manifest(EMBEDDED)
            .text("review_id", self.review_id())
            .text("weavon_version", self.weavon_version())
            .field("custom_xml_packaging", packaging.done())
            .field("entries", Json::Array(entries.collect()))
            .done()
            .render()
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
        let export_options = Object::new()
            .text("compat_mode", options.compat_mode)
            .text("track_changes", options.track_changes)
            .field("number_sections", Json::Bool(options.number_sections))
            .field("toc", Json::Bool(options.toc))
            .optional_list(
                "extensions",
                options.extensions.iter().map(Json::string).collect(),
            )
            .optional_text("reference_doc_digest", options.reference_doc_digest)
            .optional_text("template_digest", options.template_digest);
        let blocks = self.blocks().iter().enumerate().map(|(order, block)| {
            Object::new()
                .field("order", Json::Integer(order as u64))
                .text("block_id", &block.block_id)
                .text("locator", &block.locator)
                .text("kind", block.kind)
                .text("exported_digest_sha256", block.exported_digest_sha256)
                .text("exported_hmac_sha256", block.exported_hmac_sha256)
                .optional_text("source_locator", block.source_locator.as_ref())
                .optional_integer("para_id_hint", block.para_id_hint.map(ParaId::get))
                .done()
        });
        let object = Object::manifest(SIDECAR)
            .text("review_id", &record.review_id)
            .text("weavon_version", &record.weavon_version)
            .text("source_format", record.source_format)
            .text("source_digest", record.source_digest)
            .text("digest_basis", DIGEST_BASIS)
            .text("content_tree_digest", self.content_tree_digest())
            .optional_text("exported_docx_digest", record.exported_docx_digest)
            .text("hmac_key_ref", self.hmac_key_ref())
            .field("export_options", export_options.done())
            .field("normalization", normalization().done())
            .field("blocks", Json::Array(blocks.collect()));
        let object = match &record.snapshot_ref {
            Some(snapshot) => object.field("snapshot_ref", snapshot_json(snapshot)),
            None => object,
        };
        object
            .optional_list(
                "prior_author_revision_ids",
                record
                    .prior_author_revision_ids
                    .iter()
                    .map(|id| Json::Integer((*id).into()))
                    .collect(),
            )
            .done()
            .render()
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

fn normalization() -> Object {
    Object::new()
        .text("unicode_form", "NFC")
        .text("prose_whitespace", "collapse_inline")
        .text("verbatim_whitespace", "preserve_verbatim")
        .field(
            "verbatim_block_kinds",
            Json::Array(VERBATIM_KINDS.iter().map(Json::string).collect()),
        )
        .text("hash_algorithm", "sha256")
}

fn snapshot_json(snapshot: &SnapshotRef) -> Json {
    match snapshot {
        SnapshotRef::GitObject { oid } => Object::new().text("kind", "git_object").text("oid", oid),
        SnapshotRef::LocalSnapshot { relative_path } => Object::new()
            .text("kind", "local_snapshot")
            .text("relative_path", relative_path),
        SnapshotRef::SentCopy {
            exported_docx_digest,
        } => Object::new()
            .text("kind", "sent_copy")
            .text("exported_docx_digest", exported_docx_digest),
    }
    .done()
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
        let value = parse(text).map_err(|error| {
            let (offset, detail) = (error.offset, error.detail);
            ManifestError::new("$", ManifestProblem::Syntax { offset, detail })
        })?;
        let mut root = Fields::new("$".to_owned(), value)?;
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

fn read_embedded(mut root: Fields) -> Result<EmbeddedCustomXmlManifest, ManifestError> {
    let review_id = root.parsed("review_id")?;
    let weavon_version = root.parsed("weavon_version")?;
    let mut packaging = root.object("custom_xml_packaging")?;
    let entries = root.objects("entries")?;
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

    let entries = entries
        .into_iter()
        .map(|mut entry| {
            let read = EmbeddedEntry {
                block_id: entry.parsed("block_id")?,
                kind: entry.parsed("kind")?,
                para_id_hint: entry.para_id_hint()?,
                exported_hmac_sha256: entry.optional("exported_hmac_sha256", HmacTag::parse)?,
            };
            entry.finish().map(|()| read)
        })
        .collect::<Result<_, _>>()?;
    let packaging = CustomXmlPackaging::from_parts(item.to_owned(), profiles);
    EmbeddedCustomXmlManifest::new(review_id, weavon_version, packaging, entries)
}

fn read_sidecar(mut root: Fields) -> Result<LocalSidecarManifest, ManifestError> {
    root.constant("digest_basis", DIGEST_BASIS)?;
    let mut fields = root.object("normalization")?;
    if !normalization()
        .0
        .into_iter()
        .all(|(key, value)| fields.take_optional(&key) == Some(value))
    {
        let expected = InvalidValue::new("the normalization of schema version 1.0");
        return Err(ManifestError::invalid(fields.path, expected));
    }
    fields.finish()?;
    let hmac_key_ref = root.parsed("hmac_key_ref")?;
    let content_tree_digest = root.parsed("content_tree_digest")?;
    let blocks = root.objects("blocks")?;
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
            extensions: options.unique_list("extensions", string)?,
            reference_doc_digest: options.optional("reference_doc_digest", str::parse)?,
            template_digest: options.optional("template_digest", str::parse)?,
        },
        snapshot_ref,
        prior_author_revision_ids: root
            .unique_list("prior_author_revision_ids", revision_id)?
            .into_iter()
            .collect(),
    };
    options.finish()?;
    root.finish()?;

    let blocks = blocks
        .into_iter()
        .enumerate()
        .map(|(order, mut block)| {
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
            block.finish().map(|()| read)
        })
        .collect::<Result<_, _>>()?;
    LocalSidecarManifest::from_parts(record, hmac_key_ref, content_tree_digest, blocks)
}

fn read_snapshot(mut fields: Fields) -> Result<SnapshotRef, ManifestError> {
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
struct Fields {
    path: String,
    left: Vec<(Cow<'static, str>, Json)>,
}

impl Fields {
    fn new(path: String, value: Json) -> Result<Self, ManifestError> {
        match value {
            Json::Object(left) => Ok(Fields { path, left }),
            _ => Err(ManifestError::invalid(path, InvalidValue::new("an object"))),
        }
    }

    fn path(&self, key: &str) -> String {
        format!("{}.{key}", self.path)
    }

    fn take_optional(&mut self, key: &str) -> Option<Json> {
        let index = self.left.iter().position(|(name, _)| name == key)?;
        Some(self.left.swap_remove(index).1)
    }

    fn take(&mut self, key: &str) -> Result<Json, ManifestError> {
        self.take_optional(key)
            .ok_or_else(|| ManifestError::new(self.path(key), ManifestProblem::Missing))
    }

    fn finish(self) -> Result<(), ManifestError> {
        match self.left.first() {
            Some((key, _)) => Err(ManifestError::new(self.path(key), ManifestProblem::Unknown)),
            None => Ok(()),
        }
    }

    fn invalid(&self, key: &str, expected: &'static str) -> ManifestError {
        ManifestError::invalid(self.path(key), InvalidValue::new(expected))
    }

    fn optional<T>(
        &mut self,
        key: &str,
        read: impl FnOnce(&str) -> Result<T, InvalidValue>,
    ) -> Result<Option<T>, ManifestError> {
        match self.take_optional(key) {
            None => Ok(None),
            Some(Json::String(text)) => read(&text)
                .map(Some)
                .map_err(|error| ManifestError::invalid(self.path(key), error)),
            Some(_) => Err(self.invalid(key, "a string")),
        }
    }

    fn required<T>(
        &mut self,
        key: &str,
        read: impl FnOnce(&str) -> Result<T, InvalidValue>,
    ) -> Result<T, ManifestError> {
        self.optional(key, read)?
            .ok_or_else(|| ManifestError::new(self.path(key), ManifestProblem::Missing))
    }

    fn parsed<T: FromStr<Err = InvalidValue>>(&mut self, key: &str) -> Result<T, ManifestError> {
        self.required(key, str::parse)
    }

    fn text(&mut self, key: &str) -> Result<String, ManifestError> {
        self.required(key, |text| Ok(text.to_owned()))
    }

    fn constant(&mut self, key: &str, expected: &'static str) -> Result<(), ManifestError> {
        self.required(key, |text| {
            (text == expected)
                .then_some(())
                .ok_or(InvalidValue::new(expected))
        })
    }

    fn boolean(&mut self, key: &str) -> Result<bool, ManifestError> {
        match self.take(key)? {
            Json::Bool(value) => Ok(value),
            _ => Err(self.invalid(key, "true or false")),
        }
    }

    fn integer(&mut self, key: &str) -> Result<u64, ManifestError> {
        match self.take(key)? {
            Json::Integer(value) => Ok(value),
            _ => Err(self.invalid(key, "an integer")),
        }
    }

    fn para_id_hint(&mut self) -> Result<Option<ParaId>, ManifestError> {
        const KEY: &str = "para_id_hint";
        const EXPECTED: &str = "an integer from 1 to 2147483647";
        match self.take_optional(KEY) {
            None => Ok(None),
            Some(Json::Integer(value)) => u32::try_from(value)
                .ok()
                .and_then(|value| ParaId::new(value).ok())
                .map(Some)
                .ok_or_else(|| self.invalid(KEY, EXPECTED)),
            Some(_) => Err(self.invalid(KEY, EXPECTED)),
        }
    }

    fn object(&mut self, key: &str) -> Result<Fields, ManifestError> {
        let value = self.take(key)?;
        Fields::new(self.path(key), value)
    }

    fn objects(&mut self, key: &str) -> Result<Vec<Fields>, ManifestError> {
        let Json::Array(items) = self.take(key)? else {
            return Err(self.invalid(key, "an array"));
        };
        let path = self.path(key);
        items
            .into_iter()
            .enumerate()
            .map(|(index, item)| Fields::new(format!("{path}[{index}]"), item))
            .collect()
    }

    /// Returns the items of an optional list. A list that is there has one or
    /// more items, and no item occurs two times.
    fn unique_list<T: Eq + Hash>(
        &mut self,
        key: &str,
        read: impl Fn(Json) -> Result<T, InvalidValue>,
    ) -> Result<Vec<T>, ManifestError> {
        let Some(value) = self.take_optional(key) else {
            return Ok(Vec::new());
        };
        let path = self.path(key);
        let Json::Array(items) = value else {
            return Err(self.invalid(key, "an array"));
        };
        if items.is_empty() {
            return Err(ManifestError::new(path, ManifestProblem::Empty));
        }
        let item_path = |index| format!("{path}[{index}]");
        let items = items
            .into_iter()
            .enumerate()
            .map(|(index, item)| {
                read(item).map_err(|error| ManifestError::invalid(item_path(index), error))
            })
            .collect::<Result<Vec<T>, _>>()?;
        check_unique(items.iter().enumerate(), item_path)?;
        Ok(items)
    }
}

fn string(value: Json) -> Result<String, InvalidValue> {
    match value {
        Json::String(text) => Ok(text),
        _ => Err(InvalidValue::new("a string")),
    }
}

fn revision_id(value: Json) -> Result<u32, InvalidValue> {
    match value {
        Json::Integer(id) => u32::try_from(id).ok().filter(|id| *id <= MAX_REVISION_ID),
        _ => None,
    }
    .ok_or(REVISION_ID_RANGE)
}
