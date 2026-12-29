use super::*;
use weavon_office_metrics as metrics;
use weavon_office_pagination as pages;

fn bounds(scene: &SceneDoc, run: &RunFormat) -> metrics::LineBox {
    let size = points(run.size.get()).clamp(1.0, MAX_SIZE);
    let name = latin_font(run).map_or("", |id| &*scene.font(id).name);
    if let Some(family) = metrics::office_family(name) {
        let compat = metrics::Compat {
            no_leading: scene.settings().no_leading,
            ..Default::default()
        };
        return family.line.line_box(size, &compat);
    }
    let (above, below) = Metrics::of(name).line();
    metrics::LineBox {
        above: above * size,
        below: below * size,
    }
}

pub(super) fn line_boxes(scene: &SceneDoc, para: &Paragraph, main: &RunFormat) -> (f64, f64) {
    let visible = bounds(scene, main);
    let mark = metrics::ParagraphMark {
        bounds: bounds(scene, scene.run_format(para.mark)),
        explicit_size: para.explicit_mark_size,
        trailing_empty: matches!(para.runs.last().map(|r| &r.kind), Some(RunKind::Text{text}) if text.is_empty()),
    };
    let mode = scene.settings().compatibility_mode.unwrap_or(12).min(255) as u8;
    (visible.height(), mark.finish(visible, mode).height())
}

impl BlockFormat {
    pub(crate) fn measured_height(&self, size: f64, last: bool) -> f64 {
        let text = self.single * (size / self.size).max(1.0);
        let height = if last {
            text.max(self.final_single)
        } else {
            text
        };
        let rule = match self.line {
            LineRule::Multiple(lines) => metrics::LineSpacing::Multiple(lines),
            LineRule::Exact(h) => metrics::LineSpacing::Exact(h),
            LineRule::AtLeast(h) => metrics::LineSpacing::AtLeast(h),
        };
        let bounds = metrics::LineBox {
            above: height,
            below: 0.0,
        }
        .spaced(rule);
        if self.grid > 0.0 && !matches!(self.line, LineRule::Exact(_)) {
            (bounds.height() / self.grid).ceil() * self.grid
        } else {
            bounds.height()
        }
    }
}

pub(super) fn spacing(
    scene: &SceneDoc,
    para: &Paragraph,
    previous: Option<&Paragraph>,
    next: Option<&Paragraph>,
    index: usize,
    page: bool,
    format: &mut BlockFormat,
) {
    let settings = scene.settings();
    let implicit = settings.compatibility_mode.is_none();
    let own = scene.para_format(para.format);
    let separate = implicit
        && own.space_before != Space::Auto
        && previous.is_none_or(|p| scene.para_format(p.format).space_after != Space::Auto);
    let compat = pages::Compat::new(
        settings.compatibility_mode,
        settings.no_html_spacing || separate,
    );
    let pair = |other: &Paragraph| {
        let p = scene.para_format(other.format);
        let dimension = |value| match value {
            Space::Auto => pages::Space::Auto,
            Space::Lines { .. } => pages::Space::Points(space(
                value,
                bounds(scene, main_format(scene, other)).height(),
            )),
            _ => pages::Space::Points(space(value, 0.0)),
        };
        pages::ParagraphSpacing {
            before: dimension(p.space_before),
            after: dimension(p.space_after),
            style: pages::StyleId(u32::from(other.style != para.style)),
            list: other.list.as_ref().map(|label| {
                pages::ListId(u32::from(
                    para.list
                        .as_ref()
                        .is_none_or(|own| !implicit && own.list.list != label.list.list),
                ))
            }),
            contextual: p.contextual_spacing,
        }
    };
    let own = pair(para);
    let above = if page {
        pages::Above::PageBreak(previous.map(pair))
    } else if let Some(other) = previous {
        pages::Above::Paragraph(pair(other))
    } else if index == 0 {
        pages::Above::DocumentStart
    } else {
        pages::Above::Table
    };
    format.before = above.gap(&own, compat).before;
    let above = pages::Above::Paragraph(own);
    format.after = next.map_or_else(
        || above.gap_to_table(compat),
        |other| above.gap(&pair(other), compat).after,
    );
}
