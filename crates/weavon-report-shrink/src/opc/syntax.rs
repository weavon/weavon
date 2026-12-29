use super::*;
use weavon_opc_kernel::xml_ns::{Attribute, Element, Node, XMLNS};

const TYPES: &str = schema!("package/2006/content-types");
const RELS: &str = schema!("package/2006/relationships");

pub(crate) fn formula_text(doc: &XmlDoc<'_>, node: &Node<'_>, value: &str) -> bool {
    let Some(parent) = node.parent.and_then(|id| doc.node(id)) else {
        return false;
    };
    parent.content_span() == node.span
        && parent
            .element()
            .is_some_and(|e| e.is(X, "f") || e.is(X, "formula"))
        && value == formula(value)
}

pub(crate) fn attribute(format: Format, e: &Element<'_>, a: &Attribute<'_>) -> bool {
    let ns = e.expanded.namespace.as_ref();
    let tag = e.name.local;
    let name = a.name.local;
    let value = a.value.as_ref();
    match a.expanded.namespace.as_ref() {
        XMLNS => matches!(
            (name, value),
            ("w", W) | ("a", A) | ("p", P) | ("m", M) | ("r", REL) | ("xmlns", X | TYPES | RELS)
        ),
        W if ns == W => matches!(
            (tag, name, value),
            ("sym", "font", "Symbol")
                | ("sym", "char", "0041")
                | ("highlight", "val", "yellow")
                | ("fldSimple", "instr", "REF w")
                | ("style", "type", "paragraph")
                | (
                    "pStyle" | "rStyle" | "tblStyle" | "name" | "basedOn" | "next",
                    "val",
                    "w0"
                )
                | ("jc", "val", "center")
                | ("gridSpan" | "vMerge" | "ilvl" | "numId" | "sz", "val", "1")
        ),
        "" => match (ns, tag, name, value) {
            (X, "c", "t", "s" | "inlineStr" | "b" | "e" | "str")
            | (X, "mergeCell", "ref", "A1:B1")
            | (X, "pageSetup", "fitToWidth" | "fitToHeight", "1")
            | (A, "buAutoNum", "type", "arabicPeriod")
            | (
                TYPES,
                "Default",
                "ContentType",
                "application/xml" | "application/vnd.openxmlformats-package.relationships+xml",
            )
            | (RELS, "Relationship", "Id", "r1") => true,
            (TYPES, "Default", "Extension", ext) => matches!(ext.as_bytes(), b"rels" | b"xml"),
            (TYPES, "Override", "PartName", _) => value
                .strip_prefix('/')
                .is_some_and(|path| part(format, path, false)),
            (TYPES, "Override", "ContentType", _) => value
                .strip_prefix("application/vnd.openxmlformats-officedocument.")
                .and_then(|s| s.strip_suffix("+xml"))
                .is_some_and(|ty| {
                    main_part(format).is_ok_and(|main| main.2 == ty)
                        || roles(format).iter().any(|r| r.spec().2 == ty)
                }),
            (RELS, "Relationship", "Type", _) => value
                .strip_prefix(REL)
                .and_then(|s| s.strip_prefix('/'))
                .is_some_and(|ty| {
                    ty == "officeDocument"
                        || !ty.is_empty() && roles(format).iter().any(|r| r.spec().3 == ty)
                }),
            (RELS, "Relationship", "Target", _) => part(format, value, true),
            _ => false,
        },
        _ => false,
    }
}

fn part(format: Format, value: &str, target: bool) -> bool {
    if main_part(format).is_ok_and(|main| value == main.0) {
        return true;
    }
    roles(format).iter().any(|role| {
        let base = role.spec().0;
        let (base, value) = if target {
            let Some((_, relative)) = base.split_once('/') else {
                return false;
            };
            let value = if *role == Layout {
                let Some(rest) = value.strip_prefix("../") else {
                    return false;
                };
                rest
            } else {
                value
            };
            (relative, value)
        } else {
            (base, value)
        };
        if base.ends_with(".xml") {
            return base == value;
        }
        value
            .strip_prefix(base)
            .and_then(|tail| tail.strip_suffix(".xml"))
            .is_some_and(|n| {
                !n.starts_with('0') && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())
            })
    })
}
