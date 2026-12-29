//! `tools/list` can go to a model, so a schema names only the members that a
//! tool adds to its result and `untrusted`.

pub(super) struct Field {
    name: &'static str,
    kind: &'static str,
}

const fn text(name: &'static str) -> Field {
    field(name, "string")
}

const fn integer(name: &'static str) -> Field {
    field(name, "integer")
}

const fn boolean(name: &'static str) -> Field {
    field(name, "boolean")
}

const fn array(name: &'static str) -> Field {
    field(name, "array")
}

const fn field(name: &'static str, kind: &'static str) -> Field {
    Field { name, kind }
}

const UNTRUSTED: Field = boolean("untrusted");
const REVISION: Field = field("revision", "object");

pub(super) const FIND: &[Field] = &[
    array("matches"),
    boolean("truncated"),
    array("skipped"),
    REVISION,
    UNTRUSTED,
];

pub(super) const INSPECT: &[Field] = &[
    text("format"),
    integer("blocks"),
    array("metadata"),
    array("outline"),
    array("parts"),
    REVISION,
    UNTRUSTED,
];

pub(super) const READ: &[Field] = &[
    text("text"),
    integer("tokens"),
    boolean("truncated"),
    text("address"),
    array("warnings"),
    REVISION,
    UNTRUSTED,
];

pub(super) const EDIT: &[Field] = &[
    text("old_sha256"),
    text("new_sha256"),
    text("output_path"),
    boolean("in_place"),
    boolean("dry_run"),
    array("changes"),
    text("undo_path"),
    #[cfg(feature = "office-edit")]
    text("calculation"),
    UNTRUSTED,
];

pub(super) const CHECK: &[Field] = &[array("findings"), REVISION, UNTRUSTED];

pub(super) const CONVERT: &[Field] = &[text("text"), text("mime_type"), text("base64"), UNTRUSTED];

pub(super) fn json(fields: &[Field]) -> String {
    let properties: Vec<String> = fields
        .iter()
        .map(|field| weavon_data::concat5("\"", field.name, "\":{\"type\":\"", field.kind, "\"}"))
        .collect();
    weavon_data::concat3(
        r#"{"type":"object","properties":{"#,
        &properties.join(","),
        "}}",
    )
}
