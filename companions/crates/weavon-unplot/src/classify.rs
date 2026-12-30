use crate::{Axis, ChartExtraction, Figure, Rect, UnplotOutcome, axes, extract, legend};

/// A refusal identifies the first condition that prevents a supported interpretation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RefusalReason {
    /// The drawing has no usable vector data.
    RasterOnly,
    /// There is no Cartesian frame.
    NoFrame,
    /// The drawing contains diagram elements or unsupported marks.
    NotChart,
    /// Too few labels match the tick marks.
    MissingTicks,
    /// Tick values repeat or change direction.
    BrokenAxis,
    /// No supported scale fits the tick labels.
    UncalibratedAxis,
    /// More than one axis or panel can apply.
    AmbiguousAxes,
    /// A swatch or series has more than one possible label.
    AmbiguousLegend,
    /// Data marks have more than one possible interpretation.
    AmbiguousMarks,
    /// A printed total disagrees with the stack boundary.
    InconsistentTotal,
    /// A coordinate or paint value is invalid.
    InvalidGeometry,
    /// Input or work exceeds a limit.
    BudgetExceeded,
    /// The PDF syntax or compressed data is invalid.
    InvalidPdf,
    /// The PDF needs a host reader.
    UnsupportedPdf,
}
impl RefusalReason {
    /// RFC 1 reason and corresponding diagnostic code.
    pub fn resolution_codes(self) -> (&'static str, &'static str) {
        match self {
            Self::AmbiguousAxes | Self::AmbiguousLegend | Self::AmbiguousMarks => {
                ("ambiguous_match", "E_AMBIGUOUS")
            }
            Self::BudgetExceeded => ("policy_denied", "E_POLICY_DENIED"),
            _ => ("no_match", "E_NO_MATCH"),
        }
    }
    /// Serialize a refusal for an RFC 1 consumer.
    pub fn to_resolution_json(self) -> String {
        let (reason, code) = self.resolution_codes();
        let message = match self {
            Self::RasterOnly => "The image has no vector data.",
            Self::NoFrame => "The figure has no Cartesian frame.",
            Self::NotChart => "The drawing has no supported data series.",
            Self::MissingTicks => "Too few labels match the axis marks.",
            Self::BrokenAxis => "The tick values repeat or change direction.",
            Self::UncalibratedAxis => "The tick labels do not fit a supported scale.",
            Self::AmbiguousAxes => "More than one axis or panel can apply.",
            Self::AmbiguousLegend => "The legend has no unique series match.",
            Self::AmbiguousMarks => "The data marks have no unique interpretation.",
            Self::InconsistentTotal => "The printed total differs from the stack.",
            Self::InvalidGeometry => "The drawing has an invalid coordinate or colour.",
            Self::BudgetExceeded => "The drawing exceeds a processing limit.",
            Self::InvalidPdf => "The PDF data is invalid.",
            Self::UnsupportedPdf => "Use the host PDF reader for this document.",
        };
        format!(
            r#"{{"schema":"weavon.resolution","schema_version":"1.0","outcome":"refused","reason":"{reason}","error_code":"{code}","message":"{message}"}}"#
        )
    }
}

pub(crate) struct Plot<'a> {
    pub fig: &'a Figure,
    pub frame: Rect,
    pub x: Axis,
    pub y: Axis,
    pub legend: legend::Legend,
}
impl Plot<'_> {
    pub fn axis(&self, x: bool) -> &Axis {
        if x { &self.x } else { &self.y }
    }
}

fn equation_labels(text: &[crate::TextSpan]) -> Result<Vec<crate::TextSpan>, RefusalReason> {
    let mut result = Vec::new();
    for group in text.chunk_by(|a, b| {
        let height = a.bounds.height().max(b.bounds.height());
        let gap = b.bounds.left - a.bounds.right;
        b.bounds.left > a.bounds.left
            && (-0.35 * height..=0.6 * height).contains(&gap)
            && (a.bounds.center().y - b.bounds.center().y).abs() <= 0.4 * height
    }) {
        if !group.iter().any(|s| s.text == "=") {
            result.extend_from_slice(group);
            continue;
        }
        let mut label = group[0].clone();
        for part in &group[1..] {
            if label.text.len() + part.text.len() > crate::geometry::MAX_TEXT {
                return Err(RefusalReason::BudgetExceeded);
            }
            label.text.push_str(&part.text);
            label.bounds.right = label.bounds.right.max(part.bounds.right);
            label.bounds.top = label.bounds.top.max(part.bounds.top);
            label.bounds.bottom = label.bounds.bottom.min(part.bounds.bottom);
        }
        result.push(label);
    }
    Ok(result)
}

/// Find disjoint, labelled plot frames. Nested decorative boxes are ignored.
pub fn panels(fig: &Figure) -> Result<Vec<ChartExtraction>, RefusalReason> {
    fig.validate()?;
    let mut normalized = fig.subpaths()?;
    if fig.text.iter().any(|t| t.text == "=") {
        normalized.to_mut().text = equation_labels(&fig.text)?;
    }
    let fig = normalized.as_ref();
    if fig.paths.is_empty() && fig.raster {
        return Err(RefusalReason::RasterOnly);
    }
    let segments: Vec<_> = fig
        .paths
        .iter()
        .filter(|p| p.stroke.is_some() && !(p.fill.is_some() && p.rectangle().is_some()))
        .flat_map(|p| p.segments())
        .collect();
    let frames = axes::frames(&segments)?;
    let mut candidates = Vec::new();
    let mut failure = if fig.raster {
        RefusalReason::RasterOnly
    } else {
        RefusalReason::NoFrame
    };
    for frame in frames {
        if candidates.iter().any(|p: &Plot| {
            p.frame.contains(frame.center()) && p.frame.intersection(frame) == Some(frame)
        }) {
            continue;
        }
        let axes = axes::detect(fig, frame, &segments, true)
            .and_then(|x| Ok((x, axes::detect(fig, frame, &segments, false)?)));
        match axes {
            Ok((x, y)) => {
                if candidates
                    .iter()
                    .any(|p| p.frame.intersection(frame).is_some())
                {
                    return Err(RefusalReason::AmbiguousAxes);
                }
                if (candidates.len() + 1)
                    .saturating_mul(fig.paths.len())
                    .saturating_mul(fig.text.len())
                    > 16_000_000
                {
                    return Err(RefusalReason::BudgetExceeded);
                }
                let legend = legend::detect(fig, frame)?;
                candidates.push(Plot {
                    fig,
                    frame,
                    x,
                    y,
                    legend,
                });
            }
            Err(e)
                if matches!(
                    failure,
                    RefusalReason::NoFrame | RefusalReason::MissingTicks
                ) =>
            {
                failure = e
            }
            _ => {}
        }
    }
    if candidates.is_empty() {
        return Err(failure);
    }
    candidates.into_iter().map(extract::chart).collect()
}

/// Extract one chart. Use [panels] for a drawing with more than one plot.
pub fn unplot(fig: &Figure) -> UnplotOutcome {
    match panels(fig) {
        Ok(mut charts) if charts.len() == 1 => UnplotOutcome::Extracted(Box::new(charts.remove(0))),
        Ok(_) => UnplotOutcome::Refused(RefusalReason::AmbiguousAxes),
        Err(reason) => UnplotOutcome::Refused(reason),
    }
}
