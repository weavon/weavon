//! The text, JSON and SARIF 2.1.0 forms of a [`LossReport`].

use weavon_ast::SortCold as _;

use std::fmt::Write as _;

use weavon_core::SARIF_SCHEMA;
use weavon_core::{Paint, TerminalText};

use crate::util::{push_json_str, push_u64};

use super::{InventoryItem, InventoryState, LossEvent, LossReport, LossSeverity};

/// The version of the JSON form. A change that removes or renames a key
/// adds 1.
pub(super) const JSON_VERSION: u64 = 2;

// ---------------------------------------------------------------------------
// Text form

fn display_file(name: &str) -> &str {
    if name.is_empty() { "<stdin>" } else { name }
}

fn severity_paint(severity: LossSeverity) -> Paint {
    match severity {
        LossSeverity::Dropped => Paint::Red,
        LossSeverity::Degraded => Paint::Yellow,
        LossSeverity::Flattened => Paint::Cyan,
    }
}

/// Writes one line for each event, then the summary.
///
/// An event line is `FILE:LINE:COL: SEVERITY[CODE]: MESSAGE`. An event with no
/// location starts with `SEVERITY`.
pub(super) fn human(report: &LossReport, color: bool) -> TerminalText {
    let mut out = TerminalText::new(color);
    for event in &report.events {
        if let Some(location) = &event.location {
            let _ = write!(
                out,
                "{}:{}:{}: ",
                display_file(&location.file),
                location.start_line,
                location.start_col
            );
        }
        out.paint(severity_paint(event.severity), event.severity.as_str());
        let _ = writeln!(out, "[{}]: {}", event.code, event.message);
    }
    if !report.events.is_empty() {
        out.push("\n");
    }
    out.paint(Paint::Bold, "Loss report");
    let _ = writeln!(
        out,
        " {} -> {}: {} event(s): {} dropped, {} degraded, {} flattened",
        report.source_format,
        report.target_format,
        report.events.len(),
        report.count(LossSeverity::Dropped),
        report.count(LossSeverity::Degraded),
        report.count(LossSeverity::Flattened)
    );
    let categories = report.categories();
    if !categories.is_empty() {
        let categories: Vec<String> = categories
            .iter()
            .map(|(category, count)| weavon_ast::join_text!(category.as_str(), " ", count))
            .collect();
        let _ = writeln!(out, "Categories: {}", categories.join(", "));
    }
    let inv = report.inventory_counts();
    if !report.inventory.is_empty() {
        let _ = writeln!(
            out,
            "Inventory: {} kept, {} changed, {} omitted_on_purpose, {} lost, {} not_checked",
            inv.kept, inv.changed, inv.omitted_on_purpose, inv.lost, inv.not_checked
        );
        for item in &report.inventory {
            if matches!(
                item.state,
                InventoryState::Lost | InventoryState::NotChecked
            ) {
                if let Some(source) = &item.source {
                    let _ = writeln!(
                        out,
                        "  {} [{} {}]: {}",
                        item.state.as_str(),
                        item.kind,
                        source,
                        item.detail
                    );
                } else {
                    let _ = writeln!(
                        out,
                        "  {} [{}]: {}",
                        item.state.as_str(),
                        item.kind,
                        item.detail
                    );
                }
            }
        }
    }
    if report.events.is_empty() {
        if inv.lost == 0 && inv.changed == 0 && inv.not_checked == 0 {
            let _ = writeln!(out, "No loss events recorded.");
        } else if inv.not_checked > 0 && inv.lost == 0 && inv.changed == 0 {
            let _ = writeln!(
                out,
                "No loss events recorded; {} inventory item(s) not checked.",
                inv.not_checked
            );
        }
    }
    out
}

// ---------------------------------------------------------------------------
// JSON value

#[derive(Default)]
struct Json(String);

impl Json {
    fn item(&mut self) {
        if !self.0.is_empty() && !self.0.ends_with(['{', '[', ':']) {
            self.0.push(',');
        }
    }

    fn key(&mut self, key: &str) {
        self.item();
        push_json_str(&mut self.0, key);
        self.0.push(':');
    }

    fn string(&mut self, key: &str, value: &str) {
        self.key(key);
        push_json_str(&mut self.0, value);
    }

    fn optional(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(value) => self.string(key, value),
            None => self.raw(key, "null"),
        }
    }

    fn number(&mut self, key: &str, value: u64) {
        self.key(key);
        push_u64(&mut self.0, value);
    }

    fn raw(&mut self, key: &str, json: &str) {
        self.key(key);
        self.0.push_str(json);
    }

    fn end(&mut self, json: &str) {
        self.0.push_str(json);
    }

    fn object(&mut self) {
        self.item();
        self.0.push('{');
    }
}

fn write_summary(json: &mut Json, report: &LossReport) {
    let inv = report.inventory_counts();
    json.raw("summary", "{");
    json.number("events", report.events.len() as u64);
    json.number("dropped", report.count(LossSeverity::Dropped) as u64);
    json.number("degraded", report.count(LossSeverity::Degraded) as u64);
    json.number("flattened", report.count(LossSeverity::Flattened) as u64);
    json.raw("categories", "{");
    for (category, count) in report.categories() {
        json.number(category.as_str(), count as u64);
    }
    json.end("}");
    json.raw("inventory", "{");
    json.number("kept", inv.kept as u64);
    json.number("changed", inv.changed as u64);
    json.number("omitted_on_purpose", inv.omitted_on_purpose as u64);
    json.number("lost", inv.lost as u64);
    json.number("not_checked", inv.not_checked as u64);
    json.end("}");
    json.string("status", report.status());
    json.end("}");
}

fn write_inventory_item(json: &mut Json, item: &InventoryItem) {
    json.object();
    json.string("kind", &item.kind);
    json.optional("source", item.source.as_deref());
    json.string("state", item.state.as_str());
    json.number("count", item.count.into());
    json.string("detail", &item.detail);
    json.end("}");
}

fn write_event(json: &mut Json, event: &LossEvent) {
    json.object();
    json.string("code", &event.code);
    json.string("severity", event.severity.as_str());
    json.string("category", event.category.as_str());
    json.string("origin", event.origin.as_str());
    json.string("message", &event.message);
    json.optional("subject", event.subject.as_deref());
    let path = event.node_path.as_ref().map(ToString::to_string);
    json.optional("node_path", path.as_deref());
    let kind = event.node_kind.map(|kind| format!("{kind:?}"));
    json.optional("node_kind", kind.as_deref());
    match &event.location {
        Some(location) => {
            json.raw("location", "{");
            json.string("file", &location.file);
            json.number("start_line", location.start_line.into());
            json.number("start_col", location.start_col.into());
            json.number("end_line", location.end_line.into());
            json.number("end_col", location.end_col.into());
            let precision = if location.exact {
                "exact"
            } else {
                "approximate"
            };
            json.string("precision", precision);
            json.end("}");
        }
        None => json.raw("location", "null"),
    }
    json.number("count", event.count.into());
    json.end("}");
}

/// Writes the report as one JSON object on one line with a final newline.
///
/// The keys are `schema`, `schema_version`, `version`, `source_format`, `target_format`, `summary` and
/// `events`. The `summary` has `events`, `dropped`, `degraded`,
/// `flattened`, `categories` (an object of counts) and
/// `status`. Each event has `code`, `severity`, `category`, `origin`,
/// `message`, `subject`, `node_path` (for example `/0/1`), `node_kind`,
/// `location` and `count`. A `location` has `file`, `start_line`,
/// `start_col`, `end_line`, `end_col` and `precision` (`exact` or
/// `approximate`). A missing value is `null`.
pub(super) fn json(report: &LossReport) -> String {
    let mut json = Json::default();
    json.object();
    json.string("schema", "weavon.audit");
    json.string("schema_version", "2.0");
    json.number("version", JSON_VERSION);
    json.string("source_format", &report.source_format);
    json.string("target_format", &report.target_format);
    write_summary(&mut json, report);
    json.raw("events", "[");
    for event in &report.events {
        write_event(&mut json, event);
    }
    json.end("]");
    json.raw("inventory", "[");
    for item in &report.inventory {
        write_inventory_item(&mut json, item);
    }
    json.end("]}\n");
    json.0
}

// ---------------------------------------------------------------------------
// SARIF form

/// Returns a relative URI reference for a file name, as `weavon lint` does.
pub(super) fn file_uri(name: &str) -> String {
    if name.is_empty() {
        return "stdin".to_owned();
    }
    crate::util::file_uri_ref(name)
}

fn write_sarif_event(json: &mut Json, event: &LossEvent, rule: usize) {
    json.object();
    json.string("ruleId", &event.code);
    json.number("ruleIndex", rule as u64);
    json.string("level", event.severity.sarif_level());
    json.raw("message", "{");
    json.string("text", &event.message);
    json.end("}");
    json.raw("locations", "[");
    if let Some(location) = &event.location {
        json.object();
        json.raw("physicalLocation", "{");
        json.raw("artifactLocation", "{");
        json.string("uri", &file_uri(&location.file));
        json.end("}");
        json.raw("region", "{");
        json.number("startLine", location.start_line.into());
        json.number("startColumn", location.start_col.into());
        json.number("endLine", location.end_line.into());
        json.number("endColumn", location.end_col.into());
        json.end("}}}");
    }
    json.end("]");
    json.raw("properties", "{");
    json.string("lossSeverity", event.severity.as_str());
    json.string("category", event.category.as_str());
    json.string("origin", event.origin.as_str());
    json.number("count", event.count.into());
    if let Some(subject) = &event.subject {
        json.string("subject", subject);
    }
    if let Some(path) = &event.node_path {
        json.string("nodePath", &path.to_string());
    }
    if let Some(location) = &event.location {
        let exact = if location.exact { "true" } else { "false" };
        json.raw("exactLocation", exact);
    }
    json.end("}}");
}

/// Writes the report as a SARIF 2.1.0 log with one run, in the form of
/// `weavon lint --diagnostics sarif`, on one line with a final newline.
///
/// The rules are the distinct codes in name order. The `level` of a result
/// is `error` for a drop, `warning` for a degradation and `note` for a
/// flattened structure. The `properties` of a result have `lossSeverity`,
/// `category`, `origin`, `count` and, when known, `subject`, `nodePath`
/// and `precision`. The `properties` of the run have the formats and the
/// summary.
pub(super) fn sarif(report: &LossReport, tool_version: &str) -> String {
    let mut codes: Vec<&str> = report
        .events
        .iter()
        .map(|event| event.code.as_str())
        .collect();
    codes.sort_cold();
    codes.dedup();
    let mut json = Json::default();
    json.object();
    json.string("$schema", SARIF_SCHEMA);
    json.string("version", "2.1.0");
    json.raw("runs", "[{");
    json.raw("tool", "{");
    json.raw("driver", "{");
    json.string("name", "weavon");
    json.string("version", tool_version);
    json.raw("rules", "[");
    for code in &codes {
        json.object();
        json.string("id", code);
        json.end("}");
    }
    json.end("]}}");
    json.string("columnKind", "unicodeCodePoints");
    json.raw("results", "[");
    for event in &report.events {
        let rule = codes.binary_search(&event.code.as_str());
        write_sarif_event(&mut json, event, rule.unwrap_or_default());
    }
    json.end("]");
    json.raw("properties", "{");
    json.string("sourceFormat", &report.source_format);
    json.string("targetFormat", &report.target_format);
    write_summary(&mut json, report);
    json.raw("inventory", "[");
    for item in &report.inventory {
        write_inventory_item(&mut json, item);
    }
    json.end("]}}]}\n");
    json.0
}
