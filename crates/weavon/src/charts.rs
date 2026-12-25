//! Native data charts, the native extension `x_charts`.
//!
//! [`expand_charts`] replaces each code block with the class `chart` or
//! `weavon-chart` with a crisp, pure-Rust vector SVG chart. Supported chart
//! types are `bar` (grouped or stacked), `line`, `scatter`, `area`, `pie`,
//! `donut`, `histogram`, and `box`, fed either from inline
//! YAML/JSON/key-value data or from an external `.csv`, `.tsv`, `.xlsx`, or
//! `.json` file read through the sandboxed [`weavon_core::Host`]. Bar, line,
//! scatter, and area charts can put series on a right-hand axis, and each
//! type can print data labels.
//!
//! Malformed specifications, unsupported chart types, or blocked external
//! sources emit a `W_CHART_UNSUPPORTED` warning and leave the code block intact.

use weavon_core::shared::IntoText;
mod data;
mod parse;
mod render;
#[cfg(test)]
mod tests;

use weavon_ast::walk::walk_blocks_mut;
use weavon_ast::{Attr, Block, Format, Inline, Pandoc, Target};
use weavon_core::{ByteSpan, Context, Diagnostic, FileId, MediaItem, Result};

use crate::diagrams::{DiagramOutput, base64, content_hash, find_span, words};

/// The version of the chart renderer (included in deterministic media keys).
pub const RENDERER_VERSION: &str = "weavon-charts-1";

/// The code block classes recognized by `x_charts`.
const CLASSES: &[&str] = &["chart", "weavon-chart"];

/// Maximum size, in bytes, of one inline chart specification.
const MAX_SOURCE: usize = 256 << 10;

/// Supported chart types.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChartKind {
    Bar,
    Line,
    Scatter,
    Area,
    Pie,
    Histogram,
    Box,
}

impl ChartKind {
    /// Bar and pie charts name each data point with a category label.
    pub(crate) fn categorical(self) -> bool {
        matches!(self, Self::Bar | Self::Pie)
    }

    /// Histograms and box plots need values only, so one column is enough.
    pub(crate) fn min_columns(self) -> usize {
        if matches!(self, Self::Histogram | Self::Box) {
            1
        } else {
            2
        }
    }
}

/// One data series of a chart.
#[derive(Debug, Clone)]
pub(crate) struct Series {
    pub(crate) name: String,
    pub(crate) color: Option<String>,
    pub(crate) points: Vec<(f64, f64)>,
    /// The series uses the right-hand axis.
    pub(crate) right: bool,
}

/// Fully resolved chart ready for SVG rendering.
#[derive(Debug, Clone)]
pub(crate) struct ResolvedChart {
    pub(crate) kind: ChartKind,
    pub(crate) title: Option<String>,
    pub(crate) x_label: Option<String>,
    pub(crate) y_label: Option<String>,
    pub(crate) y2_label: Option<String>,
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) show_grid: bool,
    pub(crate) show_legend: Option<bool>,
    pub(crate) stacked: bool,
    pub(crate) data_labels: bool,
    /// The radius of the hole of a pie chart, as a share of its radius.
    pub(crate) hole: f64,
    pub(crate) bins: Option<usize>,
    pub(crate) labels: Vec<String>,
    pub(crate) series: Vec<Series>,
}

/// Settings for [`expand_charts`] and [`render_chart_svg`].
#[derive(Debug, Clone, PartialEq)]
pub struct ChartOptions {
    /// How rendered SVG charts are embedded in the document AST.
    pub output: DiagramOutput,
    /// Folder for relative external `source:` paths. `None` uses the parent
    /// folder of `source_file`.
    pub base_dir: Option<String>,
    /// Path of the root document, for resolving relative `source:` paths.
    pub source_file: Option<String>,
    /// Root folder that external `source:` files must stay within.
    pub root: Option<String>,
    /// Permits external `source:` files outside `root`. Default is `false`.
    pub allow_outside_root: bool,
    /// Maximum number of data series in one chart.
    pub max_series: usize,
    /// Maximum number of rows / data points per series.
    pub max_rows: usize,
    /// Default chart width in SVG pixels.
    pub width: f64,
    /// Default chart height in SVG pixels.
    pub height: f64,
}

impl Default for ChartOptions {
    fn default() -> Self {
        Self {
            output: DiagramOutput::InlineSvg,
            base_dir: None,
            source_file: None,
            root: None,
            allow_outside_root: false,
            max_series: 32,
            max_rows: 2048,
            width: 640.0,
            height: 380.0,
        }
    }
}

/// Counts produced by [`expand_charts`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ChartStats {
    /// Charts rendered to SVG.
    pub rendered: usize,
    /// Chart code blocks left unchanged because of invalid specs or blocked sources.
    pub unsupported: usize,
}

/// Renders one chart specification to an SVG document string.
///
/// # Errors
///
/// Returns an error message when the specification is empty, malformed,
/// exceeds size/series/row limits, or references an unavailable or
/// sandbox-blocked external data file.
pub fn render_chart_svg(
    source: &str,
    options: &ChartOptions,
    context: &mut Context,
) -> std::result::Result<String, String> {
    if source.len() > MAX_SOURCE {
        return Err(weavon_ast::join_text!(
            "the chart source has more than ",
            MAX_SOURCE,
            " bytes (the source limit)"
        ));
    }
    let parse::ParsedChartSpec {
        mut chart,
        source,
        y2,
    } = parse::parse_spec(source, options)?;
    if let Some(source) = &source {
        (chart.labels, chart.series) =
            data::load_external_source(source, chart.kind, options, context)?;
    }
    for name in y2 {
        let mut named = false;
        for series in chart.series.iter_mut().filter(|s| s.name == name) {
            series.right = true;
            named = true;
        }
        if !named {
            return Err(weavon_ast::join_text!(
                "`y2` names the unknown series '",
                name,
                "'"
            ));
        }
    }
    Ok(render::render_chart(&chart)?)
}

/// Returns the media bag path for a rendered chart SVG.
pub fn media_path(key: &str) -> String {
    let prefix: String = key.chars().take(12).collect();
    weavon_ast::join_text!("media/chart-", prefix, ".svg")
}

/// Replaces each `chart` / `weavon-chart` code block in `doc` with its vector SVG.
///
/// # Errors
///
/// Stops early only if the conversion deadline or cancel token fires. Invalid
/// chart blocks emit `W_CHART_UNSUPPORTED` and stay as code blocks.
pub fn expand_charts(
    doc: &mut Pandoc,
    options: &ChartOptions,
    context: &mut Context,
) -> Result<ChartStats> {
    let source = context
        .source_map()
        .file_content(FileId(0))
        .map(str::to_owned);
    let mut stats = ChartStats::default();
    let mut failure = None;
    let mut search_from = 0;

    #[inline(never)]
    fn visit(
        block: &mut Block,
        options: &ChartOptions,
        source: Option<&str>,
        search_from: &mut usize,
        stats: &mut ChartStats,
        failure: &mut Option<weavon_core::Error>,
        context: &mut Context,
    ) {
        if failure.is_some() {
            return;
        }
        let Block::CodeBlock(b) = block else {
            return;
        };
        let (attr, text) = &**b;
        let Some(kind) = attr
            .classes
            .iter()
            .find(|class| CLASSES.contains(&class.as_str()))
            .cloned()
        else {
            return;
        };
        if let Err(error) = context.check_deadline() {
            *failure = Some(error);
            return;
        }
        let span = source.and_then(|source| {
            next_span(source, text, search_from).or_else(|| find_span(source, text))
        });
        match render_chart_svg(text, options, context) {
            Ok(svg) => {
                stats.rendered += 1;
                let key = content_hash(&[RENDERER_VERSION.as_bytes(), svg.as_bytes()]);
                *block = chart_block(attr, &kind, &key, svg, options.output, context);
            }
            Err(message) => {
                stats.unsupported += 1;
                let mut diagnostic = Diagnostic::warning(
                    "W_CHART_UNSUPPORTED",
                    weavon_ast::join_text!("the ", kind, " block is not drawn: ", message),
                )
                .with_help("the code block stays as it is");
                if let Some(span) = span {
                    diagnostic = diagnostic.with_span(span);
                }
                context.emit_diagnostic(diagnostic);
            }
        }
    }

    walk_blocks_mut(&mut doc.blocks, |block| {
        visit(
            block,
            options,
            source.as_deref(),
            &mut search_from,
            &mut stats,
            &mut failure,
            context,
        );
    });

    match failure {
        Some(error) => Err(error),
        None => Ok(stats),
    }
}

fn next_span(source: &str, text: &str, search_from: &mut usize) -> Option<ByteSpan> {
    let shift = u32::try_from(*search_from).ok()?;
    let span = find_span(source.get(*search_from..)?, text)?;
    let span = ByteSpan::new(
        span.file,
        span.start.checked_add(shift)?,
        span.end.checked_add(shift)?,
    );
    *search_from = usize::try_from(span.end).ok()?;
    Some(span)
}

fn chart_block(
    attr: &Attr,
    kind: &str,
    key: &str,
    svg: String,
    output: DiagramOutput,
    context: &mut Context,
) -> Block {
    let url = match output {
        DiagramOutput::InlineSvg => {
            let raw = Block::raw_block(Format("html".into_text()), svg.into_text());
            if attr.id.is_empty() {
                return raw;
            }
            return Block::div(
                Attr {
                    id: attr.id.clone(),
                    classes: vec!["chart".into_text()],
                    attributes: Vec::new(),
                },
                vec![raw],
            );
        }
        DiagramOutput::DataUriImage => {
            weavon_ast::join_text!("data:image/svg+xml;base64,", base64(svg.as_bytes()))
        }
        DiagramOutput::MediaBagSvg => {
            let path = media_path(key);
            context.media.insert(
                path.clone(),
                MediaItem {
                    mime_type: "image/svg+xml".into_text(),
                    contents: svg.into_bytes(),
                },
            );
            path
        }
    };
    let alt = attr
        .attributes
        .iter()
        .find(|(k, _)| k == "alt")
        .map_or_else(
            || weavon_ast::join_text!(kind, " chart"),
            |(_, v)| v.to_string(),
        );
    Block::Para(vec![Inline::image(
        Attr {
            id: attr.id.clone(),
            classes: Vec::new(),
            attributes: Vec::new(),
        },
        words(&alt),
        Target {
            url: url.into_text(),
            title: Default::default(),
        },
    )])
}
