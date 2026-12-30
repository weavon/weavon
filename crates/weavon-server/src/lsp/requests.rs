use std::path::PathBuf;
use weavon_ast::slicing::SliceExt as _;

use weavon::CancelToken;
use weavon::ast::json::JsonValue;

use crate::rpc::{self, Call, INVALID_REQUEST, METHOD_NOT_FOUND, quote as json_str};

use super::document::{Lines, key_char, line_start, token, uri_path};
use super::features::{folding, semantic_tokens, token_types};
use super::format::format;
use super::references::{Heading, section_end};
use super::scan::Kind;
use super::workspace::Named;
use super::{
    CROSSREF_PREFIXES, Fail, Lifecycle, Lsp, Roots, diagnostic, str_at, value_at, x_options,
};

const DIV_CLASSES: &[&str] = &[
    ".callout-note",
    ".callout-tip",
    ".callout-warning",
    ".callout-important",
    ".callout-caution",
    ".include",
];

/// A named root always selects [`Roots::Workspace`], also when it is not a
/// folder. The server then does not read the folder of a document instead.
fn roots(call: Call<'_>) -> Roots {
    let folders = call.param("workspaceFolders");
    let folders = folders.iter().flat_map(|list| list.items());
    let mut paths: Vec<Option<PathBuf>> = folders
        .map(|folder| str_at(Some(folder), &["uri"]).and_then(uri_path))
        .collect();
    paths.extend(str_at(call.params, &["rootUri"]).map(uri_path));
    paths.extend(str_at(call.params, &["rootPath"]).map(|path| Some(PathBuf::from(path))));
    if paths.is_empty() {
        return Roots::PerDocument;
    }
    Roots::Workspace(paths.into_iter().flatten().map(Named::new).collect())
}

#[derive(Clone, Copy)]
enum DocumentMethod {
    DocumentSymbol,
    Completion,
    Definition,
    References,
    PrepareRename,
    Rename,
    FoldingRange,
    SemanticTokensFull,
    InlayHint,
    Hover,
    Formatting,
    CodeAction,
}

impl DocumentMethod {
    fn parse(method: &str) -> Option<Self> {
        weavon_ast::match_name! { method,
            "textDocument/documentSymbol" => Some(Self::DocumentSymbol),
            "textDocument/completion" => Some(Self::Completion),
            "textDocument/definition" => Some(Self::Definition),
            "textDocument/references" => Some(Self::References),
            "textDocument/prepareRename" => Some(Self::PrepareRename),
            "textDocument/rename" => Some(Self::Rename),
            "textDocument/foldingRange" => Some(Self::FoldingRange),
            "textDocument/semanticTokens/full" => Some(Self::SemanticTokensFull),
            "textDocument/inlayHint" => Some(Self::InlayHint),
            "textDocument/hover" => Some(Self::Hover),
            "textDocument/formatting" => Some(Self::Formatting),
            "textDocument/codeAction" => Some(Self::CodeAction),
            _ => None,
        }
    }
}

fn parse_uint(value: Option<JsonValue<'_>>, path: &[&str], field: &str) -> Result<usize, Fail> {
    value_at(value, path)
        .and_then(|v| v.as_u64())
        .and_then(|n| usize::try_from(n).ok())
        .ok_or_else(|| (rpc::INVALID_PARAMS, weavon_data::concat2("invalid ", field)))
}

fn parse_position(
    value: Option<JsonValue<'_>>,
    key: &str,
    lines: &Lines<'_>,
) -> Result<usize, Fail> {
    let line = parse_uint(value, &[key, "line"], key)?;
    let character = parse_uint(value, &[key, "character"], key)?;
    Ok(lines.offset(line, character))
}

fn parse_range(params: Option<JsonValue<'_>>, lines: &Lines<'_>) -> Result<(usize, usize), Fail> {
    let range = value_at(params, &["range"]);
    Ok((
        parse_position(range, "start", lines)?,
        parse_position(range, "end", lines)?,
    ))
}

impl Lsp<'_> {
    #[inline(never)]
    fn handle_initialize(&mut self, call: Call<'_>) -> String {
        let encodings = ["capabilities", "general", "positionEncodings"];
        self.utf8 = value_at(call.params, &encodings)
            .is_some_and(|list| list.items().any(|e| e.as_str() == Some("utf-8")));
        self.roots = roots(call);
        let encoding = if self.utf8 { "utf-8" } else { "utf-16" };
        // The protocol permits rename options only for this client value.
        let prepare = ["capabilities", "textDocument", "rename", "prepareSupport"];
        let prepare = value_at(call.params, &prepare).and_then(|value| value.as_bool());
        let rename = match prepare {
            Some(true) => r#"{"prepareProvider":true}"#,
            _ => "true",
        };
        say!(
            r#"{"capabilities":{"positionEncoding":"{}","textDocumentSync":{"openClose":true,"change":2,"save":true},"documentSymbolProvider":true,"definitionProvider":true,"referencesProvider":true,"hoverProvider":true,"completionProvider":{"triggerCharacters":["@",":","_","."]},"documentFormattingProvider":true,"workspaceSymbolProvider":true,"foldingRangeProvider":true,"inlayHintProvider":true,"semanticTokensProvider":{"legend":{"tokenTypes":{},"tokenModifiers":[]},"full":true},"renameProvider":{},"codeActionProvider":{"codeActionKinds":["quickfix"]}},"serverInfo":{"name":"weavon","version":"{}"}}"#,
            encoding,
            token_types(),
            rename,
            weavon::WEAVON_VERSION,
        )
    }

    #[inline(never)]
    pub(super) fn request(&mut self, call: Call<'_>, cancel: &CancelToken) -> Result<String, Fail> {
        if call.method == "initialize" {
            if self.lifecycle != Lifecycle::Uninitialized {
                return Err((
                    INVALID_REQUEST,
                    "the server is already initialized".to_owned(),
                ));
            }
            self.lifecycle = Lifecycle::Initialized;
            return Ok(self.handle_initialize(call));
        }
        if call.method == "shutdown" {
            self.lifecycle = Lifecycle::Shutdown;
            return Ok("null".to_owned());
        }
        let uri = str_at(call.params, &["textDocument", "uri"]).unwrap_or_default();
        if call.method == "workspace/symbol" {
            self.refresh("", cancel);
            let query = str_at(call.params, &["query"]).unwrap_or_default();
            let symbols = self.workspace_symbols(query).join(",");
            return Ok(weavon_data::concat3("[", &symbols, "]"));
        }
        let method = DocumentMethod::parse(call.method).ok_or_else(|| {
            (
                METHOD_NOT_FOUND,
                weavon_data::concat2("unknown method ", call.method),
            )
        })?;
        let doc = self.doc(uri).ok_or((
            rpc::INVALID_PARAMS,
            weavon_data::concat2("unknown document ", uri),
        ))?;
        if doc.desynced {
            return Err((
                super::workspace::REQUEST_FAILED,
                "document is out of sync".to_owned(),
            ));
        }
        let lines = doc.lines(self.utf8);
        let text = lines.text;
        let items: Vec<String> = match method {
            DocumentMethod::DocumentSymbol => {
                return Ok(symbols(&doc.parsed.outline, &lines, text.len()));
            }
            DocumentMethod::Completion => {
                let at = parse_position(call.params, "position", &lines)?;
                return Ok(self.completion(uri, &lines, at, cancel));
            }
            DocumentMethod::Definition => {
                let at = parse_position(call.params, "position", &lines)?;
                self.refresh(uri, cancel);
                self.definition(uri, at)
            }
            DocumentMethod::References => {
                let at = parse_position(call.params, "position", &lines)?;
                let declaration = value_at(call.params, &["context", "includeDeclaration"]);
                let declaration = declaration.and_then(|value| value.as_bool());
                self.refresh(uri, cancel);
                self.references(uri, at, declaration == Some(true))
            }
            DocumentMethod::PrepareRename => {
                let at = parse_position(call.params, "position", &lines)?;
                self.refresh(uri, cancel);
                return self.rename(uri, at, None).or(Ok("null".to_owned()));
            }
            DocumentMethod::Rename => {
                let at = parse_position(call.params, "position", &lines)?;
                let name = str_at(call.params, &["newName"]).unwrap_or_default();
                self.refresh(uri, cancel);
                return self.rename(uri, at, Some(name));
            }
            DocumentMethod::FoldingRange => folding(doc, &lines),
            DocumentMethod::SemanticTokensFull => return Ok(semantic_tokens(doc, &lines)),
            DocumentMethod::InlayHint => {
                let (start, end) = parse_range(call.params, &lines)?;
                let range = start..end.saturating_add(1);
                self.refresh(uri, cancel);
                self.inlay_hints(uri, range, cancel)
            }
            DocumentMethod::Hover => {
                let at = parse_position(call.params, "position", &lines)?;
                let (start, end) = token(text, at);
                let range = lines.range(start, end);
                let word = text.at(start..end).trim_start_matches(['+', '-']);
                let value = match x_options().find(|(name, _)| word == *name) {
                    Some((name, summary)) => {
                        Some(weavon_data::concat4("**", name, "**: ", summary))
                    }
                    None => {
                        self.refresh(uri, cancel);
                        self.hover(uri, at)
                    }
                };
                return Ok(value.map_or_else(
                    || "null".to_owned(),
                    |value| {
                        weavon_data::concat5(
                            "{\"contents\":{\"kind\":\"markdown\",\"value\":",
                            &json_str(&value),
                            "},\"range\":",
                            &range,
                            "}",
                        )
                    },
                ));
            }
            DocumentMethod::Formatting => {
                let mut cx = self.context(Some(cancel), uri);
                format(doc, &mut cx)
                    .map(|formatted| lines.edit(0, text.len(), &formatted))
                    .into_iter()
                    .collect()
            }
            DocumentMethod::CodeAction => {
                let (from, to) = parse_range(call.params, &lines)?;
                let mut out = Vec::new();
                for d in &doc.diagnostics {
                    let (Some(span), Some(fix)) = (d.primary, d.suggestion.as_deref()) else {
                        continue;
                    };
                    let (start, end) = (span.start as usize, span.end as usize);
                    if start <= to && end >= from {
                        out.push(say!(
                            r#"{"title":{},"kind":"quickfix","isPreferred":true,"diagnostics":[{}],"edit":{"changes":{{}:[{}]}}}"#,
                            &json_str(&weavon_data::concat2("Replace with ", fix)),
                            &diagnostic(d, &lines),
                            &json_str(uri),
                            &lines.edit(start, end, fix)
                        ));
                    }
                }
                out
            }
        };
        Ok(weavon_data::concat3("[", &(items.join(",")), "]"))
    }

    #[inline(never)]
    fn completion(&self, uri: &str, lines: &Lines<'_>, at: usize, cancel: &CancelToken) -> String {
        let text = lines.text;
        let before = text.at(line_start(text, at)..at);
        let word_start = before
            .char_indices()
            .rev()
            .take_while(|&(_, c)| key_char(c))
            .last()
            .map_or(before.len(), |(i, _)| i);
        let word = before.at(word_start..);
        let typed = |rest: &str| at - rest.len();
        let option = word.trim_start_matches(['+', '-']);
        let mut items = Vec::new();
        let mut add = |label: &str, kind: &str, detail: &str, start: usize| {
            items.push(weavon_data::concat_slices(&[
                "{\"label\":",
                &json_str(label),
                ",\"kind\":",
                kind,
                ",\"detail\":",
                &json_str(detail),
                ",\"textEdit\":",
                &lines.edit(start, at, label),
                "}",
            ]));
        };
        let marks = self.doc(uri).map_or(&[][..], |doc| &doc.marks);
        if let Some((prefix, rest)) = before.rsplit_once(['#', '^'])
            && (prefix.ends_with('[') || prefix.ends_with("]("))
            && rest.chars().all(key_char)
        {
            let note = before.at(prefix.len()..).starts_with('^');
            for mark in marks.iter().filter(|m| m.name.starts_with(rest)) {
                if note && mark.kind == Kind::Note {
                    add(&mark.name, "18", "footnote", typed(rest));
                } else if !note && matches!(mark.kind, Kind::Heading | Kind::Label) {
                    add(&mark.name, "18", "anchor", typed(rest));
                }
            }
        } else if let Some((left, rest)) = word.rsplit_once('@')
            && left.is_empty()
        {
            let prefix = CROSSREF_PREFIXES.iter().find(|p| rest.starts_with(**p));
            for mark in marks.iter().filter(|mark| mark.kind == Kind::Label) {
                if mark.name.starts_with(prefix.copied().unwrap_or(""))
                    && (prefix.is_some() || mark.name.contains(':'))
                {
                    add(&mark.name, "18", "cross-reference", typed(rest));
                }
            }
            if prefix.is_none() {
                for e in self.bibliography(uri, Some(cancel)).unwrap_or_default() {
                    let detail = weavon_data::concat5(&e.author, " (", &e.year, ") ", &e.title);
                    add(&e.key, "18", &detail, typed(rest));
                }
            }
        } else if option.starts_with("x_") {
            for (name, summary) in x_options() {
                add(name, "10", summary, typed(option));
            }
        } else if before.trim_start().starts_with(":::") && word.starts_with('.') {
            for class in DIV_CLASSES {
                add(class, "12", "fenced div class", typed(word));
            }
        }
        weavon_data::concat3(
            "{\"isIncomplete\":false,\"items\":[",
            &items.join(","),
            "]}",
        )
    }
}

/// Returns the file name of the include directive in the line of an offset.
pub(super) fn include(text: &str, at: usize) -> Option<&str> {
    let line = text.at(line_start(text, at)..).lines().next()?.trim();
    line.strip_prefix("!include ")
        .or_else(|| line.strip_prefix("{{< include "))
        .and_then(|rest| rest.split_whitespace().next())
        .or_else(|| line.split("file=\"").nth(1)?.split('"').next())
}

/// Returns the heading outline as nested document symbols.
#[inline(never)]
fn symbols(heads: &[Heading], lines: &Lines<'_>, text_end: usize) -> String {
    let mut out = String::with_capacity(heads.len().saturating_mul(160) + 2);
    out.push('[');
    let mut open_levels: Vec<usize> = Vec::new();
    for (index, head) in heads.iter().enumerate() {
        while open_levels.pop_if(|level| *level >= head.level).is_some() {
            out.push_str("]}");
        }
        if out.ends_with('}') {
            out.push(',');
        }
        let name = if head.title.is_empty() {
            "(empty)"
        } else {
            &head.title
        };
        let end = section_end(heads, index, text_end);
        out.push_str(r#"{"name":"#);
        out.push_str(&json_str(name));
        out.push_str(r#","kind":15,"detail":""#);
        for _ in 0..head.level {
            out.push('#');
        }
        out.push_str(r#"","range":"#);
        lines.push_range(&mut out, head.start, end.max(head.end));
        out.push_str(r#","selectionRange":"#);
        lines.push_range(&mut out, head.start, head.end);
        out.push_str(r#","children":["#);
        open_levels.push(head.level);
    }
    for _ in 0..open_levels.len() {
        out.push_str("]}");
    }
    out.push(']');
    out
}

#[cfg(test)]
mod tests {
    use super::super::document::Doc;
    use super::*;

    #[test]
    fn symbols_of_each_level_need_a_constant_stack() {
        const COUNT: usize = 5000;
        let heads: Vec<Heading> = (1..=COUNT)
            .map(|level| Heading {
                level,
                id: String::new(),
                title: "a".to_owned(),
                start: 0,
                end: 1,
            })
            .collect();
        let build = move || {
            let doc = Doc::new("untitled:a", "a".to_owned(), None);
            symbols(&heads, &doc.lines(false), 1)
        };
        let thread = std::thread::Builder::new().stack_size(2 << 20);
        let out = thread.spawn(build).unwrap().join().unwrap();
        assert_eq!(out.matches(r#""children":["#).count(), COUNT);
        assert!(out.ends_with(&format!("{}]", "]}".repeat(COUNT))));
    }
}
