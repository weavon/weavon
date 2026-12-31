//! The text, JSON and SARIF 2.1.0 forms of a [`LossReport`].

use weavon_ast::SortCold as _;

use weavon_core::SARIF_SCHEMA;
use weavon_core::{Paint, TerminalText};

use crate::util::{push_json_str, push_u64};

use super::{InventoryItem, InventoryState, LossEvent, LossReport, LossSeverity, cold_word};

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

#[cold]
#[inline(never)]
fn push_counts(buf: &mut String, counts: &[usize], labels: &str) {
    for (idx, (&n, label)) in counts.iter().zip(labels.split('\t')).enumerate() {
        if idx > 0 {
            buf.push_str(", ");
        }
        push_u64(buf, n as u64);
        buf.push_str(label);
    }
    buf.push('\n');
}

/// Writes one line for each event, then the summary.
///
/// An event line is `FILE:LINE:COL: SEVERITY[CODE]: MESSAGE`. An event with no
/// location starts with `SEVERITY`.
#[cold]
#[inline(never)]
pub(super) fn human(report: &LossReport, color: bool) -> TerminalText {
    let mut out = TerminalText::new(color);
    let mut buf = String::new();
    for event in &report.events {
        if let Some(location) = &event.location {
            buf.clear();
            buf.push_str(display_file(&location.file));
            buf.push(':');
            push_u64(&mut buf, location.start_line.into());
            buf.push(':');
            push_u64(&mut buf, location.start_col.into());
            buf.push_str(": ");
            out.push(&buf);
        }
        out.paint(severity_paint(event.severity), event.severity.as_str());
        buf.clear();
        buf.push('[');
        buf.push_str(&event.code);
        buf.push_str("]: ");
        buf.push_str(&event.message);
        buf.push('\n');
        out.push(&buf);
    }
    if !report.events.is_empty() {
        out.push("\n");
    }
    out.paint(Paint::Bold, "Loss report");
    buf.clear();
    buf.push(' ');
    buf.push_str(&report.source_format);
    buf.push_str(" -> ");
    buf.push_str(&report.target_format);
    let counts = report.counts();
    buf.push_str(": ");
    push_u64(&mut buf, report.events.len() as u64);
    buf.push_str(" event(s): ");
    push_counts(&mut buf, &counts, " dropped\t degraded\t flattened");
    let categories = report.categories();
    if !categories.is_empty() {
        buf.push_str("Categories: ");
        for (idx, (category, count)) in categories.iter().enumerate() {
            if idx > 0 {
                buf.push_str(", ");
            }
            buf.push_str(category.as_str());
            buf.push(' ');
            push_u64(&mut buf, *count as u64);
        }
        buf.push('\n');
    }
    let inv = report.inventory_counts();
    if !report.inventory.is_empty() {
        buf.push_str("Inventory: ");
        push_counts(
            &mut buf,
            &[
                inv.kept,
                inv.changed,
                inv.omitted_on_purpose,
                inv.lost,
                inv.not_checked,
            ],
            " kept\t changed\t omitted_on_purpose\t lost\t not_checked",
        );
        for item in &report.inventory {
            if matches!(
                item.state,
                InventoryState::Lost | InventoryState::NotChecked
            ) {
                buf.push_str("  ");
                buf.push_str(item.state.as_str());
                buf.push_str(" [");
                buf.push_str(&item.kind);
                if let Some(source) = &item.source {
                    buf.push(' ');
                    buf.push_str(source);
                }
                buf.push_str("]: ");
                buf.push_str(&item.detail);
                buf.push('\n');
            }
        }
    }
    if report.events.is_empty() {
        if inv.lost == 0 && inv.changed == 0 && inv.not_checked == 0 {
            buf.push_str("No loss events recorded.\n");
        } else if inv.not_checked > 0 && inv.lost == 0 && inv.changed == 0 {
            buf.push_str("No loss events recorded; ");
            push_u64(&mut buf, inv.not_checked as u64);
            buf.push_str(" inventory item(s) not checked.\n");
        }
    }
    out.push(&buf);
    out
}

// ---------------------------------------------------------------------------
// JSON value

#[derive(Default)]
struct Json(String);

impl Json {
    #[cold]
    #[inline(never)]
    fn item(&mut self) {
        if !matches!(self.0.as_bytes().last(), None | Some(b'{' | b'[' | b':')) {
            self.0.push(',');
        }
    }

    #[cold]
    #[inline(never)]
    fn key(&mut self, key: &str) {
        self.item();
        push_json_str(&mut self.0, key);
        self.0.push(':');
    }

    #[cold]
    #[inline(never)]
    fn string(&mut self, key: &str, value: &str) {
        self.key(key);
        push_json_str(&mut self.0, value);
    }

    #[cold]
    #[inline(never)]
    fn optional(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(value) => self.string(key, value),
            None => self.raw(key, "null"),
        }
    }

    #[cold]
    #[inline(never)]
    fn number(&mut self, key: &str, value: u64) {
        self.key(key);
        push_u64(&mut self.0, value);
    }

    #[cold]
    #[inline(never)]
    fn raw(&mut self, key: &str, json: &str) {
        self.key(key);
        self.0.push_str(json);
    }

    fn end(&mut self, json: &str) {
        self.0.push_str(json);
    }

    #[cold]
    #[inline(never)]
    fn object(&mut self) {
        self.item();
        self.0.push('{');
    }
}

#[cold]
#[inline(never)]
fn write_summary(json: &mut Json, report: &LossReport) {
    let counts = report.counts();
    let inv = report.inventory_counts();
    json.raw("summary", "{");
    json.number("events", report.events.len() as u64);
    json.number("dropped", counts[0] as u64);
    json.number("degraded", counts[1] as u64);
    json.number("flattened", counts[2] as u64);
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

#[cold]
#[inline(never)]
fn write_inventory(json: &mut Json, items: &[InventoryItem]) {
    json.raw("inventory", "[");
    for item in items {
        json.object();
        json.string("kind", &item.kind);
        json.optional("source", item.source.as_deref());
        json.string("state", item.state.as_str());
        json.number("count", item.count.into());
        json.string("detail", &item.detail);
        json.end("}");
    }
    json.end("]");
}

#[cold]
#[inline(never)]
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
    let kind = event.node_kind.map(|kind| cold_word(41, kind as usize));
    json.optional("node_kind", kind);
    match &event.location {
        Some(location) => {
            json.raw("location", "{");
            json.string("file", &location.file);
            json.number("start_line", location.start_line.into());
            json.number("start_col", location.start_col.into());
            json.number("end_line", location.end_line.into());
            json.number("end_col", location.end_col.into());
            json.string(
                "precision",
                if location.exact {
                    "exact"
                } else {
                    "approximate"
                },
            );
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
#[cold]
#[inline(never)]
pub(super) fn json(report: &LossReport) -> String {
    let mut json = Json(String::from(
        "{\"schema\":\"weavon.audit\",\"schema_version\":\"2.0\",\"version\":2",
    ));
    json.string("source_format", &report.source_format);
    json.string("target_format", &report.target_format);
    write_summary(&mut json, report);
    json.raw("events", "[");
    for event in &report.events {
        write_event(&mut json, event);
    }
    json.end("]");
    write_inventory(&mut json, &report.inventory);
    json.end("}\n");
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

#[cold]
#[inline(never)]
fn write_sarif_event(json: &mut Json, event: &LossEvent, rule: usize) {
    json.object();
    json.string("ruleId", &event.code);
    json.number("ruleIndex", rule as u64);
    json.string("level", event.severity.sarif_level());
    json.raw("message", "{\"text\":");
    push_json_str(&mut json.0, &event.message);
    json.end("}");
    json.raw("locations", "[");
    if let Some(location) = &event.location {
        json.0
            .push_str("{\"physicalLocation\":{\"artifactLocation\":{");
        json.string("uri", &file_uri(&location.file));
        json.0.push_str("},\"region\":{");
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
        json.raw(
            "exactLocation",
            if location.exact { "true" } else { "false" },
        );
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
#[cold]
#[inline(never)]
pub(super) fn sarif(report: &LossReport, tool_version: &str) -> String {
    let mut codes: Vec<&str> = Vec::with_capacity(report.events.len());
    for event in &report.events {
        codes.push(event.code.as_str());
    }
    codes.sort_cold();
    codes.dedup();
    let mut json = Json::default();
    json.object();
    json.string("$schema", SARIF_SCHEMA);
    json.0
        .push_str(",\"version\":\"2.1.0\",\"runs\":[{\"tool\":{\"driver\":{\"name\":\"weavon\"");
    json.string("version", tool_version);
    json.raw("rules", "[");
    for code in &codes {
        json.0.push_str(if json.0.ends_with('[') {
            "{\"id\":"
        } else {
            ",{\"id\":"
        });
        push_json_str(&mut json.0, code);
        json.0.push('}');
    }
    json.0
        .push_str("]}},\"columnKind\":\"unicodeCodePoints\",\"results\":[");
    for event in &report.events {
        let rule = codes.binary_search(&event.code.as_str());
        write_sarif_event(&mut json, event, rule.unwrap_or_default());
    }
    json.0.push_str("],\"properties\":{");
    json.string("sourceFormat", &report.source_format);
    json.string("targetFormat", &report.target_format);
    write_summary(&mut json, report);
    write_inventory(&mut json, &report.inventory);
    json.end("}}]}\n");
    json.0
}
