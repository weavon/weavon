//! The predefined schemas of PDF/A-2 and the types of their values (ISO
//! 19005-2, 6.6.2.3, and the XMP specification of September 2005).

use crate::map::CosMap;

use super::value::{Item, Value};
use crate::pdfx::xml::QName;
use crate::syntax::is_one_of;
use crate::tables;

fn lines(table: &'static str) -> impl Iterator<Item = [&'static str; 3]> {
    table.lines().filter_map(|line| {
        let (key, rest) = line.split_once(' ')?;
        let (namespace, names) = rest.split_once(' ')?;
        Some([key, namespace, names])
    })
}

/// The type of `name` in a list of names. The type is empty for a name with
/// no type.
fn type_in(names: &'static str, name: &str) -> Option<&'static str> {
    let mut code = "";
    names.split(' ').find_map(|entry| {
        let entry = entry.split_once('=').map_or(entry, |(next, entry)| {
            code = next;
            entry
        });
        (entry == name).then_some(code)
    })
}

pub(super) fn is_usual_binding(prefix: &str, namespace: &str) -> bool {
    lines(tables::get(tables::XMP_SCHEMAS)).any(|schema| schema[..2] == [prefix, namespace])
}

/// The prefix that ISO 19005-2, 6.6.2.3.3 and 6.6.4 require.
pub(super) fn required_prefix(namespace: &str) -> Option<&'static str> {
    let own = "http://www.aiim.org/pdfa/ns/";
    let mut schemas =
        lines(tables::get(tables::XMP_SCHEMAS)).filter(|_| namespace.starts_with(own));
    schemas
        .find(|schema| schema[1] == namespace)
        .map(|schema| schema[0])
}

/// The predefined type of a name, or `None` for a name in no schema. The type is
/// empty for a name that is no property, such as `rdf:Seq`.
pub(super) fn type_of(name: &QName) -> Option<&'static str> {
    let schema =
        lines(tables::get(tables::XMP_SCHEMAS)).find(|schema| schema[1] == &*name.namespace)?;
    type_in(schema[2], &name.local)
}

/// A structure, or an extension schema with its properties as the fields.
pub(super) struct Structure {
    pub(super) namespace: String,
    /// Each field with its type. A structure with no field is text.
    pub(super) fields: CosMap<String, String>,
    /// The value types that an extension schema defines.
    pub(super) types: Structures,
}

pub(super) type Structures = CosMap<String, Structure>;

/// Returns the type of `text`, such as `bag Text` or `closed Choice of
/// Integer`. A type of `own` is `*` and its name.
pub(super) fn parse(text: &str, own: &Structures) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    if lower == "lang alt" {
        return Some("L".to_owned());
    }
    for (word, array) in [("bag ", "B"), ("seq ", "S"), ("alt ", "A")] {
        if lower.starts_with(word) {
            let item = parse(text.get(word.len()..)?, own)?;
            let is_array = item.starts_with(['B', 'S', 'A', 'L']);
            return (!is_array).then(|| [array, &item].concat());
        }
    }
    let mut choice = ["open choice", "closed choice", "choice"].into_iter();
    let choice = choice.find_map(|word| lower.strip_prefix(word));
    let name = match choice {
        Some("") => "text",
        Some(rest) => rest.strip_prefix(" of ").unwrap_or(&lower),
        None => &lower,
    };
    let known = type_in(tables::get(tables::XMP_VALUE_TYPES), name).map(str::to_owned);
    known.or_else(|| own.contains_key(text).then(|| ["*", text].concat()))
}

pub(super) fn fits(value: &Value, code: &str, own: &Structures) -> bool {
    let (kind, rest) = code.split_at_checked(1).unwrap_or(("!", ""));
    match value {
        Value::Array(array, items) if kind == "L" => {
            let is_text = |item: &Item| matches!(item.value, Value::Text(_));
            *array == b'A'
                && items.iter().all(is_text)
                && (items.is_empty() || items.iter().any(|item| item.has_language))
        }
        Value::Array(array, items) => {
            kind.as_bytes() == [*array] && items.iter().all(|item| fits(&item.value, rest, own))
        }
        Value::Structure(fields) if kind == "*" => own.get(rest).is_some_and(|structure| {
            !structure.fields.is_empty()
                && fields.iter().all(|(name, value)| {
                    let code = structure.fields.get(&name.local);
                    *name.namespace == structure.namespace
                        && code.is_some_and(|code| fits(value, code, own))
                })
        }),
        Value::Structure(fields) => {
            let structure = lines(tables::get(tables::XMP_STRUCTURES)).find(|line| line[0] == kind);
            structure.is_some_and(|[_, namespace, names]| {
                fields.iter().all(|(name, value)| {
                    *name.namespace == *namespace
                        && type_in(names, &name.local).is_some_and(|code| fits(value, code, own))
                })
            })
        }
        Value::Text(_) if kind == "*" => own
            .get(rest)
            .is_some_and(|structure| structure.fields.is_empty()),
        Value::Text(text) => match kind {
            "t" | "o" => true,
            "i" => is_integer(text),
            "r" => is_real(text),
            "b" => is_one_of(text.as_bytes(), "True False"),
            "d" => text.is_empty() || is_date(text),
            "m" => is_mime_type(text),
            "x" => is_path(text),
            "g" => is_coordinate(text),
            "l" => is_one_of(text.as_bytes(), "A B U"),
            _ => false,
        },
    }
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_integer(text: &str) -> bool {
    is_digits(text.strip_prefix(['+', '-']).unwrap_or(text))
}

fn is_real(text: &str) -> bool {
    let text = text.strip_prefix(['+', '-']).unwrap_or(text);
    match text.split_once('.') {
        Some((whole, "")) => is_digits(whole),
        Some((whole, part)) => is_digits(part) && (whole.is_empty() || is_digits(whole)),
        None => is_digits(text),
    }
}

/// Returns `true` for a date of XMP (ISO 16684-1, 8.2.1.2), such as
/// `2026-05-01T10:30:00+02:00`. The time and the zone can also be an hour with no
/// minutes, because veraPDF accepts them.
fn is_date(text: &str) -> bool {
    let digit = |c: char| if c.is_ascii_digit() { '0' } else { c };
    let shape: String = text.chars().map(digit).collect();
    let Some((day, time)) = shape.split_once('T') else {
        return is_one_of(shape.as_bytes(), "0000 0000-00 0000-00-00");
    };
    let (time, zone) = time.split_at(time.find(['Z', '+', '-']).unwrap_or(time.len()));
    let is_time = match time.split_once('.') {
        Some((time, fraction)) => time == "00:00:00" && is_digits(fraction),
        None => is_one_of(time.as_bytes(), "00 00:00 00:00:00"),
    };
    day == "0000-00-00"
        && is_time
        && (zone.is_empty()
            || is_one_of(
                zone.as_bytes(),
                cold!("Z +00:00 -00:00 +0000 -0000 +00 -00"),
            ))
}

fn is_mime_type(text: &str) -> bool {
    let is_part = |part: &str| {
        let is_token = |byte: u8| byte.is_ascii_alphanumeric() || b".+-".contains(&byte);
        !part.is_empty() && part.bytes().all(is_token)
    };
    text.split_once('/')
        .is_some_and(|(kind, subtype)| is_part(kind) && is_part(subtype))
}

/// Returns `true` for an XPath 1.0 path of simple steps, such as `/a:b//@c`. A path
/// with a predicate, a function or an axis name fails the check.
fn is_path(text: &str) -> bool {
    let is_name = |name: &str| {
        let is_first = |byte: &u8| byte.is_ascii_alphabetic() || *byte == b'_';
        let is_other = |byte: u8| byte.is_ascii_alphanumeric() || b"_-.".contains(&byte);
        name.as_bytes().first().is_some_and(is_first) && name.bytes().all(is_other)
    };
    let is_step = |step: &str| {
        let name = step.strip_prefix('@').unwrap_or(step);
        matches!(step, "." | "..") || name == "*" || name.split(':').all(is_name)
    };
    let steps = text.strip_prefix('/').unwrap_or(text);
    let steps = steps.strip_prefix('/').unwrap_or(steps);
    let mut parts = steps.split("//");
    text == "/" || parts.all(|part| part.split('/').all(is_step))
}

/// Returns `true` for a latitude or a longitude, such as `12,30.5N`.
fn is_coordinate(text: &str) -> bool {
    let Some(number) = text.strip_suffix(['N', 'S', 'E', 'W']) else {
        return false;
    };
    let mut parts = number.split(',');
    let degrees = parts.next().unwrap_or_default();
    let (minutes, seconds) = (parts.next().unwrap_or_default(), parts.next());
    let is_rest = match seconds {
        Some(seconds) => is_digits(minutes) && is_digits(seconds),
        None => minutes
            .split_once('.')
            .is_some_and(|(whole, part)| is_digits(whole) && is_digits(part)),
    };
    is_digits(degrees) && is_rest && parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_type_gives_a_type_of_the_table() {
        let structure = Structure {
            namespace: String::new(),
            fields: CosMap::new(),
            types: Structures::new(),
        };
        let own = Structures::from_iter([("My".to_owned(), structure)]);
        for (text, expected) in [
            ("Text", Some("t")),
            ("bag Integer", Some("Bi")),
            ("Lang Alt", Some("L")),
            ("closed Choice of Integer", Some("i")),
            ("seq open Choice", Some("St")),
            ("My", Some("*My")),
            ("alt My", Some("A*My")),
            ("my", None),
            ("bag of Text", None),
            ("bag bag Text", None),
            ("bag Lang Alt", None),
            ("Text ", None),
            ("Any", None),
            ("", None),
        ] {
            assert_eq!(parse(text, &own).as_deref(), expected, "{text}");
        }
    }

    /// The expected results are those of veraPDF 1.30.4.
    #[test]
    fn a_path_has_a_name_in_each_step() {
        for path in [
            "a", "/", "/a/b", "a//b", "//a", "a:b/@c", "@*", "a/*", "..", "../a", "./a", "a.b",
        ] {
            assert!(is_path(path), "{path}");
        }
        for path in [
            "", "a::b", "a:", ":a", "1a", "a/", "//", "///a", "a/@", "a b",
        ] {
            assert!(!is_path(path), "{path}");
        }
    }
}
