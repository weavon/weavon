#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ops::Range;

use serde::{Deserialize, Serialize};
use weavon::document_tools::{AddressedDocument, revision};
use weavon_core::locator::{BlockNo, Locator, Part};
use weavon_core::revision::{AddressMove, EditChange, Receipt, Sha256Digest};
use weavon_core::{CompatMode, Context, FormatId};

use crate::api::{Failure, invalid, parse};
use crate::session::Session;

#[cfg(feature = "editor")]
mod office;

#[derive(Deserialize)]
pub(in crate::api) struct Negotiation {
    pub(in crate::api) protocol: Option<Protocol>,
}

#[derive(Deserialize)]
pub(in crate::api) enum Protocol {
    #[serde(rename = "editor.v1")]
    V1,
}

#[derive(Deserialize)]
struct Request {
    #[serde(rename = "protocol")]
    _protocol: Protocol,
    source: String,
    from: String,
    #[serde(flatten)]
    action: Action,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "lowercase", deny_unknown_fields)]
enum Action {
    Open {
        #[serde(default)]
        offset: usize,
    },
    Apply {
        address: String,
        expect_sha256: String,
        new: String,
        kind: Option<String>,
    },
}

#[derive(Serialize)]
struct Row {
    address: String,
    text: String,
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    display: Option<String>,
}

struct View {
    offset: usize,
    count: usize,
    rows: Vec<Row>,
}

impl View {
    fn push(&mut self, row: impl FnOnce() -> Result<Row, Failure>) -> Result<(), Failure> {
        if self.count >= self.offset && self.rows.len() < 32 {
            self.rows.push(row()?);
        }
        self.count += 1;
        Ok(())
    }
}

#[derive(Serialize)]
struct Delta {
    address: String,
    before: String,
    after: String,
}

struct Change {
    bytes: Vec<u8>,
    receipt: Receipt,
    deltas: Vec<Delta>,
}

struct BoundedJson {
    bytes: Vec<u8>,
    limit: usize,
}

impl std::io::Write for BoundedJson {
    fn write(&mut self, input: &[u8]) -> std::io::Result<usize> {
        if input.len() > self.limit - self.bytes.len() {
            return Err(std::io::Error::other(
                "The editor result exceeds the output limit.",
            ));
        }
        let needed = self.bytes.len() + input.len();
        if needed > self.bytes.capacity() {
            let next = needed.max(self.bytes.capacity() * 2).min(self.limit);
            self.bytes.reserve_exact(next - self.bytes.len());
        }
        self.bytes.extend_from_slice(input);
        Ok(input.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn encode(value: &impl Serialize, limit: usize) -> Result<Vec<u8>, Failure> {
    let mut out = BoundedJson {
        bytes: Vec::new(),
        limit,
    };
    serde_json::to_writer(&mut out, value).map_err(|e| invalid(e.to_string()))?;
    Ok(out.bytes)
}

fn frame(header: String, mut body: Vec<u8>, limit: usize) -> Result<Vec<u8>, Failure> {
    let total = 12usize
        .checked_add(header.len())
        .and_then(|size| size.checked_add(body.len()));
    let Some(total) = total.filter(|&size| size <= limit) else {
        return Err(invalid("The editor result exceeds the output limit."));
    };
    if !(1..=4096).contains(&header.len()) {
        return Err(invalid("The editor receipt exceeds the header limit."));
    }
    let len = body.len();
    let prefix = total - len;
    body.reserve_exact(prefix);
    body.resize(total, 0);
    body.copy_within(..len, prefix);
    body[..4].copy_from_slice(&(header.len() as u32).to_le_bytes());
    body[4..12].copy_from_slice(&(len as u64).to_le_bytes());
    body[12..prefix].copy_from_slice(header.as_bytes());
    Ok(body)
}

pub(in crate::api) fn editor(
    request: &[u8],
    session: &mut Session,
    limit: usize,
) -> Result<Vec<u8>, Failure> {
    let Request {
        source,
        from,
        action,
        ..
    } = parse(request)?;
    let input = session.editor_input().map_err(invalid)?;
    let mut context = session.context(CompatMode::Native, None, BTreeMap::new());
    context.check_deadline()?;
    let digest = Sha256Digest::of(&input);
    let document = Document {
        input: &input,
        source: &source,
        from: FormatId::from_name(&from).ok_or_else(|| invalid("Unknown editor format."))?,
    };
    match action {
        Action::Open { offset } => {
            let mut view = View {
                offset,
                count: 0,
                rows: Vec::new(),
            };
            document.open(&mut view, &mut context)?;
            context.check_deadline()?;
            let header = format!(
                r#"{{"protocol":"editor.v1","revision":"{digest}","total":{}}}"#,
                view.count
            );
            let body = encode(&view.rows, limit.saturating_sub(12 + header.len()))?;
            frame(header, body, limit)
        }
        Action::Apply {
            address,
            expect_sha256,
            new,
            kind,
        } => {
            let locator: Locator = address
                .parse()
                .map_err(|_| invalid("Invalid document address."))?;
            if locator.path() != source || expect_sha256.parse() != Ok(digest) {
                return Err(stale());
            }
            let changed = document.apply(&locator, new, kind.as_deref(), &mut context)?;
            context.check_deadline()?;
            let receipt = changed.receipt.to_json();
            let deltas = String::from_utf8(encode(&changed.deltas, 4096)?)
                .map_err(|e| invalid(e.to_string()))?;
            let header = format!(
                r#"{{"protocol":"editor.v1","receipt":{},"formula_deltas":{deltas}}}"#,
                receipt.trim_end()
            );
            frame(header, changed.bytes, limit)
        }
    }
}

fn stale() -> Failure {
    invalid("E_ADDRESS_STALE The document or selection has changed.")
}

struct Document<'a> {
    input: &'a [u8],
    source: &'a str,
    from: FormatId,
}

impl Document<'_> {
    fn line(&self, number: usize) -> Result<Locator, Failure> {
        let block = BlockNo::new(number.try_into().map_err(|_| stale())?).ok_or_else(stale)?;
        Locator::new(self.source, Part::DocBlock { block }).map_err(|e| invalid(e.to_string()))
    }

    fn markdown(&self, bytes: &[u8], context: &mut Context) -> Result<AddressedDocument, Failure> {
        Ok(AddressedDocument::read(
            bytes,
            Some(self.source),
            Some(self.from.as_str()),
            false,
            false,
            context,
        )?)
    }

    fn text(&self) -> Result<&str, Failure> {
        std::str::from_utf8(self.input)
            .ok()
            .filter(|s| !s.contains('\0'))
            .ok_or_else(|| invalid("Open a UTF-8 text document."))
    }

    fn open(&self, view: &mut View, context: &mut Context) -> Result<(), Failure> {
        match self.from {
            FormatId::Plain => {
                let text = self.text()?;
                for (i, range) in lines(text).enumerate() {
                    view.push(|| {
                        Ok(Row {
                            address: self.line(i + 1)?.to_string(),
                            text: text[range].into(),
                            kind: "text",
                            display: None,
                        })
                    })?;
                }
            }
            FormatId::Markdown | FormatId::Gfm => {
                let text = self.text()?;
                let doc = self.markdown(self.input, context)?;
                for i in 0..doc.document().blocks.len() {
                    if doc.block_range(i).is_none() {
                        continue;
                    }
                    view.push(|| {
                        let address = doc.address(i).ok_or_else(stale)?;
                        let range = super::source_range(&doc, &address, text)?;
                        Ok(Row {
                            address,
                            text: text.get(range).ok_or_else(stale)?.into(),
                            kind: "text",
                            display: None,
                        })
                    })?;
                }
            }
            #[cfg(feature = "editor")]
            FormatId::Docx | FormatId::Pptx | FormatId::Xlsx => self.open_office(view, context)?,
            _ => return Err(invalid("This editor cannot open that format.")),
        }
        Ok(())
    }

    fn apply(
        &self,
        at: &Locator,
        new: String,
        kind: Option<&str>,
        context: &mut Context,
    ) -> Result<Change, Failure> {
        if self.from != FormatId::Xlsx && kind.is_some_and(|k| k != "text") {
            return Err(invalid("Only spreadsheet cells have a value type."));
        }
        match self.from {
            FormatId::Plain => {
                let text = self.text()?;
                let Part::DocBlock { block } = at.part() else {
                    return Err(stale());
                };
                let range = lines(text)
                    .nth(block.get() as usize - 1)
                    .ok_or_else(stale)?;
                let bytes = replace(text, range.clone(), &new, context)?;
                let mut receipt = Receipt::new(
                    revision(self.source, self.input),
                    revision(self.source, &bytes),
                );
                receipt.changes.push(EditChange::Replaced {
                    locator: at.clone(),
                    before: Sha256Digest::of(text[range].as_bytes()),
                    after: Sha256Digest::of(new.as_bytes()),
                });
                let added = new.matches('\n').count();
                if added > 0 {
                    let start = block.get() as usize + 1;
                    for line in start..=lines(text).count() {
                        if receipt.moves.len() >= 128 {
                            return Err(invalid("The editor receipt exceeds the header limit."));
                        }
                        receipt
                            .moves
                            .push(AddressMove::new(self.line(line)?, self.line(line + added)?));
                    }
                }
                Ok(Change {
                    bytes,
                    receipt,
                    deltas: Vec::new(),
                })
            }
            FormatId::Markdown | FormatId::Gfm => {
                let text = self.text()?;
                let before = self.markdown(self.input, context)?;
                let range = super::source_range(&before, &at.to_string(), text)?;
                let bytes = replace(text, range, &new, context)?;
                let after = self.markdown(&bytes, context)?;
                Ok(Change {
                    bytes,
                    receipt: super::receipt(&before, &after),
                    deltas: Vec::new(),
                })
            }
            #[cfg(feature = "editor")]
            FormatId::Docx | FormatId::Pptx | FormatId::Xlsx => {
                self.apply_office(at, new, kind, context)
            }
            _ => Err(invalid("This editor cannot edit that format.")),
        }
    }
}

fn lines(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = if text.starts_with('\u{feff}') { 3 } else { 0 };
    text[start..].split('\n').map(move |line| {
        let end = start + line.strip_suffix('\r').unwrap_or(line).len();
        let range = start..end;
        start += line.len() + 1;
        range
    })
}

fn replace(
    text: &str,
    range: Range<usize>,
    new: &str,
    context: &Context,
) -> Result<Vec<u8>, Failure> {
    if text.get(range.clone()).is_none() || new.contains('\0') {
        return Err(stale());
    }
    let len = (text.len() - range.len())
        .checked_add(new.len())
        .ok_or_else(|| invalid("The result is too large."))?;
    if len as u64 > context.limits.max_output_size {
        return Err(invalid("The result exceeds the output limit."));
    }
    let mut output = Vec::with_capacity((len + 4108).min(crate::api::MAX_OUTPUT_BYTES));
    output.extend_from_slice(&text.as_bytes()[..range.start]);
    output.extend_from_slice(new.as_bytes());
    output.extend_from_slice(&text.as_bytes()[range.end..]);
    Ok(output)
}
