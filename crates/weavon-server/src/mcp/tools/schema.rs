//! The output schemas of the listed tools. One table of fields for each
//! tool gives its `outputSchema`.

pub(super) struct Field {
    name: &'static str,
    shape: Shape,
}

enum Shape {
    Text,
    Integer,
    Boolean,
    Texts,
    /// An object. With no fields, the schema gives only its type.
    Object(&'static [Field]),
    /// An array of objects.
    List(&'static [Field]),
}

/// The root object of a tool.
pub(super) struct Output {
    /// The fields that a result always has. A tool with more than one form
    /// gives one of them.
    forms: &'static [&'static [Field]],
    optional: &'static [Field],
}

const fn text(name: &'static str) -> Field {
    field(name, Shape::Text)
}

const fn integer(name: &'static str) -> Field {
    field(name, Shape::Integer)
}

const fn boolean(name: &'static str) -> Field {
    field(name, Shape::Boolean)
}

const fn list(name: &'static str, items: &'static [Field]) -> Field {
    field(name, Shape::List(items))
}

const fn field(name: &'static str, shape: Shape) -> Field {
    Field { name, shape }
}

const ROOT: &[Field] = &[text("schema"), text("schema_version"), boolean("untrusted")];
/// A failed call gives this form. A client can check a failure against the
/// schema too, so each schema permits the form.
const FAILURE: &[Field] = &[list("diagnostics", &[])];
const REVISION: Field = field(
    "revision",
    Shape::Object(&[text("source"), text("source_sha256"), text("analysis_id")]),
);
const LOCATION: Field = field("location", Shape::Object(&[]));

pub(super) const FIND: Output = Output {
    forms: &[&[
        list(
            "matches",
            &[text("path"), integer("line"), text("text"), text("address")],
        ),
        boolean("truncated"),
    ]],
    optional: &[field("skipped", Shape::Texts), REVISION],
};

pub(super) const INSPECT: Output = Output {
    forms: &[&[
        text("format"),
        integer("blocks"),
        field("metadata", Shape::Texts),
        list(
            "outline",
            &[
                integer("level"),
                text("id"),
                text("text"),
                text("address"),
                text("section"),
                LOCATION,
            ],
        ),
        list("parts", &[text("kind"), text("address"), LOCATION]),
        REVISION,
    ]],
    optional: &[],
};

pub(super) const READ: Output = Output {
    forms: &[&[
        text("text"),
        integer("tokens"),
        boolean("truncated"),
        REVISION,
    ]],
    optional: &[
        text("address"),
        list("warnings", &[text("code"), text("message")]),
    ],
};

pub(super) const EDIT: Output = Output {
    forms: &[&[
        text("old_sha256"),
        text("new_sha256"),
        text("output_path"),
        boolean("in_place"),
        boolean("dry_run"),
        list("changes", &[integer("line"), text("address")]),
    ]],
    optional: &[text("undo_path")],
};

pub(super) const CHECK: Output = Output {
    forms: &[&[
        list(
            "findings",
            &[
                text("code"),
                text("severity"),
                text("message"),
                text("help"),
                text("address"),
                LOCATION,
                field("fix", Shape::Object(&[])),
                field("revision", Shape::Object(&[])),
                boolean("untrusted"),
            ],
        ),
        REVISION,
    ]],
    optional: &[],
};

pub(super) const CONVERT: Output = Output {
    forms: &[&[text("text")], &[text("mime_type"), text("base64")]],
    optional: &[],
};

impl Output {
    pub(super) fn push_json(&self, out: &mut String) {
        let forms = || self.forms.iter().copied().chain([FAILURE]);
        out.push_str(r#"{"type":"object","properties":{"#);
        push_fields(
            out,
            ROOT.iter().chain(forms().flatten()).chain(self.optional),
        );
        out.push_str(r#"},"required":["schema","schema_version"],"anyOf":["#);
        for (index, form) in forms().enumerate() {
            out.push_str(if index == 0 { "" } else { "," });
            let names: Vec<&str> = form.iter().map(|field| field.name).collect();
            out.push_str(r#"{"required":[""#);
            out.push_str(&names.join(r#"",""#));
            out.push_str(r#""]}"#);
        }
        out.push_str("]}");
    }
}

fn push_fields<'f>(out: &mut String, fields: impl Iterator<Item = &'f Field>) {
    for (index, field) in fields.enumerate() {
        out.push_str(if index == 0 { "\"" } else { ",\"" });
        out.push_str(field.name);
        out.push_str("\":");
        field.shape.push_json(out);
    }
}

impl Shape {
    fn push_json(&self, out: &mut String) {
        match self {
            Shape::Text => out.push_str(r#"{"type":"string"}"#),
            Shape::Integer => out.push_str(r#"{"type":"integer"}"#),
            Shape::Boolean => out.push_str(r#"{"type":"boolean"}"#),
            Shape::Texts => out.push_str(r#"{"type":"array","items":{"type":"string"}}"#),
            Shape::Object([]) => out.push_str(r#"{"type":"object"}"#),
            Shape::Object(fields) => {
                out.push_str(r#"{"type":"object","properties":{"#);
                push_fields(out, fields.iter());
                out.push_str("}}");
            }
            Shape::List(fields) => {
                out.push_str(r#"{"type":"array","items":"#);
                Shape::Object(fields).push_json(out);
                out.push('}');
            }
        }
    }
}
