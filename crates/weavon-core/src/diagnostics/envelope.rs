use super::{Diagnostic, diagnostic_json};
use crate::json::Json;
use crate::locator::Loc;
use crate::spans::SourceMap;

/// The change that removes the problem of a diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DiagnosticFix {
    /// One sentence that tells the user what to do.
    pub text: String,
    /// The change that a program can apply with no person, or `None` when
    /// the fix is for a person.
    pub kind: Option<FixKind>,
}

/// A change that a program can apply with no person.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FixKind {
    /// Replace the source range of the primary span with `replace`.
    /// The JSON form writes it only when the span has a location.
    Edit {
        /// The new text of the range.
        replace: String,
    },
    /// Replace the command-line argument `from` with `to`. Use it only when
    /// exactly one argument is equal to `from`.
    Argument {
        /// One whole argument, as the user typed it.
        from: String,
        /// The argument that replaces `from`.
        to: String,
    },
}

impl DiagnosticFix {
    /// Returns a fix for a person, with the sentence `text`.
    pub fn new(text: impl Into<String>) -> Self {
        DiagnosticFix {
            text: text.into(),
            kind: None,
        }
    }

    /// Returns a fix that replaces the source range of the diagnostic with
    /// `replace`.
    pub fn edit(text: impl Into<String>, replace: impl Into<String>) -> Self {
        DiagnosticFix {
            text: text.into(),
            kind: Some(FixKind::Edit {
                replace: replace.into(),
            }),
        }
    }

    /// Returns a fix that replaces the argument `from` with `to`.
    pub fn argument(
        text: impl Into<String>,
        from: impl Into<String>,
        to: impl Into<String>,
    ) -> Self {
        DiagnosticFix {
            text: text.into(),
            kind: Some(FixKind::Argument {
                from: from.into(),
                to: to.into(),
            }),
        }
    }

    fn json(&self, has_location: bool) -> Json {
        let mut fields = vec![("text", Json::string(&self.text))];
        match &self.kind {
            Some(FixKind::Edit { replace }) if has_location => fields.extend([
                ("kind", Json::string("edit")),
                ("replace", Json::string(replace)),
            ]),
            Some(FixKind::Argument { from, to }) => fields.extend([
                ("kind", Json::string("argument")),
                ("from", Json::string(from)),
                ("to", Json::string(to)),
            ]),
            _ => {}
        }
        Json::Object(fields)
    }
}

/// A diagnostic with the `loc` and `fix` fields of version `"1.0"` of the
/// `"weavon.diagnostics"` schema.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiagnosticEntry {
    diagnostic: Diagnostic,
    loc: Option<Loc>,
    fix: Option<DiagnosticFix>,
}

impl From<Diagnostic> for DiagnosticEntry {
    fn from(diagnostic: Diagnostic) -> Self {
        DiagnosticEntry {
            diagnostic,
            loc: None,
            fix: None,
        }
    }
}

impl DiagnosticEntry {
    /// Returns the diagnostic.
    pub fn diagnostic(&self) -> &Diagnostic {
        &self.diagnostic
    }

    /// Returns the part of the input that the diagnostic is about.
    pub fn loc(&self) -> Option<&Loc> {
        self.loc.as_ref()
    }

    /// Returns the change that removes the problem.
    pub fn fix(&self) -> Option<&DiagnosticFix> {
        self.fix.as_ref()
    }

    /// Sets the part of the input that the diagnostic is about. A
    /// diagnostic about an option or the command line has no `loc`.
    #[must_use]
    pub fn with_loc(mut self, loc: Loc) -> Self {
        self.loc = Some(loc);
        self
    }

    /// Sets the change that removes the problem. Also sets the help of the
    /// diagnostic to the text of the fix and, when the fix has a kind, the
    /// suggestion to the new text of the kind.
    #[must_use]
    pub fn with_fix(mut self, fix: DiagnosticFix) -> Self {
        self.diagnostic.help = Some(fix.text.clone());
        match &fix.kind {
            Some(FixKind::Edit { replace: new } | FixKind::Argument { to: new, .. }) => {
                self.diagnostic.suggestion = Some(new.clone());
            }
            None => {}
        }
        self.fix = Some(fix);
        self
    }

    fn json(&self, sources: &SourceMap) -> Json {
        let mut after_message = Vec::new();
        if let Some(loc) = &self.loc {
            after_message.push(("loc", Json::String(loc.to_string())));
        }
        if let Some(fix) = &self.fix {
            let has_location = self
                .diagnostic
                .primary
                .and_then(|span| sources.lookup_range(span))
                .is_some();
            after_message.push(("fix", fix.json(has_location)));
        }
        diagnostic_json(&self.diagnostic, sources, after_message)
    }
}

/// Writes the root object of version `"1.0"` of the `"weavon.diagnostics"`
/// schema of `docs/adr/0011-errors.md` on one line, with a final newline.
///
/// The object has the keys `schema`, `schema_version` and `diagnostics`.
/// Each element of `diagnostics` has the keys of [`render_json`], with
/// `loc` and then `fix` after `message` when the entry has them. A `fix`
/// has `text`, and `kind` with `replace`, or `kind` with `from` and `to`.
///
/// [`render_json`]: super::render_json
pub fn render_diagnostics_envelope(entries: &[DiagnosticEntry], sources: &SourceMap) -> String {
    Json::Object(vec![
        ("schema", Json::string("weavon.diagnostics")),
        ("schema_version", Json::string("1.0")),
        (
            "diagnostics",
            Json::Array(entries.iter().map(|entry| entry.json(sources)).collect()),
        ),
    ])
    .render_line()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diagnostics::render_json;
    use crate::locator::PlainPath;
    use crate::spans::ByteSpan;
    use serde_json::{Value, json};

    fn parse(text: &str) -> Value {
        serde_json::from_str(text).unwrap()
    }

    #[test]
    fn the_unknown_writer_example_of_the_record_gives_an_argument_fix() {
        let entry = Diagnostic::error("E_UNKNOWN_WRITER", "Unknown output format 'htlm'").with_fix(
            DiagnosticFix::argument("Use the output format html.", "htlm", "html"),
        );
        let text = render_diagnostics_envelope(&[entry], &SourceMap::new());
        assert_eq!(
            text,
            concat!(
                r#"{"schema":"weavon.diagnostics","schema_version":"1.0","diagnostics":["#,
                r#"{"code":"E_UNKNOWN_WRITER","severity":"error","message":"Unknown output format 'htlm'","#,
                r#""fix":{"text":"Use the output format html.","kind":"argument","from":"htlm","to":"html"},"#,
                r#""location":null,"secondary":[],"help":"Use the output format html.","suggestion":"html"}]}"#,
                "\n"
            )
        );
    }

    #[test]
    fn an_edit_fix_has_its_kind_only_when_the_diagnostic_has_a_location() {
        let mut map = SourceMap::new();
        let file = map.add_file("notes.md", "[the title](#titel)\n");
        let fix = DiagnosticFix::edit("Link to the identifier title.", "#title");
        let located = Diagnostic::warning("W005", "No target #titel")
            .with_span(ByteSpan::new(file, 12, 18))
            .with_loc("notes.md#b1".parse().unwrap())
            .with_fix(fix.clone());
        let unlocated = Diagnostic::warning("W005", "No target #titel").with_fix(fix);
        let text = render_diagnostics_envelope(&[located, unlocated], &map);
        let root = parse(&text);
        let diagnostics = &root["diagnostics"];
        assert_eq!(diagnostics[0]["loc"], json!("notes.md#b1"));
        assert_eq!(
            diagnostics[0]["fix"],
            json!({"text": "Link to the identifier title.", "kind": "edit", "replace": "#title"})
        );
        assert_eq!(diagnostics[0]["suggestion"], json!("#title"));
        assert_eq!(diagnostics[0]["location"]["start_col"], json!(13));
        assert_eq!(
            diagnostics[1]["fix"],
            json!({"text": "Link to the identifier title."})
        );
        assert_eq!(diagnostics[1].get("loc"), None);
        let first = &text[..text.find("},{").unwrap()];
        let keys = [
            "code",
            "severity",
            "message",
            "loc",
            "fix",
            "location",
            "secondary",
            "help",
            "suggestion",
        ]
        .map(|key| first.find(&format!("\"{key}\":")).unwrap());
        assert!(keys.is_sorted(), "{first}");
    }

    #[test]
    fn an_entry_with_no_loc_and_no_fix_has_the_object_of_render_json() {
        let mut map = SourceMap::new();
        let file = map.add_file("doc.md", "# Title\n\nSee [x](#nosuch).\n");
        let diagnostics = [
            Diagnostic::warning("broken-anchor", "no heading has the id 'nosuch'")
                .with_span(ByteSpan::new(file, 17, 24))
                .with_secondary(ByteSpan::new(file, 0, 7), "the nearest heading")
                .with_help("check the identifier")
                .with_suggestion("#title"),
            Diagnostic::error("E_IO", "cannot read \"a\\b\"\n\u{1}"),
        ];
        let entries: Vec<DiagnosticEntry> = diagnostics
            .iter()
            .cloned()
            .map(DiagnosticEntry::from)
            .collect();
        let root = parse(&render_diagnostics_envelope(&entries, &map));
        assert_eq!(root["schema"], json!("weavon.diagnostics"));
        assert_eq!(root["schema_version"], json!("1.0"));
        assert_eq!(root["diagnostics"], parse(&render_json(&diagnostics, &map)));
        assert_eq!(
            render_diagnostics_envelope(&[], &map),
            "{\"schema\":\"weavon.diagnostics\",\"schema_version\":\"1.0\",\"diagnostics\":[]}\n"
        );
    }

    #[test]
    fn a_whole_file_loc_prints_the_path_as_the_user_gave_it() {
        let entry = Diagnostic::error("E_IO", "No such file")
            .with_loc("rate%25.md".parse().unwrap())
            .with_fix(DiagnosticFix::new("Check the path."));
        assert_eq!(
            entry.loc(),
            Some(&Loc::Path(PlainPath::new("rate%25.md").unwrap()))
        );
        assert_eq!(entry.diagnostic().help.as_deref(), Some("Check the path."));
        assert_eq!(entry.diagnostic().suggestion, None);
        let root = parse(&render_diagnostics_envelope(&[entry], &SourceMap::new()));
        assert_eq!(root["diagnostics"][0]["loc"], json!("rate%25.md"));
    }
}
