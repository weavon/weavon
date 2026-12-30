use super::*;
use crate::xml::XMLNS_NS;

pub(crate) fn is_formula_parent(ns: &str, local: &str) -> bool {
    ns == X && matches!(local, "f" | "formula")
}

const W_ATTRS: &str = concat!(
    "sym|font|Symbol\n",
    "sym|char|0041\n",
    "highlight|val|yellow\n",
    "fldSimple|instr|REF w\n",
    "style|type|paragraph\n",
    "pStyle|val|w0\n",
    "rStyle|val|w0\n",
    "tblStyle|val|w0\n",
    "name|val|w0\n",
    "basedOn|val|w0\n",
    "next|val|w0\n",
    "jc|val|center\n",
    "gridSpan|val|1\n",
    "vMerge|val|1\n",
    "ilvl|val|1\n",
    "numId|val|1\n",
    "sz|val|1",
);

fn in_triples(table: &str, a: &str, b: &str, c: &str) -> bool {
    for row in table.split('\n') {
        let mut it = row.split('|');
        if it.next() == Some(a) && it.next() == Some(b) && it.next() == Some(c) {
            return true;
        }
    }
    false
}

#[inline(never)]
pub(crate) fn attribute(
    format: Format,
    ns: &str,
    tag: &str,
    attr_ns: &str,
    name: &str,
    value: &str,
) -> bool {
    match attr_ns {
        XMLNS_NS => matches!(
            (name, value),
            ("w", W) | ("a", A) | ("p", P) | ("m", M) | ("r", REL) | ("xmlns", X | CT_NS | RELS_NS)
        ),
        W if ns == W => in_triples(W_ATTRS, tag, name, value),
        "" => match (ns, tag, name) {
            (X, "c", "t") => matches!(value, "s" | "inlineStr" | "b" | "e" | "str"),
            (X, "mergeCell", "ref") => value == "A1:B1",
            (X, "pageSetup", "fitToWidth" | "fitToHeight") => value == "1",
            (A, "buAutoNum", "type") => value == "arabicPeriod",
            (CT_NS, "Default", "ContentType") => matches!(value, "application/xml" | REL_TYPE),
            (CT_NS, "Default", "Extension") => matches!(value.as_bytes(), b"rels" | b"xml"),
            (RELS_NS, "Relationship", "Id") => value == "r1",
            (CT_NS, "Override", "PartName") => value
                .strip_prefix('/')
                .is_some_and(|path| part(format, path, false)),
            (CT_NS, "Override", "ContentType") => value
                .strip_prefix("application/vnd.openxmlformats-officedocument.")
                .and_then(|s| s.strip_suffix("+xml"))
                .is_some_and(|ty| {
                    main_part(format).is_ok_and(|main| main.2 == ty)
                        || roles(format).iter().any(|r| r.spec().2 == ty)
                }),
            (RELS_NS, "Relationship", "Type") => value
                .strip_prefix(REL)
                .and_then(|s| s.strip_prefix('/'))
                .is_some_and(|ty| {
                    ty == "officeDocument"
                        || !ty.is_empty() && roles(format).iter().any(|r| r.spec().3 == ty)
                }),
            (RELS_NS, "Relationship", "Target") => part(format, value, true),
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
