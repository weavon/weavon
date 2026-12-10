//! The log of a conversion in the JSON form of Pandoc.

use weavon_ast::SortCold as _;
use weavon_ast::Text;
use weavon_ast::json::{self, JsonWriter, ToJson};
use weavon_core::{LogMessage, SourcePos};

enum LogVal<'a> {
    Str(&'a str),
    Owned(String),
    I64(i64),
    U64(u64),
    Strs(&'a [Text]),
    Json(String),
    Pos(&'a SourcePos),
}

/// Writes `messages` as the JSON array of Pandoc's `--log` file into
/// `writer`. Each record has `type`, `verbosity`, the fields of the message
/// kind, and `pretty`. `max_depth` limits the nesting of a node that a
/// "not rendered" message shows.
pub fn write_log_array(writer: &mut JsonWriter, messages: &[LogMessage], max_depth: usize) {
    writer.array(|w| {
        for message in messages {
            write_log_entry(w, message, max_depth);
        }
    });
}

fn shown_ast<'a, T: ToJson>(
    shown: &'a str,
    read: fn(&str, usize) -> Option<T>,
    max_depth: usize,
) -> LogVal<'a> {
    read(shown, max_depth).map_or(LogVal::Str(shown), |node| {
        LogVal::Json(json::value_to_json(&node))
    })
}

fn pos_fields<'a>(contents: Option<&'a str>, pos: &'a SourcePos) -> Fields<'a> {
    let mut fields = Vec::with_capacity(4);
    if let Some(contents) = contents {
        fields.push(("contents", LogVal::Str(contents)));
    }
    fields.push(("source", LogVal::Str(&pos.source)));
    fields.push(("line", LogVal::U64(u64::from(pos.line))));
    fields.push(("column", LogVal::U64(u64::from(pos.column))));
    fields
}

type Fields<'a> = Vec<(&'static str, LogVal<'a>)>;

fn one<'a>(kind: &'static str, key: &'static str, value: &'a str) -> (&'static str, Fields<'a>) {
    (kind, vec![(key, LogVal::Str(value))])
}

fn two<'a>(
    kind: &'static str,
    (key1, value1): (&'static str, &'a str),
    (key2, value2): (&'static str, &'a str),
) -> (&'static str, Fields<'a>) {
    (
        kind,
        vec![(key1, LogVal::Str(value1)), (key2, LogVal::Str(value2))],
    )
}

fn fields_of(message: &LogMessage, max_depth: usize) -> (&'static str, Fields<'_>) {
    match message {
        LogMessage::NotUtf8Encoded(source) => one("NotUTF8Encoded", "source", source),
        LogMessage::CouldNotDeduceFormat(extensions, format) => (
            "CouldNotDeduceFormat",
            vec![
                ("extensions", LogVal::Strs(extensions)),
                ("format", LogVal::Str(format)),
            ],
        ),
        LogMessage::LoadedResource(original, found) => {
            two("LoadedResource", ("for", original), ("from", found))
        }
        LogMessage::NoTitleElement(fallback) => one("NoTitleElement", "fallback", fallback),
        LogMessage::NoLangSpecified => ("NoLangSpecified", Vec::new()),
        LogMessage::InvalidLang(lang) => one("InvalidLang", "lang", lang),
        LogMessage::RunningFilter(path) => one("RunningFilter", "path", path),
        LogMessage::FilterCompleted(path, ms) => (
            "FilterCompleted",
            vec![
                ("path", LogVal::Str(path)),
                ("milliseconds", LogVal::Owned(ms.to_string())),
            ],
        ),
        LogMessage::Deprecated(thing, detail) => {
            two("Deprecated", ("message", detail), ("thing", thing))
        }
        LogMessage::NoTranslation(term) => one("NoTranslation", "term", term),
        LogMessage::CouldNotLoadTranslations(lang, detail) => two(
            "CouldNotLoadTranslations",
            ("message", detail),
            ("lang", lang),
        ),
        LogMessage::CiteprocWarning(detail) => one("CiteprocWarning", "message", detail),
        LogMessage::CouldNotFetchResource(path, detail) => {
            two("CouldNotFetchResource", ("message", detail), ("path", path))
        }
        LogMessage::CouldNotDetermineImageSize(path, detail) => two(
            "CouldNotDetermineImageSize",
            ("message", detail),
            ("path", path),
        ),
        LogMessage::CouldNotConvertImage(path, detail) => {
            two("CouldNotConvertImage", ("message", detail), ("path", path))
        }
        LogMessage::Fetching(path) => one("Fetching", "path", path),
        LogMessage::Extracting(path) => one("Extracting", "path", path),
        LogMessage::CouldNotDetermineMimeType(path) => {
            one("CouldNotDetermineMimeType", "path", path)
        }
        LogMessage::NoteDefinedButNotUsed(key, pos) => {
            let mut fields = pos_fields(None, pos);
            fields.push(("key", LogVal::Str(key)));
            ("NoteDefinedButNotUsed", fields)
        }
        LogMessage::SkippedContent(contents, pos) => {
            ("SkippedContent", pos_fields(Some(contents), pos))
        }
        LogMessage::DuplicateLinkReference(contents, pos) => {
            ("DuplicateLinkReference", pos_fields(Some(contents), pos))
        }
        LogMessage::DuplicateNoteReference(contents, pos) => {
            ("DuplicateNoteReference", pos_fields(Some(contents), pos))
        }
        LogMessage::DuplicateIdentifier(contents, pos) => {
            ("DuplicateIdentifier", pos_fields(Some(contents), pos))
        }
        LogMessage::ReferenceNotFound(contents, pos) => {
            ("ReferenceNotFound", pos_fields(Some(contents), pos))
        }
        LogMessage::CircularReference(contents, pos) => {
            ("CircularReference", pos_fields(Some(contents), pos))
        }
        LogMessage::UndefinedToggle(contents, pos) => {
            ("UndefinedToggle", pos_fields(Some(contents), pos))
        }
        LogMessage::ParsingUnescaped(contents, pos) => {
            ("ParsingUnescaped", pos_fields(Some(contents), pos))
        }
        LogMessage::CouldNotLoadIncludeFile(path, pos) => {
            let mut fields = vec![("path", LogVal::Str(path))];
            fields.extend(pos_fields(None, pos));
            ("CouldNotLoadIncludeFile", fields)
        }
        LogMessage::CouldNotParseIncludeFile(path, pos) => {
            let mut fields = vec![("path", LogVal::Str(path))];
            fields.extend(pos_fields(None, pos));
            ("CouldNotParseIncludeFile", fields)
        }
        LogMessage::MacroAlreadyDefined(name, pos) => {
            let mut fields = vec![("name", LogVal::Str(name))];
            fields.extend(pos_fields(None, pos));
            ("MacroAlreadyDefined", fields)
        }
        LogMessage::ScriptingInfo(detail, pos) => {
            let mut fields = vec![("message", LogVal::Str(detail))];
            if let Some(pos) = pos {
                fields.extend(pos_fields(None, pos));
            }
            ("ScriptingInfo", fields)
        }
        LogMessage::ScriptingWarning(detail, pos) => {
            let mut fields = vec![("message", LogVal::Str(detail))];
            if let Some(pos) = pos {
                fields.extend(pos_fields(None, pos));
            }
            ("ScriptingWarning", fields)
        }
        LogMessage::YamlWarning(pos, detail) => {
            let mut fields = vec![("message", LogVal::Str(detail))];
            fields.extend(pos_fields(None, pos));
            ("YamlWarning", fields)
        }
        LogMessage::CouldNotConvertTexMath(input, detail) => two(
            "CouldNotConvertTeXMath",
            ("contents", input),
            ("message", detail),
        ),
        LogMessage::IgnoredElement(element) => one("IgnoredElement", "contents", element),
        LogMessage::InlineNotRendered(shown) => (
            "InlineNotRendered",
            vec![(
                "contents",
                shown_ast(shown, weavon_native::read_inline, max_depth),
            )],
        ),
        LogMessage::BlockNotRendered(shown) => (
            "BlockNotRendered",
            vec![(
                "contents",
                shown_ast(shown, weavon_native::read_block, max_depth),
            )],
        ),
        LogMessage::DocxParserWarning(detail) => one("DocxParserWarning", "contents", detail),
        LogMessage::PowerpointTemplateWarning(detail) => {
            one("PowerpointTemplateWarning", "contents", detail)
        }
        LogMessage::IgnoredIoError(detail) => one("IgnoredIOError", "contents", detail),
        LogMessage::CouldNotParseCss(detail) => one("CouldNotParseCSS", "message", detail),
        LogMessage::CouldNotHighlight(detail) => one("CouldNotHighlight", "message", detail),
        LogMessage::MissingCharacter(character) => one("MissingCharacter", "message", character),
        LogMessage::UnusualConversion(detail) => one("UnusualConversion", "message", detail),
        LogMessage::UnexpectedXmlElement(element, parent) => two(
            "UnexpectedXmlElement",
            ("element", element),
            ("parent", parent),
        ),
        LogMessage::UnknownOrgExportOption(option) => {
            one("UnknownOrgExportOption", "option", option)
        }
        LogMessage::AtxHeadingInLhs(level, text) => (
            "ATXHeadingInLHS",
            vec![
                ("level", LogVal::I64(*level)),
                ("contents", LogVal::Str(text)),
            ],
        ),
        LogMessage::EnvironmentVariableUndefined(name) => {
            one("EnvironmentVariableUndefined", "variable", name)
        }
        LogMessage::DuplicateAttribute(attribute, value) => two(
            "DuplicateAttribute",
            ("attribute", attribute),
            ("value", value),
        ),
        LogMessage::MakePdfInfo(description, detail) => two(
            "MakePDFInfo",
            ("description", description),
            ("contents", detail),
        ),
        LogMessage::MakePdfWarning(detail) => one("MakePDFWarning", "message", detail),
        LogMessage::UnclosedDiv(open, close) => (
            "UnclosedDiv",
            vec![
                ("openpos", LogVal::Pos(open)),
                ("closepos", LogVal::Pos(close)),
            ],
        ),
        LogMessage::UnsupportedCodePage(codepage) => (
            "UnsupportedCodePage",
            vec![("codepage", LogVal::I64(*codepage))],
        ),
    }
}

fn write_log_entry(w: &mut JsonWriter, message: &LogMessage, max_depth: usize) {
    let (kind, mut fields) = fields_of(message, max_depth);
    fields.push(("pretty", LogVal::Owned(message.text().into())));
    // The key order of `encodeLogMessages` in Pandoc: these keys
    // first, then the other keys in code point order.
    const KEY_ORDER: [&str; 6] = ["contents", "message", "path", "source", "line", "column"];
    fields.sort_cold_by_key(|&(name, _)| {
        (
            KEY_ORDER
                .iter()
                .position(|key| *key == name)
                .unwrap_or(KEY_ORDER.len()),
            name,
        )
    });
    w.item(|w| {
        w.object(|w| {
            w.field_str("type", kind)
                .field_str("verbosity", message.level().label());
            for (name, value) in &fields {
                match value {
                    LogVal::Str(text) => {
                        w.field_str(name, text);
                    }
                    LogVal::Owned(text) => {
                        w.field_str(name, text);
                    }
                    LogVal::I64(n) => {
                        w.field_i64(name, *n);
                    }
                    LogVal::U64(n) => {
                        w.field_u64(name, *n);
                    }
                    LogVal::Pos(pos) => {
                        w.field(name, |w| {
                            w.object(|w| {
                                w.field_str("source", &pos.source)
                                    .field_u64("line", u64::from(pos.line))
                                    .field_u64("column", u64::from(pos.column));
                            });
                        });
                    }
                    LogVal::Json(json) => {
                        let depth = json::nesting_depth(json) + 1;
                        match json::parse_value(json, depth) {
                            Ok(tape) => {
                                w.field(name, |w| {
                                    w.aeson_value(tape.root());
                                });
                            }
                            Err(_) => {
                                w.field_raw(name, json);
                            }
                        }
                    }
                    LogVal::Strs(items) => {
                        w.field(name, |w| {
                            w.array(|w| {
                                for item in *items {
                                    w.item_str(item);
                                }
                            });
                        });
                    }
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log_json(messages: &[LogMessage]) -> serde_json::Value {
        let mut writer = JsonWriter::new();
        write_log_array(&mut writer, messages, 64);
        serde_json::from_str(&writer.into_string()).unwrap_or_default()
    }

    #[test]
    fn writes_the_fields_of_each_message_kind() {
        assert_eq!(log_json(&[]), serde_json::json!([]));
        let log = log_json(&[
            LogMessage::DuplicateLinkReference("[x]".into(), SourcePos::new("", 2, 1)),
            LogMessage::CouldNotConvertTexMath("\\bad{".into(), "unexpected EOF".into()),
            LogMessage::NoTitleElement("-".into()),
            LogMessage::InlineNotRendered("RawInline (Format \"tex\") \"\\\\foo\"".into()),
            LogMessage::BlockNotRendered("RawBlock (Format \"html\") \"<div>...".into()),
        ]);
        assert_eq!(
            log[0],
            serde_json::json!({
                "type": "DuplicateLinkReference",
                "verbosity": "WARNING",
                "contents": "[x]",
                "source": "",
                "line": 2,
                "column": 1,
                "pretty": "Duplicate link reference '[x]' at line 2 column 1",
            })
        );
        assert_eq!(log[1]["contents"], "\\bad{");
        assert_eq!(log[1]["message"], "unexpected EOF");
        assert_eq!(log[2]["verbosity"], "INFO");
        assert_eq!(log[2]["fallback"], "-");
        assert_eq!(
            log[3]["contents"],
            serde_json::json!({ "t": "RawInline", "c": ["tex", "\\foo"] })
        );
        assert_eq!(log[4]["contents"], "RawBlock (Format \"html\") \"<div>...");
    }
}
