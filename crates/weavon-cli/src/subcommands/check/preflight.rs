use std::path::Path;

use crate::{CliResult, opt_err};
use weavon::ast::json::JsonWriter;
use weavon::ast::slicing::SliceExt as _;
use weavon::{Diagnostic, DiagnosticFormat, Error, FormatId, Result};
use weavon_pages::{Page, PixelRect, Rect, rect_to_pixels};

use super::super::document::{StagedOutputs, check_output_file};
use super::{
    Conversion, FailOn, Settings, convert, is_stdin, native_context, read_bytes, read_input,
    refuse_output_over_input,
};

mod inspect;
mod raster;

const DPI: f32 = 144.0;
const UNSUPPORTED: &str = "W_LAYOUT_UNSUPPORTED";

struct Finding {
    diagnostic: Diagnostic,
    address: String,
    page: u32,
    points: Rect,
    pixels: PixelRect,
}

impl Finding {
    fn new(page: &Page, rect: Rect, address: String, diagnostic: Diagnostic) -> CliResult<Self> {
        let size = page.boxes.display_size();
        let mut pixels = rect_to_pixels(rect, size, DPI).map_err(|_| limit())?;
        if pixels.width == 0 || pixels.height == 0 {
            let edge = |v: u32, extent: f32| {
                v.min(((extent * (DPI / 72.)).ceil() as u32).saturating_sub(1))
            };
            pixels.x = edge(pixels.x, size.0);
            pixels.y = edge(pixels.y, size.1);
            pixels.width = pixels.width.max(1);
            pixels.height = pixels.height.max(1);
        }
        Ok(Self {
            diagnostic,
            address,
            page: page.number.get(),
            points: page
                .boxes
                .display_to_pdf_transform()
                .transform_rect(rect)
                .ok_or_else(limit)?,
            pixels,
        })
    }

    fn pt(&self) -> [f32; 4] {
        let r = self.points;
        [r.x0(), r.y0(), r.width(), r.height()]
    }

    fn px(&self) -> [u32; 4] {
        let r = self.pixels;
        [r.x, r.y, r.width, r.height]
    }
}

fn json(findings: &[Finding]) -> String {
    let mut w = JsonWriter::new();
    w.array(|w| {
        for f in findings {
            w.item(|w| {
                w.object(|w| {
                    w.field_str("code", &f.diagnostic.code)
                        .field_str("severity", f.diagnostic.severity.as_str())
                        .field_str("message", &f.diagnostic.message)
                        .field_str("address", &f.address)
                        .field_u64("page", f.page.into());
                    w.field("bbox_pt", |w| {
                        w.array(|w| {
                            for value in f.pt() {
                                w.item_f64(value.into());
                            }
                        });
                    });
                    w.field("bbox_px", |w| {
                        w.array(|w| {
                            for value in f.px() {
                                w.item_u64(value.into());
                            }
                        });
                    });
                });
            });
        }
    });
    let mut text = w.into_string();
    text.push('\n');
    text
}

fn limit() -> weavon::error::BoxError {
    opt_err("The page or the preflight output exceeds the size limit.").into()
}

fn is_png(path: &str) -> bool {
    Path::new(path)
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
}

pub(crate) fn wants_png(settings: &Settings) -> bool {
    settings.native.overlay
        || settings.native.contact_sheet
        || settings.to.as_deref() == Some("png")
        || (settings.to.is_none() && settings.output_file.as_deref().is_some_and(is_png))
}

pub(crate) fn png(mut settings: Settings, mut inputs: Vec<String>) -> Result<i32> {
    let Some(path) = settings.output_file.take().filter(|path| is_png(path)) else {
        return Err(opt_err("Use -o FILE.png for PNG output."));
    };
    if inputs.len() > 1 || settings.to.as_deref().is_some_and(|to| to != "png") {
        return Err(opt_err("PNG output needs one input and a PNG target."));
    }
    let input = inputs.pop().unwrap_or_else(|| "-".to_owned());
    let findings = run(settings, input, None, Some(path), false)?;
    for f in findings {
        if f.diagnostic.code == UNSUPPORTED {
            super::super::document::note(&format!(
                "{} {} {}",
                UNSUPPORTED, f.address, f.diagnostic.message
            ));
        }
    }
    Ok(0)
}

#[inline(never)]
pub(super) fn check(
    mut settings: Settings,
    input: String,
    format: DiagnosticFormat,
    fail: FailOn,
    overlay: Option<String>,
) -> Result<i32> {
    if settings.to.as_ref().is_some_and(|to| *to != FormatId::Pdf)
        || settings.native.contact_sheet && overlay.is_none()
        || overlay.as_deref() == Some("")
    {
        return Err(opt_err(
            "Preflight checks PDF output. Give --overlay DIR_OR_PNG for a contact sheet.",
        ));
    }
    if let Some(path) = overlay.as_deref()
        && !is_png(path)
        && Path::new(path).extension().is_some()
        && !Path::new(path).is_dir()
    {
        return Err(crate::opt_err_fmt(format_args!(
            "--overlay takes a folder or a .png file, not {path}."
        )));
    }
    settings.native.overlay = overlay.is_some();
    let snapshot = (settings.sandbox && !is_stdin(Some(&input)))
        .then(|| read_input(&input, true))
        .transpose()?;
    let findings = run(settings, input, snapshot, overlay, true)?;
    if format == DiagnosticFormat::Json {
        let failed = findings
            .iter()
            .any(|f| fail.0 & FailOn::severity(&f.diagnostic) != 0);
        crate::write_stdout(json(&findings).as_bytes())?;
        return Ok(i32::from(failed));
    }
    let mut diagnostics = Vec::new();
    for f in findings {
        let text = format!(
            "{} on page {} at {:?} pt, {:?} px. {}",
            f.address,
            f.page,
            f.pt(),
            f.px(),
            f.diagnostic.message
        );
        let mut d = f.diagnostic;
        d.primary = None;
        d.message = text;
        diagnostics.push(d);
    }
    super::Report {
        diagnostics: Some((diagnostics, Default::default())),
        loss: None,
    }
    .write(format, fail)
}

fn run(
    mut settings: Settings,
    input: String,
    snapshot: Option<Vec<u8>>,
    output: Option<String>,
    check: bool,
) -> CliResult<Vec<Finding>> {
    let mut context = native_context();
    let pdf = settings.from.as_deref().map_or_else(
        || {
            Path::new(&input)
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case(FormatId::Pdf.as_str()))
        },
        |from| from == FormatId::Pdf,
    );
    let sheet = settings.native.contact_sheet;
    let overlay = settings.native.overlay;
    let mut conversion = if pdf {
        let bytes = match snapshot {
            Some(bytes) => bytes,
            None => read_bytes(Some(&input), &mut context)?,
        };
        Conversion {
            output: Some(bytes),
            ..Conversion::default()
        }
    } else {
        settings.to = Some(FormatId::Pdf.as_str().to_owned());
        convert(settings, input.clone(), snapshot)?
    };
    let bytes = conversion
        .output
        .take()
        .ok_or_else(|| opt_err("No PDF output."))?;
    let mut pages = weavon_pdf::extract_pdf_pages(&bytes, &context)?;
    if pages.page_count() == 0 {
        return Err(Error::Pdf("The PDF has no pages.".into()).into());
    }
    let output = output.map(|path| {
        if sheet && !is_png(&path) {
            weavon::ast::join_text!(path, "/contact-sheet.png")
        } else {
            path
        }
    });
    let needs = if check { "--overlay takes" } else { "-o takes" };
    if let Some(path) = &output {
        for number in 1..=if sheet { 1 } else { pages.page_count() } {
            let (png, sidecar) = files(path, number);
            for file in std::iter::once(&png).chain(overlay.then_some(&sidecar)) {
                refuse_output_over_input(&input, Some(file))?;
                if check && Path::new(file).symlink_metadata().is_ok() {
                    return Err(crate::opt_err_fmt(format_args!(
                        "{file} exists. Give --overlay a new name."
                    ))
                    .into());
                }
                check_output_file(file, needs)?;
            }
        }
    }
    let mut findings = Vec::new();
    let mut tiles = Vec::new();
    let scale = if sheet && output.is_some() {
        let size = pages.largest_size()?;
        raster::sheet_scale(pages.page_count(), size)?
    } else {
        1
    };
    let mut outputs = StagedOutputs::default();
    let mut remaining = context.limits.max_output_size.min(256 << 20);
    let mut warnings = 0;
    while let Some((page, substitutes)) = pages.next_for_preflight()? {
        let first = findings.len();
        let scene = raster::scene(&page, &mut pages, output.is_some(), &mut findings)?;
        if output.is_some() && !(scene.width > 0.0 && scene.height > 0.0) {
            return Err(Error::Pdf(
                format!(
                    "Page {} has no area, so preflight cannot draw it.",
                    page.number.get()
                )
                .into(),
            )
            .into());
        }
        if check || overlay {
            inspect::page(&page, &substitutes, &mut findings)?;
            inspect::source(
                &page,
                &mut conversion,
                page.number.get() as usize == pages.page_count(),
                &mut findings,
            )?;
            for warning in pages.diagnostics().at(warnings..) {
                inspect::whole(&page, warning.clone(), &mut findings)?;
            }
            warnings = pages.diagnostics().len();
        }
        if let Some(path) = &output {
            let local = findings.at(first..);
            let tile = raster::page(scene, if overlay { local } else { &[] }, scale)?;
            if sheet {
                remaining = remaining
                    .checked_sub(tile.data.len() as u64)
                    .ok_or_else(limit)?;
                tiles.push(tile);
            } else {
                save(
                    &mut outputs,
                    files(path, page.number.get() as usize),
                    &tile,
                    overlay.then_some(local),
                    needs,
                )?;
            }
        }
    }
    if sheet && let Some(path) = output {
        let image = raster::sheet(tiles, &mut findings, scale, overlay)?;
        save(
            &mut outputs,
            files(&path, 1),
            &image,
            overlay.then_some(&findings),
            needs,
        )?;
    }
    outputs.commit()?;
    Ok(findings)
}

fn files(path: &str, number: usize) -> (String, String) {
    let png = if !is_png(path) {
        weavon::ast::join_text!(path, "/page-", number, ".png")
    } else if number == 1 {
        path.to_owned()
    } else {
        weavon::ast::join_text!(path.at(..path.len() - 4), "-", number, ".png")
    };
    let sidecar = weavon::ast::join_text!(png, ".json");
    (png, sidecar)
}

fn save(
    outputs: &mut StagedOutputs,
    (png, sidecar): (String, String),
    image: &weavon_vector::Rgba8,
    findings: Option<&[Finding]>,
    needs: &str,
) -> CliResult<()> {
    let bytes = weavon_vector::encode_png(image).map_err(|_| limit())?;
    outputs.stage(&png, &bytes, needs)?;
    if let Some(items) = findings {
        outputs.stage(&sidecar, json(items).as_bytes(), needs)?;
    }
    Ok(())
}
