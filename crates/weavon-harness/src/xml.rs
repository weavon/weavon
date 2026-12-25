//! A strict reader of the small XML files of an EPUB book. It gives each
//! element with its namespace, so a comment, a CDATA section or a lookalike
//! name never counts as an element.

/// The name that XML reserves for its declaration and for one prefix.
const RESERVED: &str = "xml";

pub(crate) struct Element<'a> {
    /// Empty for an element in no namespace.
    pub(crate) namespace: &'a str,
    pub(crate) name: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
    /// The content as a slice of the document, when it is only character
    /// data with no reference.
    pub(crate) text: Option<&'a str>,
}

impl<'a> Element<'a> {
    /// Returns the value of the attribute with no prefix and this name, as a
    /// slice of the document.
    pub(crate) fn attribute(&self, name: &str) -> Option<&'a str> {
        let (_, value) = self.attributes.iter().find(|(key, _)| *key == name)?;
        Some(value)
    }
}

struct Open<'a> {
    qualified: &'a str,
    /// The index of the element in the result.
    element: usize,
    content_start: usize,
    outer_bindings: usize,
}

/// Returns the elements of `document` in document order, or `None` when it
/// is not well-formed, has a prefix with no namespace, or has a document
/// type declaration.
pub(crate) fn elements(document: &str) -> Option<Vec<Element<'_>>> {
    if !document.chars().all(is_char) {
        return None;
    }
    let mut elements: Vec<Element<'_>> = Vec::new();
    let mut open: Vec<Open<'_>> = Vec::new();
    let mut bindings = vec![("", ""), (RESERVED, "http://www.w3.org/XML/1998/namespace")];
    let mut rest = document;
    while !rest.is_empty() {
        let at = document.len() - rest.len();
        if let Some(markup) = rest.strip_prefix("<!--") {
            let (_, after) = markup.split_once("--")?;
            rest = after.strip_prefix('>')?;
        } else if let Some(markup) = rest.strip_prefix("<![CDATA[") {
            open.last()?;
            (_, rest) = markup.split_once("]]>")?;
        } else if let Some(markup) = rest.strip_prefix("<?") {
            let (instruction, after) = markup.split_once("?>")?;
            let target = instruction.split(is_space).next()?;
            if !is_name(target) || (target.eq_ignore_ascii_case(RESERVED) && at > 0) {
                return None;
            }
            rest = after;
        } else if let Some(markup) = rest.strip_prefix("</") {
            let (name, after) = markup.split_once('>')?;
            let closed = open.pop()?;
            if name.trim_end_matches(is_space) != closed.qualified {
                return None;
            }
            let content = &document[closed.content_start..at];
            elements[closed.element].text = (!content.contains(['<', '&'])).then_some(content);
            bindings.truncate(closed.outer_bindings);
            rest = after;
        } else if let Some(markup) = rest.strip_prefix('<') {
            if open.is_empty() && !elements.is_empty() {
                return None;
            }
            let tag = start_tag(markup)?;
            rest = tag.after;
            let outer_bindings = bindings.len();
            for &(key, value) in &tag.attributes {
                match split_name(key)? {
                    ("", "xmlns") => bindings.push(("", value)),
                    ("xmlns", _) if value.is_empty() => return None,
                    ("xmlns", prefix) => bindings.push((prefix, value)),
                    _ => {}
                }
            }
            let namespace = |prefix: &str| {
                let bound = bindings.iter().rev().find(|(bound, _)| *bound == prefix);
                bound.map(|&(_, namespace)| namespace)
            };
            for (key, _) in &tag.attributes {
                let (prefix, _) = split_name(key)?;
                if prefix != "xmlns" {
                    namespace(prefix)?;
                }
            }
            let (prefix, name) = split_name(tag.qualified)?;
            elements.push(Element {
                namespace: namespace(prefix)?,
                name,
                attributes: tag.attributes,
                text: None,
            });
            if tag.is_empty {
                bindings.truncate(outer_bindings);
            } else {
                open.push(Open {
                    qualified: tag.qualified,
                    element: elements.len() - 1,
                    content_start: document.len() - rest.len(),
                    outer_bindings,
                });
            }
        } else {
            let (text, after) = rest.split_at(rest.find('<').unwrap_or(rest.len()));
            let is_valid = if open.is_empty() {
                text.chars().all(is_space)
            } else {
                has_valid_references(text) && !text.contains("]]>")
            };
            if !is_valid {
                return None;
            }
            rest = after;
        }
    }
    (open.is_empty() && !elements.is_empty()).then_some(elements)
}

struct StartTag<'a> {
    qualified: &'a str,
    attributes: Vec<(&'a str, &'a str)>,
    is_empty: bool,
    after: &'a str,
}

/// Reads a start tag from `markup`, which follows its `<`. The caller checks
/// the names.
fn start_tag(markup: &str) -> Option<StartTag<'_>> {
    let name_end = markup.find(|c| is_space(c) || matches!(c, '/' | '>'))?;
    let (qualified, mut rest) = markup.split_at(name_end);
    let mut attributes: Vec<(&str, &str)> = Vec::new();
    loop {
        let trimmed = rest.trim_start_matches(is_space);
        let is_empty = trimmed.starts_with('/');
        if let Some(after) = trimmed.strip_prefix(if is_empty { "/>" } else { ">" }) {
            return Some(StartTag {
                qualified,
                attributes,
                is_empty,
                after,
            });
        }
        let (key, value) = trimmed.split_once('=')?;
        let key = key.trim_end_matches(is_space);
        let value = value.trim_start_matches(is_space);
        let quote = value.chars().next().filter(|c| matches!(c, '"' | '\''))?;
        let (value, after) = value[1..].split_once(quote)?;
        let is_new = attributes.iter().all(|(seen, _)| *seen != key);
        let has_space = trimmed.len() < rest.len();
        if !is_new || !has_space || value.contains('<') || !has_valid_references(value) {
            return None;
        }
        attributes.push((key, value));
        rest = after;
    }
}

/// Splits a qualified name into its prefix, which can be empty, and its
/// local name.
fn split_name(qualified: &str) -> Option<(&str, &str)> {
    match qualified.split_once(':') {
        None => is_name(qualified).then_some(("", qualified)),
        Some((prefix, local)) => (is_name(prefix) && is_name(local)).then_some((prefix, local)),
    }
}

/// Returns whether `text` is a name with no colon.
fn is_name(text: &str) -> bool {
    text.starts_with(|c: char| c.is_alphabetic() || c == '_')
        && text
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

fn is_space(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\r' | '\n')
}

fn is_char(c: char) -> bool {
    is_space(c) || matches!(c, ' '..='\u{FFFD}' | '\u{10000}'..)
}

/// Returns whether each `&` starts a character reference or one of the five
/// entities that need no declaration.
fn has_valid_references(text: &str) -> bool {
    text.split('&').skip(1).all(|rest| {
        let Some((reference, _)) = rest.split_once(';') else {
            return false;
        };
        let Some(number) = reference.strip_prefix('#') else {
            return matches!(reference, "amp" | "lt" | "gt" | "quot" | "apos");
        };
        let (digits, radix) = match number.strip_prefix('x') {
            Some(digits) => (digits, 16),
            None => (number, 10),
        };
        !digits.starts_with('+')
            && u32::from_str_radix(digits, radix)
                .ok()
                .and_then(char::from_u32)
                .is_some_and(is_char)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_element_has_its_namespace_its_attributes_and_its_plain_text() {
        let document = "<?xml version=\"1.0\"?>\n<!-- <p:c/> -->\n<a xmlns='u:a' xmlns:p=\"u:p\" xml:lang=\"en\">\
             <p:b x = '1>2' p:y=\"3\">t]]</p:b ><b xmlns=\"\">&#x41;&amp;</b><c><![CDATA[<d>]]></c>\
             <c>x<?p?></c><c xmlns:p=\"u:q\"><p:e/></c><p:e></p:e></a>\n";
        let found: Vec<_> = elements(document)
            .unwrap()
            .into_iter()
            .map(|element| (element.namespace, element.name, element.text))
            .collect();
        assert_eq!(
            found,
            [
                ("u:a", "a", None),
                ("u:p", "b", Some("t]]")),
                ("", "b", None),
                ("u:a", "c", None),
                ("u:a", "c", None),
                ("u:a", "c", None),
                ("u:q", "e", None),
                ("u:p", "e", Some("")),
            ]
        );
        let b = &elements(document).unwrap()[1];
        assert_eq!(b.attribute("x"), Some("1>2"));
        assert_eq!(b.attribute("y"), None);
    }

    #[test]
    fn a_document_that_is_not_well_formed_has_no_elements() {
        for document in [
            "",
            "text",
            "<a>",
            "<a",
            "</a>",
            "<a></b>",
            "<a></ a>",
            "< a/>",
            "<a/><b/>",
            "<a/>text",
            "<a/><![CDATA[x]]>",
            "<!DOCTYPE a><a/>",
            " <?xml version=\"1.0\"?><a/>",
            "<a><?1?></a>",
            "<a><!-- x -- y --></a>",
            "<a><!--></a>",
            "<a><![CDATA[x]></a>",
            "<a>]]></a>",
            "<a>&</a>",
            "<a>&nbsp;</a>",
            "<a>&#0;</a>",
            "<a>&#+65;</a>",
            "<a>\u{1}</a>",
            "<a x/>",
            "<a x=1/>",
            "<a x=\"1/>",
            "<a x=\"<\"/>",
            "<a x=\"&\"/>",
            "<a x=\"1\"y=\"2\"/>",
            "<a x=\"1\" x=\"2\"/>",
            "<a / >",
            "<1/>",
            "<:a/>",
            "<p:a/>",
            "<a p:x=\"1\"/>",
            "<a xmlns:p=\"\"/>",
            "<a><b xmlns:p=\"u\"/><p:c/></a>",
        ] {
            assert!(elements(document).is_none(), "{document}");
        }
    }
}
