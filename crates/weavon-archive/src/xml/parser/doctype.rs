//! The DOCTYPE declaration and its internal subset of entity declarations.

use std::ops::Range;
use weavon_ast::slicing::SliceExt as _;
use weavon_core::shared::text_from;

use weavon_ast::Text;
use weavon_core::shared::xml_scan;

use super::{Parsed, Parser};
use crate::xml::{ENTITY_BYTES, ExternalEntities, XmlError};

impl<'a, 'pi> Parser<'a, 'pi> {
    /// Parses internal DTD subset `[ ... ]` for `<!ENTITY name "value">`
    /// declarations while ignoring external `PUBLIC`/`SYSTEM` identifiers.
    pub(super) fn parse_doctype(&mut self, raw: &str, span: Range<usize>) -> Parsed<()> {
        // Locate internal subset `[ ... ]` outside quotes.
        let bytes = raw.as_bytes();
        let mut i = 0usize;
        let mut subset_start = None;
        while i < bytes.len() {
            match bytes[i] {
                b'"' | b'\'' => {
                    let q = bytes[i];
                    i += 1;
                    while i < bytes.len() && bytes[i] != q {
                        i += 1;
                    }
                    i += 1;
                }
                b'[' => {
                    subset_start = Some(i + 1);
                    break;
                }
                _ => i += 1,
            }
        }
        let external_id = raw.at(..subset_start.unwrap_or(raw.len()));
        self.partial_dtd = external_id
            .split_ascii_whitespace()
            .any(|word| matches!(word, "SYSTEM" | "PUBLIC"));
        let Some(start) = subset_start else {
            return Ok(());
        };
        // Find matching closing `]` scanning from the end.
        let Some(rel_end) = raw.at(start..).rfind(']') else {
            return Err(self.fault(&span, "unclosed DOCTYPE internal subset"));
        };
        let subset = raw.at(start..start + rel_end);
        let mut cur = subset;
        loop {
            let at = cur.find('<').unwrap_or(cur.len());
            let between = cur.at(..at);
            self.check_parameter_references(between, &span)?;
            self.partial_dtd |= between.contains('%') && between.contains(';');
            if at == cur.len() {
                break;
            }
            cur = cur.at(at..);
            let Some(length) = xml_scan::dtd_markup_len(cur.as_bytes()) else {
                return Err(self.fault(&span, "unclosed markup in DTD"));
            };
            let (markup, next) = cur.split_at(length);
            cur = next;
            let Some(rest) = markup.strip_prefix("<!ENTITY").filter(|rest| {
                rest.as_bytes()
                    .first()
                    .is_some_and(|&b| xml_scan::is_space(b))
            }) else {
                continue;
            };
            let rest = rest.trim_start();
            if let Some(parameter) = rest.strip_prefix('%') {
                if self.external_entities == ExternalEntities::Refuse {
                    self.declare_parameter(parameter)?;
                }
                continue;
            }
            let (name, after_name) = xml_scan::split_name(rest);
            let after_name = after_name.trim_start();
            let Some(&quote @ (b'"' | b'\'')) = after_name.as_bytes().first() else {
                if let Some(system_id) = system_literal(after_name) {
                    self.declare(name, system_id, true)?;
                }
                continue;
            };
            let body = after_name.at(1..);
            if let Some(end_q) = body.find(char::from(quote)) {
                self.declare(name, body.at(..end_q), false)?;
            }
        }
        Ok(())
    }

    /// Binds the parameter entity of the declaration text after `%`. The
    /// first declaration of a name binds it.
    fn declare_parameter(&mut self, declaration: &str) -> Parsed<()> {
        let (name, after_name) = xml_scan::split_name(declaration.trim_start());
        let after_name = after_name.trim_start();
        let system_id = if after_name.starts_with(['"', '\'']) {
            None
        } else {
            let Some(system_id) = system_literal(after_name) else {
                return Ok(());
            };
            Some(system_id)
        };
        if self.external_parameter_entities.contains_key(name)
            || self.internal_parameter_entities.contains(name)
        {
            return Ok(());
        }
        let declared = self.entities.len()
            + self.external_system_ids.len()
            + self.external_parameter_entities.len()
            + self.internal_parameter_entities.len();
        if declared >= self.limits.max_entities {
            return Err(XmlError::EntityBudget.into());
        }
        self.charge(
            1,
            ENTITY_BYTES + name.len().saturating_add(system_id.map_or(0, str::len)),
        )?;
        match system_id {
            Some(system_id) => {
                self.external_parameter_entities
                    .insert(text_from(name), Text::from(system_id));
            }
            None => {
                self.internal_parameter_entities.insert(text_from(name));
            }
        }
        Ok(())
    }

    /// Returns an [`XmlError::UnknownEntity`] named `%name` when `text`,
    /// which is between the declarations of the internal subset, references
    /// the external parameter entity `name`. The parse reports it as an
    /// [`XmlParseError::ExternalEntity`](crate::xml::XmlParseError::ExternalEntity).
    fn check_parameter_references(&self, text: &str, span: &Range<usize>) -> Parsed<()> {
        for rest in text.split('%').skip(1) {
            if let Some((name, _)) = rest.split_once(';')
                && self.external_parameter_entities.contains_key(name)
            {
                return Err(self.unknown_entity(span, &weavon_ast::join_text!("%", name)));
            }
        }
        Ok(())
    }

    /// Binds `name` to an internal value or to the system identifier of an
    /// external declaration. XML 1.0 section 4.2 binds the first declaration
    /// of a name.
    fn declare(&mut self, name: &str, value: &str, external: bool) -> Parsed<()> {
        if self.entities.contains_key(name) || self.external_system_ids.contains_key(name) {
            return Ok(());
        }
        if self.entities.len() + self.external_system_ids.len() >= self.limits.max_entities {
            return Err(XmlError::EntityBudget.into());
        }
        self.charge(1, ENTITY_BYTES + name.len().saturating_add(value.len()))?;
        let table = if external {
            &mut self.external_system_ids
        } else {
            &mut self.entities
        };
        table.insert(text_from(name), text_from(value));
        Ok(())
    }
}

/// Returns the system literal of an external entity declaration that starts
/// with `SYSTEM "uri"` or `PUBLIC "id" "uri"`, as XML 1.0 rule 75 defines
/// them. Returns `None` for each other text, for example `SYSTEMX "uri"`.
fn system_literal(declaration: &str) -> Option<&str> {
    let (mut rest, literals) = match declaration.strip_prefix("SYSTEM") {
        Some(rest) => (rest, 1),
        None => (declaration.strip_prefix("PUBLIC")?, 2),
    };
    let mut literal = "";
    for _ in 0..literals {
        let after_space = rest.trim_start_matches([' ', '\t', '\n', '\r']);
        if after_space.len() == rest.len() {
            return None;
        }
        let quote @ ('"' | '\'') = after_space.chars().next()? else {
            return None;
        };
        let (body, after) = after_space.at(1..).split_once(quote)?;
        literal = body;
        rest = after;
    }
    Some(literal)
}
