use super::{Detail, GLYPHS, INJECTION, Predicate, Report};
use crate::Result;
use weavon::{Diagnostic, DiagnosticFormat, Error, SourceMap, ast::json::JsonWriter};

pub(super) fn checks(
    stages: &crate::companion::pdf::Stages,
    checks: u8,
    pdf_input: bool,
    bytes: &[u8],
    diagnostics: &mut Vec<Diagnostic>,
    details: &mut Vec<Detail>,
) -> Result<(i32, Option<String>)> {
    if !pdf_input || checks & (INJECTION | GLYPHS) == 0 {
        return Ok((0, None));
    }
    let issues = stages.inspect(&weavon::byte_source::SliceSource(bytes));
    let code = if issues.is_empty() {
        0
    } else {
        Predicate::Incomplete.status()
    };
    for issue in issues {
        diagnostics.push(Diagnostic::error("W_PDF_STREAM_SKIPPED", issue));
    }
    if stages.refused() {
        return Err(crate::companion::missing(
            weavon_companion_ipc::protocol::Peer::Press,
            "/BrotliDecode. ",
        ));
    }
    if checks & GLYPHS == 0 {
        return Ok((code, None));
    }
    let pins = stages.proof_pins()?;
    if code != 0 {
        return Ok((code, None));
    }
    let (evidence, json) = match stages.glyphs(bytes, pins) {
        Ok(result) => result,
        Err(_) => {
            diagnostics.push(Diagnostic::error(
                "E_GLYPH_EVIDENCE",
                "The glyph evidence did not pass verification.",
            ));
            return Ok((Predicate::Incomplete.status(), None));
        }
    };
    let digest = weavon::shared::sha256_hex(json.as_bytes());
    for (rule, occurrence) in evidence.findings {
        diagnostics.push(Diagnostic::error(
            "E_GLYPH_MAPPING",
            weavon_data::concat4(&rule, " at ", &occurrence, "."),
        ));
    }
    details.push(Detail {
        name: "glyphs",
        json,
        text: format!(
            "Checked {} of {} glyph occurrences.\n",
            evidence.covered, evidence.total
        ),
    });
    Ok((0, Some(digest)))
}

pub(super) fn refusal(
    error: &Error,
    mut diagnostics: Vec<Diagnostic>,
    sources: SourceMap,
    format: DiagnosticFormat,
) -> Result<(i32, String)> {
    let text = error.to_string();
    let record = error.record(&text, None);
    diagnostics.push(Diagnostic::error(record.code, &text));
    let report = Report {
        diagnostics: Some((diagnostics, sources)),
        loss: None,
    };
    let mut output = report.findings(format).unwrap_or_default();
    if format == DiagnosticFormat::Json {
        let mut out = JsonWriter::new();
        out.object(|out| {
            record.write_fields(out);
            out.field_raw("findings", output.trim_end());
        });
        output = out.into_string();
        output.push('\n');
    }
    Ok((4, output))
}
