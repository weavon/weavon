use weavon_archive::xml::{
    XmlBudget, XmlElement, XmlError, XmlLimits, XmlNode, XmlOptions, XmlParseError,
};
use weavon_core::shared::xml_scan::{Kind, Scanner};

use crate::error::{MAX_DEPTH, Problem, SourceError, fail};
use crate::symbols;

pub(crate) type Element = XmlElement;

const DEFAULT_MATH_NS: &[(&str, &str)] = &[
    (
        "m",
        "http://schemas.openxmlformats.org/officeDocument/2006/math",
    ),
    (
        "w",
        "http://schemas.openxmlformats.org/wordprocessingml/2006/main",
    ),
    ("mml", "http://www.w3.org/1998/Math/MathML"),
    (
        "r",
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    ),
    ("o", "urn:schemas-microsoft-com:office:office"),
    (
        "mc",
        "http://schemas.openxmlformats.org/markup-compatibility/2006",
    ),
];

pub(crate) trait XmlExt {
    fn tag(&self) -> &str;
    fn attribute(&self, name: &str) -> Option<&str>;
    fn property_value(&self) -> Option<&str>;
    fn has_text(&self) -> bool;
}

impl XmlExt for Element {
    fn tag(&self) -> &str {
        self.name.local.as_str()
    }

    fn attribute(&self, name: &str) -> Option<&str> {
        match name.split_once(':') {
            Some((prefix, local)) => self
                .attrs
                .iter()
                .find(|(q, _)| q.prefix.as_deref() == Some(prefix) && q.local == local)
                .map(|(_, value)| value.as_str()),
            None => self
                .attrs
                .iter()
                .find(|(q, _)| q.prefix.is_none() && q.local == name)
                .map(|(_, value)| value.as_str()),
        }
    }

    fn property_value(&self) -> Option<&str> {
        self.attr_local("val")
    }

    fn has_text(&self) -> bool {
        self.children
            .iter()
            .any(|part| matches!(part, XmlNode::Text(text) if !text.trim().is_empty()))
    }
}

pub(crate) fn xml_char(ch: char) -> bool {
    weavon_base::xml::is_char(ch)
}

fn reject_doctype(source: &str) -> Result<(), SourceError> {
    let mut scanner = Scanner::new(source.as_bytes());
    loop {
        match scanner.read() {
            Ok(tok) => match tok.kind {
                Kind::Doctype => return fail(0, Problem::Doctype),
                Kind::Text if source.get(tok.body).is_some_and(|t| t.contains("]]>")) => {
                    return fail(0, Problem::Expected("valid XML"));
                }
                Kind::Eof => return Ok(()),
                _ => {}
            },
            Err(_) => return Ok(()),
        }
    }
}

fn byte_offset(source: &str, char_offset: usize) -> usize {
    source
        .char_indices()
        .nth(char_offset)
        .map_or(source.len(), |(byte, _)| byte)
}

fn map_xml_error(source: &str, err: XmlParseError) -> SourceError {
    let (offset, problem) = match err {
        XmlParseError::Xml(XmlError::Depth(_)) => (0, Problem::TooDeep),
        XmlParseError::Xml(XmlError::UnknownEntity { start, name, .. }) => (
            byte_offset(source, start.offset),
            Problem::UnknownEntity(name.chars().take(32).collect()),
        ),
        XmlParseError::Xml(XmlError::Syntax { start, detail, .. }) => {
            let off = byte_offset(source, start.offset);
            let problem =
                if detail.starts_with("unclosed element") || detail.starts_with("missing root") {
                    Problem::UnexpectedEnd
                } else if detail.starts_with("Unexpected close tag") {
                    Problem::MismatchedTag {
                        open: String::new(),
                        close: String::new(),
                    }
                } else {
                    Problem::Expected("valid XML")
                };
            (off, problem)
        }
        _ => (0, Problem::Expected("valid XML")),
    };
    SourceError { offset, problem }
}

pub(crate) fn parse_with<T>(
    source: &str,
    visit: impl FnOnce(&Element) -> Result<T, SourceError>,
) -> Result<T, SourceError> {
    reject_doctype(source)?;
    let limits = XmlLimits {
        max_depth: MAX_DEPTH,
        ..XmlLimits::default()
    };
    let options = XmlOptions {
        html_entities: false,
        extra_entities: Some(symbols::entity_str),
    };
    let doc = XmlBudget::new(limits)
        .parse_with_namespaces(source, options, DEFAULT_MATH_NS)
        .map_err(|err| map_xml_error(source, err))?;
    visit(&doc.root)
}
