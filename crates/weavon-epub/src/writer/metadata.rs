use weavon_archive::xml::{self, XmlElement, XmlLimits, XmlNode, XmlOptions};
use weavon_ast::{Inline, Meta, MetaValue, sort::SortCold};
use weavon_core::shared::IntoText;
use weavon_core::{
    Context, Error, LogMessage, Result, WriterOptions,
    shared::{civil_date, meta_context::normalize_date, stringify, stringify_meta},
};

use super::escape_package as escape;

pub(super) const DC: &str = "http://purl.org/dc/elements/1.1/";
pub(super) const OPF: &str = "http://www.idpf.org/2007/opf";

/// The EPUB version and the mode, which select the form of a `meta` element.
#[derive(Clone, Copy)]
pub(super) struct Form {
    pub modern: bool,
    pub native: bool,
}

impl Form {
    /// Writes one property of the package, or of the element `refines`.
    /// EPUB 2 has no element to refine another element, so a native EPUB 2
    /// book leaves such a property out.
    fn property(self, xml: &mut String, refines: &str, key: &str, id: &str, value: &str) {
        let attribute = |name: &'static str, value: &str| {
            if value.is_empty() {
                String::new()
            } else {
                weavon_data::concat4(name, "=\"", value, "\"")
            }
        };
        let (key, value) = (&escape(key), &escape(value));
        if self.native && !self.modern {
            if refines.is_empty() {
                weavon_data::push_slices(
                    xml,
                    &["    <meta name=\"", key, "\" content=\"", value, "\" />\n"],
                );
            }
            return;
        }
        weavon_data::push_slices(
            xml,
            &[
                "    <meta",
                &attribute(" refines", refines),
                if self.modern {
                    " property=\""
                } else {
                    " name=\""
                },
                key,
                "\"",
                &attribute(" id", id),
                ">",
                value,
                "</meta>\n",
            ],
        );
    }
}

pub(super) struct Metadata {
    pub title: String,
    pub document_title: Option<String>,
    pub title_inlines: Vec<Inline>,
    pub language: String,
    pub identifier: String,
    pub timestamp: i64,
    pub xml: String,
}

impl Metadata {
    pub(super) fn new(
        meta: &Meta,
        options: &WriterOptions,
        context: &mut Context,
        form: Form,
    ) -> Result<Self> {
        let Form { modern, native } = form;
        let fixed = context.source_date_epoch();
        let timestamp = fixed.unwrap_or_else(|| compat_timestamp(context));
        let extra = extra_metadata(options, context)?;
        let extra = |key: &str| {
            let start = extra.partition_point(|element| element.name.local.as_str() < key);
            let end = extra.partition_point(|element| element.name.local.as_str() <= key);
            extra.get(start..end).into_iter().flatten()
        };
        let entries = |key, fields: &[&'static str]| {
            let mut entries = Vec::new();
            for element in extra(key) {
                entries.push(Entry::from_xml(element, fields));
            }
            if let Some(mv) = meta.get(key) {
                for value in values(mv) {
                    entries.push(Entry::from_meta(value, fields));
                }
            }
            if native {
                // EPUB permits no empty element.
                entries.retain(|entry| !entry.text.trim().is_empty());
            }
            entries
        };
        let mut title_inlines = Vec::new();
        if let Some(value) = meta.get("title") {
            // Pandoc joins all titles. A native book uses the main title.
            let main = values(value).find(|value| native && is_main_title(value));
            push_title(main.unwrap_or(value), &mut title_inlines);
        }
        let mut titles = entries("title", &["file-as", "title-type"]);
        let document_title = meta
            .get("title")
            .map(|_| stringify(&title_inlines).into_string());
        let title = if native {
            native_title(document_title.as_deref(), &titles, options, context)
        } else {
            document_title
                .clone()
                .filter(|title| !title.is_empty())
                .or_else(|| titles.first().map(|entry| entry.text.clone()))
                .unwrap_or_else(|| "UNTITLED".into())
        };
        if native {
            if titles.is_empty() {
                titles.push(Entry {
                    text: title.clone(),
                    fields: Vec::new(),
                });
            }
            if stringify(&title_inlines).trim().is_empty() {
                title_inlines = vec![Inline::Str(title.as_str().into_text())];
            }
        }
        let (language, languages) = publication_languages(
            meta,
            extra("language").next().map(element_text),
            options,
            context,
        );
        let mut ids = entries("identifier", &["identifier-type"]);
        if ids.is_empty() {
            ids.push(Entry {
                text: match fixed {
                    Some(seconds) => stable_uuid(seconds, meta),
                    None => uuid(context),
                },
                fields: Vec::new(),
            });
        }
        let identifier = ids
            .first()
            .map_or_else(String::new, |entry| entry.text.clone());

        let mut xml = String::new();
        write_entries(&mut xml, "identifier", "epub-id", ids, modern);
        write_entries(&mut xml, "title", "epub-title", titles, modern);

        let mut dates: Vec<Entry> = entries("date", &["event"])
            .into_iter()
            .filter_map(|mut date| {
                let normalized = epub_date(&date.text);
                if normalized.is_empty() {
                    None
                } else {
                    date.text = normalized;
                    Some(date)
                }
            })
            .collect();
        if dates.is_empty() {
            dates.push(Entry {
                text: iso_time(timestamp),
                fields: Vec::new(),
            });
        }
        if modern {
            if let Some(date) = dates.first() {
                dc(&mut xml, "date", "epub-date", &date.text, &[], true);
            }
        } else {
            write_entries(&mut xml, "date", "epub-date", dates, false);
        }
        dc(&mut xml, "language", "", &language, &[], modern);
        for value in languages.iter().skip(1).map(scalar) {
            if native && !language_tag(&value) {
                context.report(LogMessage::InvalidLang(value.into()));
                continue;
            }
            dc(&mut xml, "language", "", &value, &[], modern);
        }
        if let Some(MetaValue::MetaMap(settings)) = meta.get("ibooks") {
            for (key, value) in settings {
                if native && !super::conform::is_xml_name(key) {
                    continue;
                }
                let key = weavon_data::concat2("ibooks:", key);
                form.property(&mut xml, "", &key, "", &scalar(value));
            }
        }

        let people_fields = ["file-as", "role"];
        let creators = meta
            .get("author")
            .into_iter()
            .flat_map(values)
            // Pandoc takes an author only from text.
            .filter(|value| {
                native || matches!(value, MetaValue::MetaInlines(_) | MetaValue::MetaString(_))
            })
            .map(|value| {
                let mut entry = Entry::from_meta(value, &people_fields);
                if native && entry.text.is_empty() {
                    entry.text = field(value, "name").unwrap_or_default();
                }
                if field(value, "role").is_none() {
                    entry.fields.push(("role", "aut".into()));
                }
                entry
            })
            .filter(|entry| !native || !entry.text.trim().is_empty())
            .chain(entries("creator", &people_fields));
        write_entries(&mut xml, "creator", "epub-creator", creators, modern);
        write_entries(
            &mut xml,
            "contributor",
            "epub-contributor",
            entries("contributor", &people_fields),
            modern,
        );
        write_entries(
            &mut xml,
            "subject",
            "subject",
            entries("subject", if modern { &["authority", "term"] } else { &[] }),
            modern,
        );
        for key in [
            "description",
            "type",
            "format",
            "publisher",
            "source",
            "relation",
            "coverage",
            "rights",
        ] {
            let value = extra(key).next().map(element_text).or_else(|| {
                meta.get(key)
                    .map(|value| scalar(if native { plain_value(value) } else { value }))
            });
            if let Some(value) = value.filter(|value| !native || !value.trim().is_empty()) {
                dc(&mut xml, key, "", &value, &[], modern);
            }
        }

        Ok(Self {
            title,
            document_title,
            title_inlines,
            language,
            identifier,
            timestamp,
            xml,
        })
    }

    pub(super) fn append_package_metadata(
        &mut self,
        meta: &Meta,
        cover_id: Option<&str>,
        form: Form,
    ) {
        let Form { modern, native } = form;
        let xml = &mut self.xml;
        if let Some(id) = cover_id {
            weavon_data::push3(xml, "    <meta name=\"cover\" content=\"", id, "\" />\n");
        }
        if modern {
            let modified = iso_time(self.timestamp);
            form.property(xml, "", "dcterms:modified", "", &modified);
        }
        // Pandoc writes one collection of the type `series`. A native book has
        // each collection of the list, with its own type and position.
        let collections = match meta.get("belongs-to-collection") {
            Some(collection) if native => values(collection).collect(),
            collection => collection.into_iter().collect::<Vec<_>>(),
        };
        for (index, value) in collections.iter().enumerate() {
            let id = weavon_data::prefix_u64("epub-collection-", (index + 1) as u64);
            let name = scalar(if native { plain_value(value) } else { value });
            form.property(xml, "", "belongs-to-collection", &id, &name);
            let refines = weavon_data::concat2("#", &id);
            let kind = if native {
                field(value, "collection-type").or_else(|| text(meta, "collection-type"))
            } else {
                Some("series".into())
            };
            if let Some(kind) = kind {
                form.property(xml, &refines, "collection-type", "", &kind);
            }
            if native
                && let Some(position) =
                    field(value, "group-position").or_else(|| text(meta, "group-position"))
            {
                form.property(xml, &refines, "group-position", "", &position);
            }
        }
        if !native && let Some(position) = meta.get("group-position") {
            let position = scalar(position);
            form.property(xml, "#epub-collection-1", "group-position", "", &position);
        }
        if modern {
            let defaults: [(&str, &str, &[&str]); 4] = [
                ("accessModes", "schema:accessMode", &["textual"]),
                (
                    "accessModeSufficient",
                    "schema:accessModeSufficient",
                    &["textual"],
                ),
                (
                    "accessibilityFeatures",
                    "schema:accessibilityFeature",
                    &[
                        "alternativeText",
                        "readingOrder",
                        "structuralNavigation",
                        "tableOfContents",
                    ],
                ),
                (
                    "accessibilityHazards",
                    "schema:accessibilityHazard",
                    &["none"],
                ),
            ];
            for (key, property, default) in defaults {
                if let Some(MetaValue::MetaList(values)) = meta.get(key) {
                    for value in values {
                        form.property(xml, "", property, "", &scalar(value));
                    }
                } else {
                    for value in default {
                        form.property(xml, "", property, "", value);
                    }
                }
            }
            if let Some(summary) = meta.get("accessibilitySummary") {
                form.property(xml, "", "schema:accessibilitySummary", "", &scalar(summary));
            }
        }
    }
}

pub(super) fn text(meta: &Meta, key: &str) -> Option<String> {
    meta.get(key)
        .map(|value| stringify_meta(value).into_string())
        .filter(|value| !value.is_empty())
}

/// Returns the title of a native book: the `title` metadata, the first
/// `dc:title` of `--epub-metadata`, the `pagetitle` variable or the name of
/// the source file, else `UNTITLED`. EPUB requires a `dc:title`.
fn native_title(
    document_title: Option<&str>,
    titles: &[Entry],
    options: &WriterOptions,
    context: &mut Context,
) -> String {
    let named = |text: &&str| !text.trim().is_empty();
    let page_title = options
        .variables
        .get("pagetitle")
        .and_then(super::resources::value_text);
    let stem = super::source_stem(options, context);
    document_title
        .filter(named)
        .or_else(|| titles.iter().map(|entry| entry.text.as_str()).find(named))
        .or_else(|| page_title.as_deref().filter(named))
        .or_else(|| (stem != "-").then_some(stem.as_str()))
        .unwrap_or("UNTITLED")
        .to_owned()
}

/// Returns the BCP 47 language tag of a POSIX locale name such as
/// `de_DE.UTF-8@euro`. The locales `C` and `POSIX` name no language, so they
/// give `en-US`, as an unset `LANG` does.
fn locale_language(locale: Option<&str>) -> String {
    match locale.unwrap_or_default().split(['.', '@']).next() {
        None | Some("" | "C" | "POSIX") => "en-US".into(),
        Some(name) => name.replace('_', "-"),
    }
}

fn publication_languages<'a>(
    meta: &'a Meta,
    extra_language: Option<String>,
    options: &WriterOptions,
    context: &mut Context,
) -> (String, &'a [MetaValue]) {
    let native = context.compat_mode().is_native();
    let lang = meta.get("lang");
    let language = meta.get("language");
    let languages = match (native, extra_language.as_ref(), lang, language) {
        (true, None, None, Some(MetaValue::MetaList(values))) => values.as_slice(),
        _ => &[],
    };
    let language = extra_language
        .or_else(|| {
            [languages.first(), lang, language]
                .into_iter()
                .flatten()
                .map(scalar)
                .find(|value| !value.is_empty())
        })
        .or_else(|| {
            options
                .variables
                .get("lang")
                .and_then(super::resources::value_text)
        })
        .unwrap_or_else(|| {
            let lang = context.host().environment_variable("LANG");
            if native {
                locale_language(lang.as_deref())
            } else {
                lang.map_or_else(
                    || "en-US".into(),
                    |lang| lang.split('.').next().unwrap_or(&lang).replace('_', "-"),
                )
            }
        });
    if !native || language_tag(&language) {
        return (language, languages);
    }
    let corrected = locale_language(Some(&language));
    context.report(LogMessage::InvalidLang(language.into()));
    let known = language_tag(&corrected);
    let language = if known { corrected } else { "und".into() };
    (language, languages)
}

fn values(value: &MetaValue) -> impl Iterator<Item = &MetaValue> {
    match value {
        MetaValue::MetaList(values) => values.as_slice(),
        other => std::slice::from_ref(other),
    }
    .iter()
}

fn field(value: &MetaValue, key: &str) -> Option<String> {
    match value {
        MetaValue::MetaMap(map) => map
            .get(key)
            .map(|value| stringify_meta(value).into_string()),
        _ => None,
    }
}

/// Returns the text of a value. Pandoc reads a list or a map as empty text.
fn scalar(value: &MetaValue) -> String {
    match value {
        MetaValue::MetaList(_) | MetaValue::MetaMap(_) => String::new(),
        _ => stringify_meta(value).into_string(),
    }
}

fn is_main_title(value: &MetaValue) -> bool {
    field(value, "type").as_deref() == Some("main")
}

/// Appends the text of a title. Pandoc takes text and a map of the type
/// `main`.
fn push_title(value: &MetaValue, out: &mut Vec<Inline>) {
    match value {
        MetaValue::MetaInlines(inlines) => out.extend_from_slice(inlines),
        MetaValue::MetaString(text) => out.push(Inline::Str(text.clone())),
        MetaValue::MetaList(values) => {
            for value in values {
                push_title(value, out);
            }
        }
        MetaValue::MetaMap(map) if is_main_title(value) => {
            if let Some(text) = map.get("text") {
                push_title(text, out);
            }
        }
        _ => {}
    }
}

fn plain_value(value: &MetaValue) -> &MetaValue {
    match value {
        MetaValue::MetaMap(map) => map.get("text").unwrap_or(value),
        _ => value,
    }
}

struct Entry {
    text: String,
    fields: Vec<(&'static str, String)>,
}

impl Entry {
    #[inline(never)]
    fn from_meta(value: &MetaValue, fields: &[&'static str]) -> Self {
        let mut out = Vec::new();
        for &name in fields {
            if let Some(val) = field(value, input_field(name)) {
                if name != "role" {
                    out.push((name, val));
                } else if let Some(code) = relator(&val) {
                    out.push((name, code.into()));
                }
            }
        }
        Self {
            text: scalar(plain_value(value)),
            fields: out,
        }
    }

    #[inline(never)]
    fn from_xml(element: &XmlElement, fields: &[&'static str]) -> Self {
        let mut out = Vec::new();
        for &name in fields {
            let target = input_field(name);
            for (attr, value) in &element.attrs {
                if attr.prefix.as_deref() == Some("opf") && attr.local == target {
                    out.push((name, value.to_string()));
                    break;
                }
            }
        }
        Self {
            text: element_text(element),
            fields: out,
        }
    }
}

fn input_field(name: &str) -> &str {
    match name {
        "identifier-type" => "scheme",
        "title-type" => "type",
        _ => name,
    }
}

fn element_text(element: &XmlElement) -> String {
    element.text().into_string()
}

/// The codes of the MARC relator list, <https://www.loc.gov/marc/relators/>,
/// that Pandoc knows. Each code has three letters.
const RELATORS: &str = "abracpactadiadpaftanlanmannantapeaplappaqtarcardarrartasgasnatoattaucaudauiausautbddbjdbkdbkpblwbndbpdbrdbrlbslcasccpchrclicllclrcltcmmcmpcmtcndcngcnscoecolcomconcorcoscotcoucovcpccpecphcplcptcrecrpcrrcrtcslcspcstctbctectgctrctscttcurcwtdbpdfddfedftdggdisdlndncdnrdpcdptdrmdrtdsrdstdtcdtedtmdtodubedcedmedtegrelgeltengenjetrevpexpfacfdsfldflmfmdfmkfmofmpfndfpyfrggishishnrhstilliluinsinvisbitriveivrjudjuglbrlbtldrledleelellenletlgdlielillitlsalselsoltglyrmcpmdcmfpmfrmodmonmrbmrkmsdmtemusnrtopnorgormospothownpanpatpbdpblpdrpfrphtpltpmapmnpopppmpptpraprcprdpreprfprgprmprnproprpprsprtprvptapteptfpthpttpuprbrrcdrcercprddredrenresrevrpcrpsrptrpyrsersgrsprsrrstrthrtmsadscesclscrsdssecsgdsgnshtsllsngspkspnspysrvstdstgstlstmstnstrtcdtchthstldtlptrctrltydtyguvpvdgwacwalwamwatwdcwdewit";

/// Returns the MARC relator code of a role. The role is a code or a name.
fn relator(role: &str) -> Option<&str> {
    let known = RELATORS
        .as_bytes()
        .as_chunks::<3>()
        .0
        .iter()
        .any(|code| code == role.as_bytes());
    if known {
        return Some(role);
    }
    let name = role.to_lowercase();
    weavon_ast::match_name! { name.as_str(),
        "author" => Some("aut"),
        "editor" => Some("edt"),
        "translator" => Some("trl"),
        "illustrator" => Some("ill"),
        "contributor" => Some("ctb"),
        "compiler" => Some("com"),
        _ => None,
    }
}

fn epub_date(value: &str) -> String {
    let value = value.trim();
    let mut parts = value.split('-');
    let year = parts.next().unwrap_or_default();
    if year.len() == 4 && year.bytes().all(|byte| byte.is_ascii_digit()) {
        match (parts.next(), parts.next()) {
            (None, _) => return value.to_owned(),
            (Some(month), None)
                if month.len() == 2 && month.bytes().all(|byte| byte.is_ascii_digit()) =>
            {
                return value.to_owned();
            }
            _ => {}
        }
    }
    normalize_date(value).unwrap_or_default()
}

fn write_entries(
    xml: &mut String,
    key: &str,
    id: &str,
    entries: impl IntoIterator<Item = Entry>,
    modern: bool,
) {
    let mut iter = entries.into_iter();
    write_entries_dyn(xml, key, id, &mut iter, modern);
}

#[inline(never)]
fn write_entries_dyn(
    xml: &mut String,
    key: &str,
    id: &str,
    entries: &mut dyn Iterator<Item = Entry>,
    modern: bool,
) {
    for (index, entry) in entries.enumerate() {
        dc(
            xml,
            key,
            &weavon_data::concat3(id, "-", &weavon_data::usize_str(index + 1)),
            &entry.text,
            &entry.fields,
            modern,
        );
    }
}

fn dc(
    output: &mut String,
    key: &str,
    id: &str,
    value: &str,
    fields: &[(&str, String)],
    modern: bool,
) {
    weavon_data::push2(output, "    <dc:", key);
    if !id.is_empty() {
        weavon_data::push3(output, " id=\"", id, "\"");
    }
    if !modern {
        for (field, value) in fields.iter().filter(|(_, value)| !value.is_empty()) {
            let field = if *field == "identifier-type" {
                "scheme"
            } else {
                field
            };
            if field != "title-type" {
                weavon_data::push_slices(output, &[" opf:", field, "=\"", &escape(value), "\""]);
            }
        }
    }
    weavon_data::push_slices(output, &[">", &escape(value), "</dc:", key, ">\n"]);
    if modern {
        for (field, value) in fields.iter().filter(|(_, value)| !value.is_empty()) {
            let (value, scheme) = match (*field, value.as_str()) {
                ("role", role) => (role, " scheme=\"marc:relators\""),
                ("identifier-type", kind) => (onix_code(kind), " scheme=\"onix:codelist5\""),
                (_, text) => (text, ""),
            };
            weavon_data::push_slices(
                output,
                &[
                    "    <meta refines=\"#",
                    id,
                    "\" property=\"",
                    field,
                    "\"",
                    scheme,
                    ">",
                    &escape(value),
                    "</meta>\n",
                ],
            );
        }
    }
}

/// Returns the code of an identifier type in ONIX code list 5. The code `01`
/// is for each type that the list does not name.
fn onix_code(kind: &str) -> &'static str {
    weavon_ast::match_name! { kind,
        "ISBN-10" => "02",
        "GTIN-13" => "03",
        "UPC" => "04",
        "ISMN-10" => "05",
        "DOI" => "06",
        "LCCN" => "13",
        "GTIN-14" => "14",
        "ISBN-13" => "15",
        "Legal deposit number" => "17",
        "URN" => "22",
        "ISMN-13" => "25",
        "ISBN-A" => "26",
        "JP e-code" => "27",
        "OLCC number" => "28",
        _ => "01",
    }
}

fn extra_metadata(options: &WriterOptions, context: &Context) -> Result<Vec<XmlElement>> {
    let mut entries = Vec::new();
    let Some(text) = &options.epub_metadata else {
        return Ok(entries);
    };
    if text.len() as u64 > context.limits.max_input_size {
        return Err(Error::App(weavon_core::shared::text_from(
            "The EPUB metadata exceeds the input size limit.",
        )));
    }
    let mut limits = XmlLimits::from_conversion_limits(&context.conversion_limits());
    limits.max_depth = limits.max_depth.min(crate::tree::STACK_DEPTH);
    let fragment =
        xml::parse_fragment(text, &limits, XmlOptions::default()).map_err(|err| Error::Xml {
            file: weavon_core::shared::text_from("'epub metadata'"),
            message: err.format_pandoc(),
        })?;
    for node in fragment.nodes {
        if let XmlNode::Element(element) = node
            && element.name.prefix.as_deref() == Some("dc")
        {
            entries.push(element);
        }
    }
    entries.sort_cold_by(|a, b| a.name.local.cmp(&b.name.local));
    Ok(entries)
}

/// Returns the time when [`Context::source_date_epoch`] gives no fixed time.
/// Compat mode reads the variable `SOURCE_DATE_EPOCH` as Pandoc does. Else
/// the time is the current time of the host.
fn compat_timestamp(context: &mut Context) -> i64 {
    let variable = if context.compat_mode().is_compat() {
        context
            .host()
            .environment_variable("SOURCE_DATE_EPOCH")
            .and_then(|value| value.parse().ok())
    } else {
        None
    };
    variable.unwrap_or_else(|| context.host().current_time().unix_seconds)
}

/// Returns a random version 4 UUID.
fn uuid(context: &mut Context) -> String {
    let mut bytes = [0u8; 16];
    for (out, value) in bytes.iter_mut().zip(context.host().random_bytes(16)) {
        *out = value;
    }
    uuid_text(bytes, 0x40)
}

/// Returns a version 5 style UUID from the SHA-1 digest of the fixed time
/// and the metadata, so that the same input always gives the same UUID.
fn stable_uuid(seconds: i64, meta: &Meta) -> String {
    let mut payload = seconds.to_string();
    payload.push('\0');
    payload.push_str(&weavon_ast::json::to_json(&weavon_ast::Pandoc {
        meta: meta.clone(),
        blocks: Vec::new(),
    }));
    let digest = weavon_archive::media::sha1_hex(payload.as_bytes());
    let mut bytes = [0u8; 16];
    for (index, out) in bytes.iter_mut().enumerate() {
        *out = u8::from_str_radix(
            weavon_core::shared::str_range(&digest, index * 2, index * 2 + 2),
            16,
        )
        .unwrap_or(0);
    }
    uuid_text(bytes, 0x50)
}

/// Writes 16 bytes as a `urn:uuid:` with the version bits and the RFC 9562
/// variant bits.
fn uuid_text(mut bytes: [u8; 16], version: u8) -> String {
    bytes[6] = version | (bytes[6] & 0x0f);
    bytes[8] = 0x80 | (bytes[8] & 0x3f);
    let mut id = String::from("urn:uuid:");
    for (index, byte) in bytes.iter().enumerate() {
        if matches!(index, 4 | 6 | 8 | 10) {
            id.push('-');
        }
        weavon_data::push_hex(&mut id, u64::from(*byte), 2, false);
    }
    id
}

fn iso_time(unix_seconds: i64) -> String {
    let (year, month, day) = civil_date(unix_seconds.div_euclid(86_400));
    let seconds = unix_seconds.rem_euclid(86_400) as u64;
    weavon_data::iso_datetime(year, month, day, seconds)
}

/// Tells whether the text is a well-formed language tag of BCP 47, for
/// example `zh-Hant-TW`.
pub(crate) fn language_tag(tag: &str) -> bool {
    let alpha = |part: &str| part.bytes().all(|c| c.is_ascii_alphabetic());
    let digit = |part: &str| part.bytes().all(|c| c.is_ascii_digit());
    let mut parts: Vec<&str> = tag.split('-').collect();
    if parts.iter().any(|part| {
        part.is_empty() || part.len() > 8 || !part.bytes().all(|c| c.is_ascii_alphanumeric())
    }) {
        return false;
    }
    if let Some(private) = parts.iter().position(|part| part.eq_ignore_ascii_case("x")) {
        if private + 1 == parts.len() {
            return false;
        }
        parts.truncate(private);
        if parts.is_empty() {
            return true;
        }
    }
    let mut parts = parts.into_iter().peekable();
    let language = parts.next().unwrap_or_default();
    if !alpha(language) || language.len() < 2 {
        return false;
    }
    if language.len() < 4 {
        for _ in 0..3 {
            parts.next_if(|part| part.len() == 3 && alpha(part));
        }
    }
    parts.next_if(|part| part.len() == 4 && alpha(part));
    parts.next_if(|part| (part.len() == 2 && alpha(part)) || (part.len() == 3 && digit(part)));
    let variant = |part: &&str| {
        part.len() > 4 || (part.len() == 4 && part.starts_with(|c: char| c.is_ascii_digit()))
    };
    while parts.next_if(variant).is_some() {}
    while parts.next_if(|part| part.len() == 1).is_some() {
        if parts.next_if(|part| part.len() > 1).is_none() {
            return false;
        }
        while parts.next_if(|part| part.len() > 1).is_some() {}
    }
    parts.next().is_none()
}
