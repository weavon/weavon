//! The output schemas of the listed tools. A schema gives the type of each
//! member that a tool adds to its result and of `untrusted`. It names no
//! other member, because each word of `tools/list` can go to a model.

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
    UNTRUSTED,
];

pub(super) const CHECK: &[Field] = &[array("findings"), REVISION, UNTRUSTED];

pub(super) const CONVERT: &[Field] = &[text("text"), text("mime_type"), text("base64"), UNTRUSTED];

pub(super) fn json(fields: &[Field]) -> String {
    let properties: Vec<String> = fields
        .iter()
        .map(|field| format!(r#""{}":{{"type":"{}"}}"#, field.name, field.kind))
        .collect();
    format!(
        r#"{{"type":"object","properties":{{{}}}}}"#,
        properties.join(",")
    )
}
