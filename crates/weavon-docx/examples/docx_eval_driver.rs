//! Runs the DOCX cases of the Office edit gate through `weavon_docx::edit`,
//! and writes each edited file to `OUTPUTS/ID.docx`.
//!
//! Usage: `docx_eval_driver CORPUS OUTPUTS`. CORPUS is the folder that
//! `tools/evals/office_edit_corpus.py generate` writes. The program prints
//! one line for each refused case and a last line with the counts. Check
//! the outputs with `office_edit_corpus.py verify CORPUS OUTPUTS`. The PPTX
//! and XLSX cases go through the example `office_eval_driver` of
//! `weavon-office`.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use weavon_archive::zip::ArchiveLimits;
use weavon_ast::json::{JsonKind, parse_value};
use weavon_docx::edit::{EditTarget, ParaIdMatch, TextEdit, edit_docx_text, index_docx};

type Failure = String;

/// The nesting depth of `cases.json`.
const MAX_DEPTH: usize = 16;

struct Case<'t> {
    id: &'t str,
    op: &'t str,
    input: &'t str,
    output: &'t str,
    params: Vec<(&'t str, JsonKind<'t>)>,
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().collect();
    let (Some(corpus), Some(outputs)) = (args.get(1), args.get(2)) else {
        return Err("usage: docx_eval_driver CORPUS OUTPUTS".into());
    };
    let (corpus, outputs) = (PathBuf::from(corpus), PathBuf::from(outputs));
    let json = std::fs::read_to_string(corpus.join("cases.json"))?;
    let tape = parse_value(&json, MAX_DEPTH)?;
    std::fs::create_dir_all(&outputs)?;
    let mut out = std::io::stdout().lock();
    let (mut written, mut refused) = (0, 0);
    let records = tape
        .root()
        .entries()
        .find(|(key, _)| *key == "records")
        .map(|(_, records)| records);
    for record in records.iter().flat_map(|records| records.items()) {
        let case = read_case(record)?;
        if !case.op.starts_with("docx.") {
            continue;
        }
        match run(&case, &corpus.join(case.input)) {
            Ok(bytes) => {
                let name = case
                    .output
                    .rsplit_once('/')
                    .map_or(case.output, |(_, name)| name);
                std::fs::write(outputs.join(name), bytes)?;
                written += 1;
            }
            Err(failure) => {
                writeln!(out, "{} ({}): {failure}", case.id, case.op)?;
                refused += 1;
            }
        }
    }
    writeln!(out, "docx driver: {written} written, {refused} refused")?;
    Ok(())
}

fn read_case<'t>(record: weavon_ast::json::JsonValue<'t>) -> Result<Case<'t>, Failure> {
    let field = |name: &str| {
        record
            .entries()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value)
    };
    let string = |name: &str| {
        field(name)
            .and_then(|value| value.as_str())
            .ok_or_else(|| format!("the case has no field {name}"))
    };
    let input = field("inputs")
        .and_then(|inputs| inputs.items().next())
        .and_then(|first| first.entries().find(|(key, _)| *key == "path"))
        .and_then(|(_, path)| path.as_str())
        .ok_or("the case has no input")?;
    let params = field("params")
        .map(|params| {
            params
                .entries()
                .map(|(key, value)| (key, value.kind()))
                .collect()
        })
        .unwrap_or_default();
    Ok(Case {
        id: string("id")?,
        op: string("op")?,
        input,
        output: string("output")?,
        params,
    })
}

impl Case<'_> {
    fn param(&self, key: &str) -> Result<&str, Failure> {
        self.params
            .iter()
            .find_map(|(name, value)| match value {
                JsonKind::String(text) if *name == key => Some(*text),
                _ => None,
            })
            .ok_or_else(|| format!("the case has no text parameter {key}"))
    }
}

fn run(case: &Case<'_>, input: &Path) -> Result<Vec<u8>, Failure> {
    let bytes = std::fs::read(input).map_err(fault)?;
    let source = input.display().to_string();
    let limits = ArchiveLimits::default();
    match case.op {
        "docx.replace_text" => {
            let para_id = u32::from_str_radix(case.param("locator")?, 16).map_err(fault)?;
            let index = index_docx(&bytes, &source, limits).map_err(fault)?;
            let ParaIdMatch::Unique(paragraph) = index.para_id(para_id) else {
                return Err(format!("no one paragraph has the paraId {para_id:08X}"));
            };
            let target = EditTarget::ParaId {
                para_id,
                expect_text_sha256: paragraph.text_sha256,
            };
            let edit = TextEdit::new(target, case.param("old")?, case.param("new")?);
            edit_docx_text(&bytes, &source, &edit, limits)
                .map(|output| output.bytes)
                .map_err(fault)
        }
        _ => Err("the engine has no operation for this case".to_owned()),
    }
}

fn fault(error: impl std::fmt::Display) -> Failure {
    error.to_string()
}
