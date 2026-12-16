use std::fmt::Write as _;

use weavon_core::diagnostics::SARIF_SCHEMA;

use super::rules::ALL;
use super::unicode::escape_text;
use super::{ShieldFinding, ShieldReport};
use crate::util::{file_uri_ref, push_json_str};

const JSON_VERSION: u32 = 1;

pub(super) fn human(report: &ShieldReport) -> String {
    let mut out = String::new();
    let count = report.findings().len();
    let _ = writeln!(
        out,
        "{} ({}) is {}, with {count} {} and {} scan.",
        escape_text(report.source_name().unwrap_or("<stdin>")),
        report.format(),
        report.verdict().as_str(),
        if count == 1 { "finding" } else { "findings" },
        if report.complete() {
            "a complete"
        } else {
            "an incomplete"
        },
    );
    let _ = writeln!(out, "sha256 {}", report.source_sha256());
    for finding in report.findings() {
        let _ = write!(
            out,
            "\n{} {} {}",
            finding.severity.as_str(),
            finding.code,
            finding.rule_id
        );
        if let Some(place) = finding.locator.as_ref().or(finding.part.as_ref()) {
            let _ = write!(out, " at {}", escape_text(place));
        }
        if let Some((start, end)) = finding.byte_span {
            let _ = write!(out, " bytes {start}..{end}");
        }
        let _ = writeln!(out, "\n  {}", escape_text(&finding.message));
        if !finding.snippet.is_empty() {
            let _ = writeln!(out, "  snippet {}", escape_text(&finding.snippet));
        }
        let _ = writeln!(out, "  fix {}", escape_text(&finding.fix));
    }
    out
}

fn push_key(out: &mut String, key: &str) {
    push_json_str(out, key);
    out.push(':');
}

fn push_optional(out: &mut String, value: Option<&str>) {
    match value {
        Some(value) => push_json_str(out, value),
        None => out.push_str("null"),
    }
}

fn push_finding(out: &mut String, finding: &ShieldFinding) {
    out.push('{');
    for (index, (key, value)) in [
        ("rule_id", finding.rule_id),
        ("code", finding.code),
        ("severity", finding.severity.as_str()),
        ("channel", finding.channel.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        if index > 0 {
            out.push(',');
        }
        push_key(out, key);
        push_json_str(out, value);
    }
    out.push(',');
    push_key(out, "part");
    push_optional(out, finding.part.as_deref());
    out.push(',');
    push_key(out, "locator");
    push_optional(out, finding.locator.as_deref());
    out.push(',');
    push_key(out, "byte_span");
    match finding.byte_span {
        Some((start, end)) => {
            let _ = write!(out, "[{start},{end}]");
        }
        None => out.push_str("null"),
    }
    for (key, value) in [
        ("snippet", &finding.snippet),
        ("message", &finding.message),
        ("fix", &finding.fix),
    ] {
        out.push(',');
        push_key(out, key);
        push_json_str(out, value);
    }
    out.push('}');
}

pub(super) fn json(report: &ShieldReport) -> String {
    let mut out = String::new();
    let _ = write!(out, "{{\"version\":{JSON_VERSION},");
    push_key(&mut out, "source");
    push_optional(&mut out, report.source_name());
    let _ = write!(
        out,
        ",\"format\":\"{}\",\"source_sha256\":\"{}\",\"verdict\":\"{}\",\"complete\":{},\"truncated\":{},\"findings\":[",
        report.format(),
        report.source_sha256(),
        report.verdict().as_str(),
        report.complete(),
        report.truncated()
    );
    for (index, finding) in report.findings().iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        push_finding(&mut out, finding);
    }
    out.push_str("]}\n");
    out
}

pub(super) fn sarif(report: &ShieldReport) -> String {
    let uri = report
        .source_name()
        .map_or_else(|| "stdin".to_owned(), file_uri_ref);
    let mut out = String::new();
    out.push('{');
    push_key(&mut out, "$schema");
    push_json_str(&mut out, SARIF_SCHEMA);
    out.push_str(",\"version\":\"2.1.0\",\"runs\":[{\"tool\":{\"driver\":{\"name\":\"weavon-shield\",\"version\":");
    push_json_str(&mut out, crate::WEAVON_VERSION);
    out.push_str(",\"informationUri\":\"https://weavon.org\",\"rules\":[");
    for (index, rule) in ALL.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"id\":");
        push_json_str(&mut out, rule.id());
        out.push_str(",\"shortDescription\":{\"text\":");
        push_json_str(&mut out, rule.subject());
        out.push_str("},\"help\":{\"text\":");
        push_json_str(&mut out, rule.fix());
        out.push_str("},\"properties\":{\"code\":");
        push_json_str(&mut out, rule.code());
        out.push_str(",\"channel\":");
        push_json_str(&mut out, rule.channel().as_str());
        out.push_str("}}");
    }
    out.push_str("]}},\"artifacts\":[{\"location\":{\"uri\":");
    push_json_str(&mut out, &uri);
    let _ = write!(
        out,
        "}},\"hashes\":{{\"sha-256\":\"{}\"}}}}],\"results\":[",
        report.source_sha256()
    );
    for (index, finding) in report.findings().iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        sarif_result(&mut out, finding, &uri);
    }
    let _ = writeln!(
        out,
        "],\"properties\":{{\"verdict\":\"{}\",\"complete\":{},\"truncated\":{},\"format\":\"{}\"}}}}]}}",
        report.verdict().as_str(),
        report.complete(),
        report.truncated(),
        report.format()
    );
    out
}

fn sarif_result(out: &mut String, finding: &ShieldFinding, uri: &str) {
    let rule_index = ALL
        .iter()
        .position(|rule| rule.id() == finding.rule_id)
        .unwrap_or_default();
    out.push_str("{\"ruleId\":");
    push_json_str(out, finding.rule_id);
    let _ = write!(
        out,
        ",\"ruleIndex\":{rule_index},\"level\":\"{}\",\"message\":{{\"text\":",
        finding.severity.sarif_level()
    );
    push_json_str(out, &finding.message);
    out.push_str("},\"locations\":[{\"physicalLocation\":{\"artifactLocation\":{\"uri\":");
    push_json_str(out, uri);
    out.push_str(",\"index\":0}");
    if let Some((start, end)) = finding.byte_span {
        let _ = write!(
            out,
            ",\"region\":{{\"byteOffset\":{start},\"byteLength\":{}}}",
            end.saturating_sub(start)
        );
    }
    out.push('}');
    if finding.part.is_some() || finding.locator.is_some() {
        out.push_str(",\"logicalLocations\":[{");
        let name = finding.part.as_deref().or(finding.locator.as_deref());
        push_key(out, "name");
        push_optional(out, name);
        if let Some(locator) = &finding.locator {
            out.push(',');
            push_key(out, "fullyQualifiedName");
            push_json_str(out, locator);
        }
        out.push_str(",\"kind\":\"element\"}]");
    }
    out.push_str("}],\"properties\":{");
    for (index, (key, value)) in [
        ("code", finding.code),
        ("severity", finding.severity.as_str()),
        ("channel", finding.channel.as_str()),
        ("snippet", finding.snippet.as_str()),
        ("fix", finding.fix.as_str()),
    ]
    .into_iter()
    .enumerate()
    {
        if index > 0 {
            out.push(',');
        }
        push_key(out, key);
        push_json_str(out, value);
    }
    out.push_str("}}");
}
