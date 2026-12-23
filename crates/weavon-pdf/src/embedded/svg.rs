use weavon_ast::SortCold as _;
use weavon_core::{Context, Diagnostic};
use weavon_font::{FontStack, paragraph_direction};
use weavon_vector::{
    Fill as VecFill, FontOutliner, GlyphOutliner, MAX_PDF_OPS_BYTES, Paint, PathSeg, PdfResources,
    PdfTextEmitter, PdfXObjectData, Stroke as VecStroke, TextAnchor, TextChunk, TextItem,
    emit_pdf_with_effects, parse_svg_with_effects,
};

use crate::{PdfResult as Result, pdf_err};

use super::image::{Form, Image, deflate};
use super::pdf::{PAGE_CANVAS, hex_content};
use weavon_typeset::display::DisplayList;
use weavon_typeset::font::{Font, Fonts, Rgb};
use weavon_typeset::layout::{draw_text_with_checkboxes, measure_text_with_checkboxes_dir};

const PLACEHOLDER: &str =
    "q 0.5 G 0.01 w 0.01 0.01 0.98 0.98 re S 0.01 0.01 m 0.99 0.99 l 0.01 0.99 m 0.99 0.01 l S Q\n";

pub(super) fn write_content_streams(
    images: &mut [Image],
    fonts: &mut Fonts,
    mut budget: usize,
    context: &mut Context,
) -> Result<()> {
    let outlines = Outlines::new(fonts);
    for image in images {
        let Some(Form::Svg {
            data,
            limits,
            source,
        }) = &image.form
        else {
            continue;
        };
        context.check_deadline()?;
        let mut ops = String::new();
        let mut text = SvgText {
            fonts,
            outlines: &outlines,
            has_pattern: false,
        };
        let keep_going = || context.check_deadline().is_ok();
        let emitted = parse_svg_with_effects(data, limits)
            .ok()
            .and_then(|(scene, _)| {
                emit_pdf_with_effects(&scene, &mut ops, Some(&mut text), budget, &keep_going)
                    .ok()
                    .map(|resources| (scene.width, scene.height, resources))
            });
        context.check_deadline()?;
        if emitted.is_some() && text.has_pattern {
            context.emit_diagnostic(pattern_text_warning(source));
        }
        let (width, height, mut resources) = match emitted {
            Some(emitted) => emitted,
            None => {
                budget = budget.saturating_sub(MAX_PDF_OPS_BYTES);
                context.emit_diagnostic(
                    Diagnostic::warning(
                        "W_PDF_IMAGE_FALLBACK",
                        weavon_ast::join_text!(
                            "The SVG image ",
                            source,
                            " exceeds the PDF content stream limit. The PDF shows a placeholder."
                        ),
                    )
                    .with_help("Simplify the SVG image, or convert it to PNG."),
                );
                ops.push_str(PLACEHOLDER);
                (1.0, 1.0, PdfResources::default())
            }
        };
        budget = resources
            .patterns
            .iter()
            .fold(budget.saturating_sub(ops.len()), |left, pattern| {
                left.saturating_sub(pattern.content.len())
            });
        for xobject in &mut resources.xobjects {
            context.check_deadline()?;
            budget = budget.saturating_sub(match &mut xobject.data {
                PdfXObjectData::Form(content) => content.len(),
                PdfXObjectData::Image(samples) => {
                    *samples = deflate(samples).map_err(|error| pdf_err(error.to_string()))?;
                    samples.len()
                }
            });
        }
        image.form = Some(Form::Vector {
            ops,
            width,
            height,
            resources,
        });
    }
    Ok(())
}

/// Writes the text of an SVG image with the embedded fonts.
struct SvgText<'a> {
    fonts: &'a mut Fonts,
    outlines: &'a Outlines,
    has_pattern: bool,
}

struct Outlines([FontStack; 3]);

impl Outlines {
    fn new(fonts: &Fonts) -> Self {
        Self(
            [(false, false), (true, false), (false, true)].map(|(bold, mono)| {
                let mut faces: Vec<_> = fonts.faces.iter().collect();
                faces.sort_cold_by_key(|face| (face.mono != mono, face.bold != bold));
                let mut stack = FontStack::new();
                for face in faces {
                    stack.push(face.data.clone());
                }
                stack
            }),
        )
    }

    fn of(&self, item: &TextItem) -> FontOutliner<'_> {
        let [regular, bold, mono] = &self.0;
        FontOutliner::new(match (is_mono(&item.font_family), item.bold) {
            (true, _) => mono,
            (false, true) => bold,
            (false, false) => regular,
        })
    }
}

impl GlyphOutliner for Outlines {
    fn outline_text(&self, item: &TextItem, sink: &mut Vec<PathSeg>) -> bool {
        self.of(item).outline_text(item, sink)
    }

    fn measure_text(&self, item: &TextItem) -> Option<f64> {
        self.of(item).measure_text(item)
    }
}

fn is_mono(font_family: &str) -> bool {
    let family = font_family.to_ascii_lowercase();
    [
        "mono",
        "courier",
        "consol",
        "menlo",
        "monaco",
        "cousine",
        "fira code",
        "firacode",
        "source code",
        "cascadia",
    ]
    .iter()
    .any(|word| family.contains(word))
}

fn pattern_text_warning(source: &str) -> Diagnostic {
    Diagnostic::warning(
        "W_SVG_FEATURE_UNSUPPORTED",
        weavon_ast::join_text!(
            "The SVG image ",
            source,
            " fills text with a pattern. The PDF shows the text in one color."
        ),
    )
    .with_help("Convert the text to paths, or convert the image to PNG.")
}

impl SvgText<'_> {
    fn resolve_rgb(&mut self, fill: Option<&VecFill>, stroke: Option<&VecStroke>) -> Option<Rgb> {
        let paint = fill
            .filter(|f| f.opacity > 0.0)
            .map(|f| &f.paint)
            .or_else(|| {
                stroke
                    .filter(|s| s.width > 0.0 && s.opacity > 0.0)
                    .map(|s| &s.paint)
            })?;
        self.has_pattern |= matches!(paint, Paint::Pattern(_));
        let color = paint.representative_color();
        if color.a == 0 {
            return None;
        }
        Some([color.r, color.g, color.b].map(|c| f64::from(c) / 255.0))
    }
}

impl PdfTextEmitter for SvgText<'_> {
    fn outliner(&self) -> Option<&dyn GlyphOutliner> {
        Some(self.outlines)
    }

    fn emit_text(&mut self, item: &TextItem, out: &mut String) -> bool {
        let size = item.font_size;
        if !(size.is_finite() && size > 0.0) {
            return false;
        }
        let Some(rgb) = self.resolve_rgb(item.fill.as_ref(), item.stroke.as_ref()) else {
            return true;
        };
        let font = Font::pick(item.bold, item.italic, is_mono(&item.font_family));
        let base_dir = paragraph_direction(&item.text);
        let width = measure_text_with_checkboxes_dir(self.fonts, &item.text, font, size, base_dir);
        let x = match item.anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => -width / 2.0,
            TextAnchor::End => -width,
        };
        let mut list = DisplayList::new(PAGE_CANVAS);
        draw_text_with_checkboxes(
            self.fonts,
            &mut list,
            &item.text,
            font,
            size,
            rgb,
            (x, 0.0),
            false,
            base_dir,
        );
        out.push_str(&hex_content(&list));
        true
    }

    fn emit_text_chunk(&mut self, chunk: &TextChunk, out: &mut String) -> bool {
        let mut prepared = Vec::with_capacity(chunk.spans.len());
        let mut total_width = 0.0;
        for span in &chunk.spans {
            let size = span.font_size;
            if !(size.is_finite() && size > 0.0) {
                return false;
            }
            let font = Font::pick(span.bold, span.italic, is_mono(&span.font_family));
            let base_dir = paragraph_direction(&span.text);
            let width =
                measure_text_with_checkboxes_dir(self.fonts, &span.text, font, size, base_dir);
            let rgb = self.resolve_rgb(span.fill.as_ref(), span.stroke.as_ref());
            total_width += span.dx + width;
            prepared.push((span, font, size, base_dir, width, rgb));
        }
        let mut pen_x = match chunk.anchor {
            TextAnchor::Start => 0.0,
            TextAnchor::Middle => -total_width / 2.0,
            TextAnchor::End => -total_width,
        };
        let mut list = DisplayList::new(PAGE_CANVAS);
        for (span, font, size, base_dir, width, rgb) in prepared {
            pen_x += span.dx;
            if let Some(rgb) = rgb {
                // Local PDF text space has Y growing upward, so SVG Y-down `y_offset` negates.
                draw_text_with_checkboxes(
                    self.fonts,
                    &mut list,
                    &span.text,
                    font,
                    size,
                    rgb,
                    (pen_x, -span.y_offset),
                    false,
                    base_dir,
                );
            }
            pen_x += width;
        }
        out.push_str(&hex_content(&list));
        true
    }
}
