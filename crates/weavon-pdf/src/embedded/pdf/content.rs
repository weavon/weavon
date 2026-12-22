use super::*;
use weavon_typeset::display::{
    Artifact, Canvas, Cap, DisplayList, DrawOp, Gap, Join, Origin, PaintOp, Path, Point, Rect,
    RunText, Saved, Segment, Shape, Symbol, TextObject, TextRun, Turn, WritingMode,
};
use weavon_typeset::font::FontId;

pub(in super::super) const PAGE_CANVAS: Canvas = Canvas {
    mode: WritingMode::HorizontalTb,
    write: write_op,
};

pub(super) fn subset_content(list: &DisplayList, maps: &GlyphMaps) -> String {
    remap_glyphs(&list.output(), maps)
}

fn write_op(out: &mut String, op: &DrawOp, mode: WritingMode) {
    match op {
        DrawOp::BeginTagged { tag, mcid } => {
            push_parts(out, &["/", tag, " <</MCID "]);
            push_u64(out, *mcid as u64);
            out.push_str(">> BDC\n");
        }
        DrawOp::BeginArtifact(kind) => out.push_str(match kind {
            Artifact::Layout => "/Artifact BMC\n",
            Artifact::Header => "/Artifact <</Type /Pagination /Subtype /Header>> BDC\n",
            Artifact::Footer => "/Artifact <</Type /Pagination /Subtype /Footer>> BDC\n",
            Artifact::Background => "/Artifact <</Type /Background>> BDC\n",
        }),
        DrawOp::BeginActual(text) => begin_actual(out, text),
        DrawOp::End => out.push_str("EMC\n"),
        DrawOp::Save(state) => {
            out.push('q');
            match state {
                Saved::Unchanged => out.push('\n'),
                Saved::Shift(distance) => {
                    let [x, y] = match mode {
                        WritingMode::HorizontalTb => [*distance, 0.0],
                        WritingMode::VerticalRl { .. } => [0.0, -distance],
                    };
                    out.push(' ');
                    push_op(out, &[1.0, 0.0, 0.0, 1.0, x, y], "cm\n");
                }
                Saved::Cap(cap) => {
                    out.push(' ');
                    push_op(out, &[cap_style(*cap)], "J\n");
                }
                Saved::Clip(rect) => {
                    out.push(' ');
                    push_op(out, &paper_rect(mode, rect), "re W n\n");
                }
            }
        }
        DrawOp::Restore => out.push_str("Q\n"),
        DrawOp::PaperTransform([a, b, c, d, x, y]) => {
            for factor in [a, b, c, d] {
                push_factor(out, *factor);
            }
            push_op(out, &[*x, *y], "cm\n");
        }
        DrawOp::Fade => push_parts(out, &["/", WATERMARK_GS_NAME, " gs\n"]),
        DrawOp::ScaleText(percent) => push_op(out, &[*percent], "Tz\n"),
        DrawOp::Path(path) => {
            write_path(out, path, mode);
            out.push('\n');
        }
        DrawOp::Symbol(symbol) => write_symbol(out, symbol, mode),
        DrawOp::Image { index, rect } => {
            let [x, y, w, h] = paper_rect(mode, rect);
            out.push_str("q ");
            push_op(out, &[w, 0.0, 0.0, h, x, y], "cm ");
            push_image_name(out, *index);
            out.push_str(" Do Q\n");
        }
        DrawOp::Text(text) => write_text(out, text, mode),
        DrawOp::List(list) => out.push_str(&list.output()),
    }
}

pub(super) fn push_image_name(out: &mut String, index: usize) {
    out.push_str("/Im");
    push_u64(out, index as u64 + 1);
}

/// Returns the position on the paper, from its left and bottom edges.
fn paper_point(mode: WritingMode, point: &Point) -> [f64; 2] {
    match mode {
        WritingMode::HorizontalTb => [point.inline, point.block_from_end],
        WritingMode::VerticalRl { inline_size } => {
            [point.block_from_end, inline_size - point.inline]
        }
    }
}

fn paper_rect(mode: WritingMode, rect: &Rect) -> [f64; 4] {
    let [x, y] = paper_point(mode, &rect.origin);
    match mode {
        WritingMode::HorizontalTb => [x, y, rect.inline_size, rect.block_size],
        WritingMode::VerticalRl { .. } => {
            [x, y - rect.inline_size, rect.block_size, rect.inline_size]
        }
    }
}

fn write_text_matrix(
    out: &mut String,
    mode: WritingMode,
    turn: Turn,
    [inline_scale, skew, block_scale]: [f64; 3],
    at: &Point,
) {
    let [a, b, c, d] = match (mode, turn) {
        (WritingMode::VerticalRl { .. }, Turn::Upright { width }) => [width, 0.0, 0.0, 1.0],
        (WritingMode::VerticalRl { .. }, Turn::Inline) => [0.0, -inline_scale, block_scale, -skew],
        (WritingMode::HorizontalTb, _) => [inline_scale, 0.0, skew, block_scale],
    };
    let [x, y] = paper_point(mode, at);
    push_op(out, &[a, b, c, d, x, y], "Tm ");
}

fn write_path(out: &mut String, path: &Path, mode: WritingMode) {
    let pen = &path.pen;
    if let Some(color) = &pen.stroke {
        push_op(out, color, "RG ");
    }
    if let Some(color) = &pen.fill {
        push_op(out, color, "rg ");
    }
    if let Some(width) = pen.width {
        push_op(out, &[width], "w ");
    }
    if let Some(cap) = pen.cap {
        push_op(out, &[cap_style(cap)], "J ");
    }
    if let Some(join) = pen.join {
        push_op(out, &[join_style(join)], "j ");
    }
    match &path.shape {
        Shape::Rect(rect) => push_op(out, &paper_rect(mode, rect), "re "),
        Shape::Segments(segments) => {
            for segment in segments {
                match segment {
                    Segment::Move(to) => push_op(out, &paper_point(mode, to), "m "),
                    Segment::Line(to) => push_op(out, &paper_point(mode, to), "l "),
                    Segment::Curve(first, second, to) => {
                        let [x1, y1] = paper_point(mode, first);
                        let [x2, y2] = paper_point(mode, second);
                        let [x, y] = paper_point(mode, to);
                        push_op(out, &[x1, y1, x2, y2, x, y], "c ");
                    }
                    Segment::Close => out.push_str("h "),
                }
            }
        }
    }
    out.push(match path.paint {
        PaintOp::Fill => 'f',
        PaintOp::Stroke => 'S',
        PaintOp::CloseStroke => 's',
    });
}

fn cap_style(cap: Cap) -> f64 {
    match cap {
        Cap::Butt => 0.0,
        Cap::Round => 1.0,
        Cap::Square => 2.0,
    }
}

fn join_style(join: Join) -> f64 {
    match join {
        Join::Miter => 0.0,
        Join::Round => 1.0,
    }
}

fn write_symbol(out: &mut String, symbol: &Symbol, mode: WritingMode) {
    out.push_str("q ");
    if let Some(actual) = symbol.actual {
        begin_actual(out, actual);
    }
    for path in &symbol.paths {
        write_path(out, path, mode);
        out.push(' ');
    }
    if symbol.actual.is_none() {
        out.push('Q');
    }
    if let Some(glyph) = &symbol.glyph {
        out.push_str(if symbol.actual.is_none() { " " } else { "" });
        out.push_str("BT 3 Tr ");
        push_font(out, glyph.font, glyph.size);
        let scales = [glyph.inline_scale, 0.0, 1.0];
        write_text_matrix(out, mode, Turn::Inline, scales, &glyph.at);
        out.push('<');
        push_glyph(out, glyph.font, glyph.glyph, b"0123456789abcdef");
        out.push_str("> Tj ");
        // Poppler reads the place of an `/ActualText` span at its end, so the
        // text state must stay until the caller ends the span.
        out.push_str(if symbol.actual.is_none() {
            "0 Tr ET"
        } else {
            "ET "
        });
    }
    if symbol.actual.is_some() {
        out.push_str("EMC Q");
    }
    out.push('\n');
}

fn write_text(out: &mut String, text: &TextObject, mode: WritingMode) {
    if text.bold_width.is_some() {
        out.push_str("q ");
    }
    out.push_str("BT ");
    push_op(out, &text.color, "rg ");
    if let Some(width) = text.bold_width {
        push_op(out, &text.color, "RG ");
        push_op(out, &[width], "w ");
    }
    match &text.origin {
        Some(Origin {
            at,
            skew,
            block_scale,
            ..
        }) if mode == WritingMode::HorizontalTb
            && *skew == 0.0
            && (block_scale - 1.0).abs() <= 1e-6 =>
        {
            push_op(out, &paper_point(mode, at), "Td ");
        }
        Some(origin) => write_origin(out, origin, mode),
        None => {}
    }
    if let Some(actual) = &text.actual {
        begin_actual(out, actual);
    }
    let (mut bold, mut rise, mut spanned) = (false, 0.0, false);
    let mut font = None;
    for run in &text.runs {
        if spanned && run.text != RunText::Joined {
            out.push_str("EMC ");
            spanned = false;
        }
        if let Some(origin) = &run.origin {
            write_origin(out, origin, mode);
        }
        if run.bold != bold {
            out.push_str(if run.bold { "2 Tr " } else { "0 Tr " });
            bold = run.bold;
        }
        if let RunText::Actual(actual) = &run.text {
            begin_actual(out, actual);
            spanned = true;
        }
        if font.replace((run.font, run.size)) != Some((run.font, run.size)) {
            push_font(out, run.font, run.size);
        }
        if run.rise != rise {
            push_op(out, &[run.rise], "Ts ");
            rise = run.rise;
        }
        if let Some(spacing) = run.letter_spacing {
            push_letter_spacing(out, spacing * forward(run.font));
            out.push_str(" Tc ");
        }
        write_glyphs(out, run);
        if run.letter_spacing.is_some() {
            out.push_str("0 Tc ");
        }
    }
    if spanned {
        out.push_str("EMC ");
    }
    if rise != 0.0 {
        out.push_str("0 Ts ");
    }
    if text.actual.is_some() {
        out.push_str("EMC ");
    }
    out.push_str("ET");
    if text.bold_width.is_some() {
        out.push_str(" Q");
    }
    out.push('\n');
}

fn write_origin(out: &mut String, origin: &Origin, mode: WritingMode) {
    write_text_matrix(
        out,
        mode,
        origin.turn,
        [1.0, origin.skew, origin.block_scale],
        &origin.at,
    );
}

/// The direction of the text along the axis of its font. The axis of an
/// upright font goes up.
fn forward(font: FontId) -> f64 {
    match font {
        FontId::Upright(_) => -1.0,
        FontId::Program(_) | FontId::Pictures(_) => 1.0,
    }
}

fn write_glyphs(out: &mut String, run: &TextRun) {
    let adjust = |gap: &Gap| (f64::from(gap.adjust) * forward(run.font)) as i64;
    let mut gaps = run.gaps.iter().peekable();
    out.push_str(if run.gaps.is_empty() { "<" } else { "[<" });
    for (index, &glyph) in run.glyphs.iter().enumerate() {
        if let Some(gap) = gaps.next_if(|gap| gap.glyphs_before == index) {
            out.push_str("> ");
            if gap.adjust != 0 {
                push_i64(out, adjust(gap));
                out.push(' ');
            }
            out.push('<');
        }
        push_glyph(out, run.font, glyph, b"0123456789ABCDEF");
    }
    out.push('>');
    if let Some(gap) = gaps.next().filter(|gap| gap.adjust != 0) {
        out.push(' ');
        push_i64(out, adjust(gap));
    }
    out.push_str(if run.gaps.is_empty() { " Tj " } else { "] TJ " });
}

fn begin_actual(out: &mut String, text: &str) {
    push_parts(
        out,
        &["/Span << /ActualText ", &text_string(text), " >> BDC "],
    );
}

pub(super) fn push_font_name(out: &mut String, font: FontId) {
    let (kind, number) = match font {
        FontId::Program(number) => ('F', number),
        FontId::Upright(number) => ('V', number),
        FontId::Pictures(number) => ('P', number),
    };
    out.push(kind);
    push_u64(out, number as u64);
}

fn push_font(out: &mut String, font: FontId, size: f64) {
    out.push('/');
    push_font_name(out, font);
    out.push(' ');
    push_op(out, &[size], "Tf ");
}

/// Writes a glyph code with the length that [`FontId`] tells.
fn push_glyph(out: &mut String, font: FontId, glyph: u16, digits: &[u8; 16]) {
    let hex = [12, 8, 4, 0].map(|shift| digits[usize::from(glyph >> shift & 0xF)]);
    let [_, _, low @ ..] = &hex;
    let code = match font {
        FontId::Program(_) | FontId::Upright(_) => &hex[..],
        FontId::Pictures(_) => &low[..],
    };
    out.push_str(std::str::from_utf8(code).unwrap_or_default());
}

#[inline(never)]
fn push_op(out: &mut String, numbers: &[f64], operator: &str) {
    for &number in numbers {
        push_num(out, number);
        out.push(' ');
    }
    out.push_str(operator);
}

fn push_factor(out: &mut String, factor: f64) {
    if factor.fract() == 0.0 {
        push_num(out, factor);
    } else {
        let _ = write!(out, "{factor:.6}");
    }
    out.push(' ');
}

fn push_letter_spacing(out: &mut String, value: f64) {
    let scaled = (value * 10_000.0).round() as i64;
    if scaled < 0 {
        out.push('-');
    }
    push_u64(out, scaled.unsigned_abs() / 10_000);
    let mut rest = scaled.unsigned_abs() % 10_000;
    if rest != 0 {
        out.push('.');
    }
    while rest != 0 {
        out.push(char::from(b'0' + (rest / 1000) as u8));
        rest = rest % 1000 * 10;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weavon_typeset::display::Pen;

    const VERTICAL: WritingMode = WritingMode::VerticalRl { inline_size: 800.0 };

    fn written(mode: WritingMode, op: DrawOp) -> String {
        let mut list = DisplayList::new(Canvas {
            mode,
            ..PAGE_CANVAS
        });
        list.push(op);
        list.output()
    }

    fn text(origin: Origin, gaps: Vec<Gap>) -> DrawOp {
        DrawOp::Text(TextObject {
            color: [0.0, 0.5, 1.0],
            bold_width: None,
            origin: Some(origin),
            actual: None,
            runs: vec![TextRun {
                font: FontId::Program(7),
                size: 11.0,
                bold: false,
                origin: None,
                letter_spacing: None,
                rise: 0.0,
                text: RunText::Glyphs,
                glyphs: vec![1, 0xAB],
                gaps,
            }],
        })
    }

    fn upright() -> Origin {
        Origin {
            at: (72.0, 700.25).into(),
            turn: Turn::Inline,
            skew: 0.0,
            block_scale: 1.0,
        }
    }

    #[test]
    fn a_vertical_page_turns_the_lines_and_keeps_images_upright() {
        let at = |x: f64, y: f64| Point::from((x, y));
        let line = DrawOp::Path(Path {
            pen: Pen::stroke([0.0; 3], 1.0),
            shape: Shape::Segments(vec![
                Segment::Move(at(10.0, 500.0)),
                Segment::Line(at(60.0, 500.0)),
            ]),
            paint: PaintOp::Stroke,
        });
        let image = DrawOp::Image {
            index: 0,
            rect: [10.0, 500.0, 30.0, 20.0].into(),
        };
        let cases = [
            (
                line,
                "0 0 0 RG 1 w 10 500 m 60 500 l S\n",
                "0 0 0 RG 1 w 500 790 m 500 740 l S\n",
            ),
            (
                image,
                "q 30 0 0 20 10 500 cm /Im1 Do Q\n",
                "q 20 0 0 30 500 760 cm /Im1 Do Q\n",
            ),
            (
                DrawOp::Save(Saved::Shift(40.0)),
                "q 1 0 0 1 40 0 cm\n",
                "q 1 0 0 1 0 -40 cm\n",
            ),
            (
                text(upright(), Vec::new()),
                "BT 0 0.5 1 rg 72 700.25 Td /F7 11 Tf <000100AB> Tj ET\n",
                "BT 0 0.5 1 rg 0 -1 1 0 700.25 728 Tm /F7 11 Tf <000100AB> Tj ET\n",
            ),
        ];
        for (op, horizontal, vertical) in cases {
            assert_eq!(written(WritingMode::HorizontalTb, op.clone()), horizontal);
            assert_eq!(written(VERTICAL, op), vertical);
        }
    }

    #[test]
    fn a_gap_splits_the_glyph_string() {
        let gap = |glyphs_before: usize, adjust: i32| {
            vec![Gap {
                glyphs_before,
                adjust,
            }]
        };
        let cases = [
            (Vec::new(), "<000100AB> Tj"),
            (gap(1, -80), "[<0001> -80 <00AB>] TJ"),
            (gap(1, 0), "[<0001> <00AB>] TJ"),
            (gap(2, -80), "[<000100AB> -80] TJ"),
        ];
        for (gaps, expected) in cases {
            assert_eq!(
                written(WritingMode::HorizontalTb, text(upright(), gaps)),
                format!("BT 0 0.5 1 rg 72 700.25 Td /F7 11 Tf {expected} ET\n")
            );
        }
    }

    #[test]
    fn a_factor_and_a_letter_spacing_keep_more_decimals_than_a_position() {
        let turn = std::f64::consts::FRAC_1_SQRT_2;
        assert_eq!(
            written(
                WritingMode::HorizontalTb,
                DrawOp::PaperTransform([turn, -1.0, 0.1, 0.0, turn, 1.0])
            ),
            "0.707107 -1 0.100000 0 0.71 1 cm\n"
        );
        for (value, expected) in [
            (0.0, "0"),
            (-0.00004, "0"),
            (0.0001, "0.0001"),
            (-1.25, "-1.25"),
            (12.340_56, "12.3406"),
            (3.0, "3"),
        ] {
            let mut out = String::new();
            push_letter_spacing(&mut out, value);
            assert_eq!(out, expected, "{value}");
        }
    }
}
