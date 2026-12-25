//! Parser for native `chart` / `weavon-chart` specifications (YAML, JSON, or key-value).

use std::collections::HashSet;

use weavon_ast::json::{JsonKind, JsonTape, JsonValue};

use super::{ChartKind, ChartOptions, ResolvedChart, Series};

/// Maximum characters allowed in any chart title, axis label, or series/category label.
pub(crate) const MAX_TEXT_CHARS: usize = 256;

/// External tabular data source specification inside a chart block.
#[derive(Debug, Clone)]
pub(crate) struct SourceSpec {
    pub(crate) path: String,
    pub(crate) format: Option<String>,
    #[cfg_attr(
        not(feature = "format-office"),
        allow(dead_code, reason = "only the Excel reader reads the sheet name")
    )]
    pub(crate) sheet: Option<String>,
    #[cfg_attr(
        not(feature = "format-office"),
        allow(dead_code, reason = "only the Excel reader reads the range")
    )]
    pub(crate) range: Option<String>,
    pub(crate) x_col: Option<String>,
    pub(crate) y_cols: Vec<String>,
    pub(crate) y2_cols: Vec<String>,
    pub(crate) header: bool,
    pub(crate) limit: Option<usize>,
}

/// Parsed chart specification before external data loading.
#[derive(Debug, Clone)]
pub(crate) struct ParsedChartSpec {
    pub(crate) chart: ResolvedChart,
    pub(crate) source: Option<SourceSpec>,
}

/// Lightweight normalized value tree shared across YAML, JSON, and key-value parsers.
#[derive(Debug, Clone)]
enum Val {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Seq(Vec<Val>),
    Map(Vec<(String, Val)>),
}

impl Val {
    fn as_map(&self) -> Option<&[(String, Val)]> {
        match self {
            Val::Map(entries) => Some(entries),
            _ => None,
        }
    }

    fn get(&self, key: &str) -> Option<&Val> {
        self.as_map()?
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    fn get_any(&self, keys: &[&str]) -> Option<&Val> {
        keys.iter().find_map(|key| self.get(key))
    }

    fn as_str(&self) -> Option<String> {
        match self {
            Val::Str(s) => Some(s.clone()),
            Val::Num(n) => Some(format_compact_num(*n)),
            Val::Bool(b) => Some(if *b { "true" } else { "false" }.to_owned()),
            _ => None,
        }
    }

    fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Num(n) if n.is_finite() => Some(*n),
            Val::Str(s) => finite_number(s),
            _ => None,
        }
    }

    fn as_bool(&self) -> Option<bool> {
        match self {
            Val::Bool(b) => Some(*b),
            Val::Str(s) => weavon_ast::match_name! { s.trim().to_ascii_lowercase().as_str(),
                "true" | "yes" | "on" => Some(true),
                "false" | "no" | "off" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }
}

fn finite_number(text: &str) -> Option<f64> {
    text.trim().parse::<f64>().ok().filter(|n| n.is_finite())
}

fn format_compact_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{}", n as i64)
    } else {
        format!("{n}")
    }
}

/// Parses raw chart source text (YAML, JSON, or key-value) into a [`ParsedChartSpec`].
pub(crate) fn parse_spec(
    source: &str,
    options: &ChartOptions,
) -> crate::StrResult<ParsedChartSpec> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return Err("the chart specification is empty".into());
    }
    let root = parse_root_val(trimmed)?;
    if root.as_map().is_none() {
        return Err("the chart specification must be a mapping".into());
    }

    let kind_raw = root
        .get_any(&["type", "chart", "kind"])
        .and_then(Val::as_str)
        .ok_or_else(|| {
            weavon_ast::join_text!("the chart specification is missing `type` (", KINDS, ")")
        })?;
    let (kind, stacked, hole) = weavon_ast::match_name! { kind_raw.trim().to_ascii_lowercase().as_str(),
        "bar" | "bars" | "column" => (ChartKind::Bar, false, 0.0),
        "stacked-bar" | "stacked_bar" | "stacked" => (ChartKind::Bar, true, 0.0),
        "line" | "lines" => (ChartKind::Line, false, 0.0),
        "scatter" | "points" | "xy" => (ChartKind::Scatter, false, 0.0),
        "area" => (ChartKind::Area, false, 0.0),
        "pie" => (ChartKind::Pie, false, 0.0),
        "donut" | "doughnut" => (ChartKind::Pie, false, 0.55),
        "histogram" | "hist" => (ChartKind::Histogram, false, 0.0),
        "box" | "boxplot" | "box-plot" | "box_plot" => (ChartKind::Box, false, 0.0),
        other => {
            return Err(weavon_ast::join_text!(
                "unsupported chart type '",
                other,
                "' (expected ",
                KINDS,
                ")"
            )
            .into());
        }
    };

    let title = opt_text(&root, &["title"])?;
    let x_label = opt_text(&root, &["x_label", "x-label", "xlabel"])?;
    let y_label = opt_text(&root, &["y_label", "y-label", "ylabel"])?;
    let y2_label = opt_text(&root, &["y2_label", "y2-label", "y2label"])?;
    let width = root
        .get("width")
        .and_then(Val::as_f64)
        .map_or(options.width, |w| w.clamp(240.0, 2400.0));
    let height = root
        .get("height")
        .and_then(Val::as_f64)
        .map_or(options.height, |h| h.clamp(180.0, 1600.0));
    let show_grid = root.get("grid").and_then(Val::as_bool).unwrap_or(true);
    let show_legend = root.get("legend").and_then(Val::as_bool);
    let stacked = kind == ChartKind::Bar && (stacked || flag(&root, &["stacked"]).unwrap_or(false));
    let data_labels = flag(&root, &["data_labels", "data-labels", "labels"]).unwrap_or(false);
    let hole = root
        .get_any(&["inner_radius", "inner-radius", "hole"])
        .and_then(Val::as_f64)
        .map_or(hole, |r| r.clamp(0.0, 0.9));
    let bins = match root.get("bins") {
        Some(v) => Some(
            v.as_f64()
                .filter(|n| *n >= 1.0 && *n <= options.max_rows as f64 && n.fract() == 0.0)
                .ok_or_else(|| {
                    weavon_ast::join_text!(
                        "`bins` must be a whole number from 1 to ",
                        options.max_rows
                    )
                })? as usize,
        ),
        None => None,
    };

    let (mut labels, mut series) = (Vec::new(), Vec::new());
    let source = match root.get_any(&["source", "file"]) {
        Some(source) => Some(parse_source(&root, source, options)?),
        None => {
            (labels, series) = parse_inline_data(&root, kind, options)?;
            if series.iter().all(|s| s.points.is_empty()) {
                return Err("the chart has no data points".into());
            }
            for name in parse_string_list(root.get("y2"))? {
                let mut named = false;
                for series in series.iter_mut().filter(|s| s.name == name) {
                    series.right = true;
                    named = true;
                }
                if !named {
                    return Err(unknown_y2(&name));
                }
            }
            None
        }
    };
    Ok(ParsedChartSpec {
        chart: ResolvedChart {
            kind,
            title,
            x_label,
            y_label,
            y2_label,
            width,
            height,
            show_grid,
            show_legend,
            stacked,
            data_labels,
            hole,
            bins,
            labels,
            series,
        },
        source,
    })
}

pub(crate) fn unknown_y2(name: &str) -> crate::StrErr {
    weavon_ast::join_text!("`y2` names the unknown series '", name, "'").into()
}

const KINDS: &str = "bar, stacked-bar, line, scatter, area, pie, donut, histogram, or box";

fn flag(root: &Val, keys: &[&str]) -> Option<bool> {
    root.get_any(keys).and_then(Val::as_bool)
}

fn parse_source(root: &Val, source: &Val, options: &ChartOptions) -> crate::StrResult<SourceSpec> {
    let path = source
        .as_str()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .ok_or("`source` must be a non-empty file path")?;
    Ok(SourceSpec {
        path,
        format: opt_text(root, &["format"])?,
        sheet: opt_text(root, &["sheet"])?,
        range: opt_text(root, &["range"])?,
        x_col: opt_text(root, X_KEYS)?,
        y_cols: parse_string_list(root.get_any(Y_KEYS))?,
        y2_cols: parse_string_list(root.get("y2"))?,
        header: root.get("header").and_then(Val::as_bool).unwrap_or(true),
        limit: match root.get("limit") {
            Some(v) => {
                let n = v
                    .as_f64()
                    .filter(|n| *n >= 0.0 && n.fract() == 0.0)
                    .ok_or("`limit` must be a non-negative integer")?;
                Some((n as usize).min(options.max_rows))
            }
            None => None,
        },
    })
}

const X_KEYS: &[&str] = &["x", "x_column", "x-column"];

const Y_KEYS: &[&str] = &["y", "y_columns", "y-columns"];

fn value_columns(root: &Val) -> crate::StrResult<Vec<String>> {
    let mut cols = parse_string_list(root.get_any(Y_KEYS))?;
    if !cols.is_empty() {
        for col in parse_string_list(root.get("y2"))? {
            if !cols.contains(&col) {
                cols.push(col);
            }
        }
    }
    Ok(cols)
}

fn opt_text(root: &Val, keys: &[&str]) -> crate::StrResult<Option<String>> {
    root.get_any(keys).map_or(Ok(None), label_text)
}

fn label_text(val: &Val) -> crate::StrResult<Option<String>> {
    let text = val.as_str().unwrap_or_default();
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    check_text_len(trimmed)?;
    Ok(Some(trimmed.to_owned()))
}

fn check_text_len(s: &str) -> crate::StrResult<()> {
    if s.chars().count() > MAX_TEXT_CHARS {
        return Err(weavon_ast::join_text!(
            "a chart label exceeds ",
            MAX_TEXT_CHARS,
            " characters (the label limit)"
        )
        .into());
    }
    Ok(())
}

fn check_count(count: usize, limit: usize, subject: &str, unit: &str) -> crate::StrResult<()> {
    if count > limit {
        return Err(format!("{subject} has more than {limit} {unit}").into());
    }
    Ok(())
}

fn check_series_count(count: usize, options: &ChartOptions) -> crate::StrResult<()> {
    let unit = "series (the series limit)";
    check_count(count, options.max_series, "the chart", unit)
}

fn parse_string_list(val: Option<&Val>) -> crate::StrResult<Vec<String>> {
    let items = match val {
        Some(Val::Seq(items)) => items.as_slice(),
        Some(val) => std::slice::from_ref(val),
        None => &[],
    };
    let mut out = Vec::new();
    for item in items {
        out.extend(label_text(item)?);
    }
    Ok(out)
}

/// Validates an optional user-specified color so no raw SVG markup can be injected.
pub(crate) fn sanitize_color(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some(hex) = trimmed.strip_prefix('#') {
        if (hex.len() == 3 || hex.len() == 6) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Some(trimmed.to_owned());
        }
        return None;
    }
    if !trimmed.is_empty()
        && trimmed.len() <= 24
        && trimmed.bytes().all(|b| b.is_ascii_alphabetic())
    {
        return Some(trimmed.to_ascii_lowercase());
    }
    None
}

fn parse_inline_data(
    root: &Val,
    kind: ChartKind,
    options: &ChartOptions,
) -> crate::StrResult<(Vec<String>, Vec<Series>)> {
    let mut labels = Vec::new();
    if let Some(Val::Seq(items)) = root.get("labels") {
        check_count(
            items.len(),
            options.max_rows,
            "the chart",
            "labels (the row limit)",
        )?;
        for item in items {
            let s = item.as_str().unwrap_or_default();
            check_text_len(&s)?;
            labels.push(s);
        }
    }

    // Form 1: explicit `series:` (sequence of series objects, or mapping of name -> values).
    if let Some(series_val) = root.get("series") {
        let mut series = Vec::new();
        let mut derived_labels = Vec::new();
        let mut add = |entry: (Series, Vec<String>)| {
            series.push(entry.0);
            if derived_labels.is_empty() {
                derived_labels = entry.1;
            }
        };
        match series_val {
            Val::Seq(items) => {
                check_series_count(items.len(), options)?;
                for (idx, item) in items.iter().enumerate() {
                    add(parse_series_entry(item, idx, kind, options)?);
                }
            }
            Val::Map(entries) => {
                check_series_count(entries.len(), options)?;
                for (name, vals) in entries {
                    check_text_len(name)?;
                    add(plain_series(name.clone(), vals, kind, options)?);
                }
            }
            _ => return Err("`series` must be a list or mapping".into()),
        }
        if labels.is_empty() {
            labels = derived_labels;
        }
        fill_default_labels(kind, &mut labels, &series);
        return Ok((labels, series));
    }

    // Form 2: `x: [...]` and `y: [...]` vectors.
    if let (Some(Val::Seq(xs)), Some(Val::Seq(ys))) = (root.get("x"), root.get("y")) {
        let count = xs.len().min(ys.len());
        check_count(
            count,
            options.max_rows,
            "the chart",
            "data points (the row limit)",
        )?;
        let mut numeric_xs = Vec::with_capacity(count);
        let mut all_num_x = true;
        let mut str_xs = Vec::with_capacity(count);
        for item in xs.iter().take(count) {
            if let Some(n) = item.as_f64() {
                numeric_xs.push(n);
            } else {
                all_num_x = false;
            }
            let s = item.as_str().unwrap_or_default();
            check_text_len(&s)?;
            str_xs.push(s);
        }
        if kind == ChartKind::Scatter && !all_num_x {
            return Err("scatter chart `x` values must be numeric".into());
        }
        let mut points = Vec::with_capacity(count);
        for (i, yv) in ys.iter().take(count).enumerate() {
            let y = yv
                .as_f64()
                .ok_or_else(|| weavon_ast::join_text!("non-numeric y value at index ", i))?;
            let x = if kind == ChartKind::Scatter
                || (!kind.categorical() && all_num_x && labels.is_empty())
            {
                numeric_xs.get(i).copied().unwrap_or(i as f64)
            } else {
                i as f64
            };
            points.push((x, y));
        }
        if kind.categorical() || (kind != ChartKind::Scatter && !all_num_x && labels.is_empty()) {
            labels = str_xs;
        }
        return Ok((labels, vec![root_series(root, "Series 1", points)?]));
    }

    // Form 3: `data:` (mapping label->value, sequence of numbers, sequence of [x,y], or sequence of row objects).
    if let Some(data_val) = root.get("data") {
        return parse_data_field(root, data_val, kind, labels, options);
    }

    Err("the chart specification has no `series`, `data`, or `source`".into())
}

fn color_of(entry: &Val) -> Option<String> {
    sanitize_color(&entry.get("color")?.as_str()?)
}

fn root_series(
    root: &Val,
    default_name: &str,
    points: Vec<(f64, f64)>,
) -> crate::StrResult<Series> {
    let name = root
        .get("name")
        .and_then(Val::as_str)
        .unwrap_or_else(|| default_name.to_owned());
    check_text_len(&name)?;
    Ok(Series {
        name,
        color: color_of(root),
        points,
        right: false,
    })
}

fn plain_series(
    name: String,
    values: &Val,
    kind: ChartKind,
    options: &ChartOptions,
) -> crate::StrResult<(Series, Vec<String>)> {
    let (points, labels) = parse_points_seq(values, kind, options)?;
    Ok((
        Series {
            name,
            color: None,
            points,
            right: false,
        },
        labels,
    ))
}

fn parse_series_entry(
    entry: &Val,
    idx: usize,
    kind: ChartKind,
    options: &ChartOptions,
) -> crate::StrResult<(Series, Vec<String>)> {
    let default_name = weavon_ast::join_text!("Series ", idx + 1);
    if let Val::Seq(_) = entry {
        return plain_series(default_name, entry, kind, options);
    }
    if entry.as_map().is_none() {
        return Err(
            weavon_ast::join_text!("series entry ", idx + 1, " must be a mapping or list").into(),
        );
    }
    let name = entry
        .get_any(&["name", "label"])
        .and_then(Val::as_str)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(default_name);
    check_text_len(&name)?;

    // Support `x: [...]` + `y: [...]` inside a series entry.
    let (points, labels) =
        if let (Some(Val::Seq(xs)), Some(Val::Seq(ys))) = (entry.get("x"), entry.get("y")) {
            let count = xs.len().min(ys.len());
            let subject = weavon_ast::join_text!("series '", name, "'");
            check_count(count, options.max_rows, &subject, "points (the row limit)")?;
            let non_numeric =
                |axis: &str, i: usize| format!("{subject} has non-numeric {axis} at index {i}");
            let mut points = Vec::with_capacity(count);
            let mut derived_labels = Vec::new();
            for (i, (xv, yv)) in xs.iter().zip(ys.iter()).enumerate() {
                let y = yv.as_f64().ok_or_else(|| non_numeric("y", i))?;
                let x = if kind.categorical() {
                    let lbl = xv.as_str().unwrap_or_else(|| (i + 1).to_string());
                    check_text_len(&lbl)?;
                    derived_labels.push(lbl);
                    i as f64
                } else {
                    xv.as_f64().ok_or_else(|| non_numeric("x", i))?
                };
                points.push((x, y));
            }
            (points, derived_labels)
        } else {
            let values = entry
                .get_any(&["values", "data", "points"])
                .ok_or_else(|| {
                    weavon_ast::join_text!("series '", name, "' is missing `values` or `points`")
                })?;
            parse_points_seq(values, kind, options)?
        };
    let color = color_of(entry);
    let right = match entry
        .get_any(&["axis", "y_axis", "y-axis"])
        .and_then(Val::as_str)
    {
        None => false,
        Some(axis) => weavon_ast::match_name! { axis.trim().to_ascii_lowercase().as_str(),
            "right" | "y2" | "secondary" => true,
            "left" | "y" | "y1" | "primary" => false,
            _ => {
                return Err(weavon_ast::join_text!(
                    "series '",
                    name,
                    "' has the unknown axis '",
                    axis,
                    "' (expected left or right)"
                )
                .into());
            }
        },
    };
    Ok((
        Series {
            name,
            color,
            points,
            right,
        },
        labels,
    ))
}

type ParsedPoints = (Vec<(f64, f64)>, Vec<String>);

fn parse_points_seq(
    val: &Val,
    kind: ChartKind,
    options: &ChartOptions,
) -> crate::StrResult<ParsedPoints> {
    let Val::Seq(items) = val else {
        return Err("series values must be a list".into());
    };
    check_count(
        items.len(),
        options.max_rows,
        "a series",
        "points (the row limit)",
    )?;
    let mut points = Vec::with_capacity(items.len());
    let mut derived_labels: Vec<String> = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let (x, y, is_pair) = match item {
            Val::Seq(pair) if pair.len() >= 2 => (pair.first(), pair.get(1), true),
            Val::Map(_) => (item.get("x"), item.get("y"), false),
            _ if kind == ChartKind::Scatter => {
                return Err(weavon_ast::join_text!(
                    "scatter point ",
                    idx,
                    " must be an [x, y] pair or {x, y} object"
                )
                .into());
            }
            _ => {
                let y = item
                    .as_f64()
                    .ok_or_else(|| weavon_ast::join_text!("non-numeric value at index ", idx))?;
                points.push((idx as f64, y));
                continue;
            }
        };
        let number = |val: Option<&Val>, axis: &str| {
            val.and_then(Val::as_f64).ok_or_else(|| {
                if is_pair {
                    weavon_ast::join_text!("non-numeric ", axis, " value at point ", idx)
                } else {
                    weavon_ast::join_text!("point ", idx, " is missing numeric `", axis, "`")
                }
            })
        };
        let y = number(y, "y")?;
        let x = if kind.categorical() {
            let lbl = match x.and_then(Val::as_str) {
                Some(lbl) => lbl,
                None if is_pair => (idx + 1).to_string(),
                None => return Err(weavon_ast::join_text!("point ", idx, " is missing `x`").into()),
            };
            check_text_len(&lbl)?;
            number_labels(&mut derived_labels, idx);
            derived_labels.push(lbl);
            idx as f64
        } else {
            number(x, "x")?
        };
        points.push((x, y));
    }
    Ok((points, derived_labels))
}

fn parse_data_field(
    root: &Val,
    data_val: &Val,
    kind: ChartKind,
    mut labels: Vec<String>,
    options: &ChartOptions,
) -> crate::StrResult<(Vec<String>, Vec<Series>)> {
    match data_val {
        // `data: { Q1: 12, Q2: 19, Q3: 15 }`
        Val::Map(entries) => {
            check_count(
                entries.len(),
                options.max_rows,
                "the chart",
                "entries (the row limit)",
            )?;
            let mut points = Vec::with_capacity(entries.len());
            labels.clear();
            for (idx, (k, v)) in entries.iter().enumerate() {
                check_text_len(k)?;
                let y = v
                    .as_f64()
                    .ok_or_else(|| weavon_ast::join_text!("non-numeric value for '", k, "'"))?;
                if kind == ChartKind::Scatter {
                    let x = finite_number(k).ok_or_else(|| {
                        weavon_ast::join_text!("scatter chart key '", k, "' must be numeric")
                    })?;
                    points.push((x, y));
                } else {
                    labels.push(k.clone());
                    points.push((idx as f64, y));
                }
            }
            Ok((labels, vec![root_series(root, "Value", points)?]))
        }
        Val::Seq(items) => {
            if items.is_empty() {
                return Err("the chart `data` list is empty".into());
            }
            check_count(
                items.len(),
                options.max_rows,
                "the chart",
                "rows (the row limit)",
            )?;
            // Sequence of row objects: `[{ quarter: Q1, rev: 12, cost: 8 }, ...]`
            if let Some(first) = items.first()
                && first.as_map().is_some()
                && !(kind == ChartKind::Scatter
                    && first.get("x").is_some()
                    && first.get("y").is_some()
                    && first.as_map().is_some_and(|m| m.len() == 2))
            {
                return parse_row_objects(root, items, kind, options);
            }
            let (points, derived_labels) = parse_points_seq(data_val, kind, options)?;
            let series = vec![root_series(root, "Series 1", points)?];
            if labels.is_empty() {
                labels = derived_labels;
            }
            fill_default_labels(kind, &mut labels, &series);
            Ok((labels, series))
        }
        _ => Err("`data` must be a list or mapping".into()),
    }
}

fn parse_row_objects(
    root: &Val,
    rows: &[Val],
    kind: ChartKind,
    options: &ChartOptions,
) -> crate::StrResult<(Vec<String>, Vec<Series>)> {
    let max_cols = options.max_series.saturating_mul(4).saturating_add(16);
    let mut keys: Vec<String> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for row in rows {
        let Some(entries) = row.as_map() else {
            return Err("each entry in `data` must be an object".into());
        };
        for (k, _) in entries {
            if seen.insert(k.clone()) {
                keys.push(k.clone());
                check_count(
                    keys.len(),
                    max_cols,
                    "the chart",
                    "columns (the column limit)",
                )?;
            }
        }
    }
    if keys.len() < kind.min_columns() {
        return Err("tabular `data` needs at least two columns".into());
    }
    let x_col =
        opt_text(root, X_KEYS)?.unwrap_or_else(|| keys.first().cloned().unwrap_or_default());
    let mut y_cols = value_columns(root)?;
    if y_cols.is_empty() {
        y_cols = keys
            .iter()
            .filter(|k| keys.len() == 1 || *k != &x_col)
            .cloned()
            .collect();
    }
    check_series_count(y_cols.len(), options)?;

    let mut labels = Vec::new();
    let mut series: Vec<Series> = y_cols
        .iter()
        .map(|col| Series {
            name: col.clone(),
            color: None,
            points: Vec::with_capacity(rows.len()),
            right: false,
        })
        .collect();

    for (row_idx, row) in rows.iter().enumerate() {
        let x_val = row.get(&x_col);
        let x_num = if kind == ChartKind::Scatter {
            x_val.and_then(Val::as_f64).ok_or_else(|| {
                weavon_ast::join_text!("row ", row_idx, " is missing numeric `", x_col, "`")
            })?
        } else {
            let lbl = x_val.and_then(Val::as_str).unwrap_or_default();
            check_text_len(&lbl)?;
            labels.push(lbl);
            row_idx as f64
        };
        for (s, col) in series.iter_mut().zip(&y_cols) {
            if let Some(y) = row.get(col).and_then(Val::as_f64) {
                s.points.push((x_num, y));
            }
        }
    }
    Ok((labels, series))
}

fn fill_default_labels(kind: ChartKind, labels: &mut Vec<String>, series: &[Series]) {
    if kind.categorical() && labels.is_empty() {
        number_labels(
            labels,
            series.iter().map(|s| s.points.len()).max().unwrap_or(0),
        );
    }
}

fn number_labels(labels: &mut Vec<String>, count: usize) {
    for number in labels.len() + 1..=count {
        labels.push(number.to_string());
    }
}

fn parse_root_val(text: &str) -> crate::StrResult<Val> {
    if text.starts_with('{') {
        return parse_json_val(text);
    }
    #[cfg(feature = "format-markdown")]
    {
        let node = weavon_yaml::parse_single(text, weavon_yaml::Limits::default())
            .map_err(|e| weavon_ast::join_text!("invalid YAML in chart spec: ", e))?;
        Ok(from_yaml_node(&node))
    }
    #[cfg(not(feature = "format-markdown"))]
    {
        parse_simple_kv(text)
    }
}

fn parse_json_val(text: &str) -> crate::StrResult<Val> {
    let tape = JsonTape::parse_with_max_values(text.as_bytes(), 100_000)
        .map_err(|e| weavon_ast::join_text!("invalid JSON in chart spec: ", e))?;
    Ok(from_json_val(tape.root()))
}

fn from_json_val(v: JsonValue<'_>) -> Val {
    match v.kind() {
        JsonKind::Null => Val::Null,
        JsonKind::Bool(b) => Val::Bool(b),
        JsonKind::Number(n) => n
            .parse::<f64>()
            .map_or_else(|_| Val::Str(n.to_owned()), Val::Num),
        JsonKind::String(s) => Val::Str(s.to_owned()),
        JsonKind::Array => Val::Seq(v.items().map(from_json_val).collect()),
        JsonKind::Object => Val::Map(
            v.entries()
                .map(|(k, val)| (k.to_owned(), from_json_val(val)))
                .collect(),
        ),
    }
}

#[cfg(feature = "format-markdown")]
fn from_yaml_node(node: &weavon_yaml::Node) -> Val {
    use weavon_yaml::{Kind, Value};
    match &node.kind {
        Kind::Mapping(entries) => Val::Map(
            entries
                .iter()
                .map(|(k, v)| {
                    (
                        k.scalar_text().unwrap_or_default().to_owned(),
                        from_yaml_node(v),
                    )
                })
                .collect(),
        ),
        Kind::Sequence(items) => Val::Seq(items.iter().map(from_yaml_node).collect()),
        Kind::Scalar { text, style } => {
            if !matches!(style, weavon_yaml::Style::Plain) {
                return Val::Str(text.clone());
            }
            match node.value() {
                Ok(Value::Null) => Val::Null,
                Ok(Value::Bool(b)) => Val::Bool(b),
                Ok(Value::Integer(i)) => Val::Num(i as f64),
                Ok(Value::Float(f)) => f
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
                    .map_or_else(|| Val::Str(text.clone()), Val::Num),
                _ => Val::Str(text.clone()),
            }
        }
    }
}

#[cfg(not(feature = "format-markdown"))]
fn parse_simple_kv(text: &str) -> crate::StrResult<Val> {
    let mut entries = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let Some((k, v)) = trimmed.split_once(':') else {
            return Err(weavon_ast::join_text!("cannot parse chart line '", trimmed, "'").into());
        };
        let key = k.trim().to_owned();
        let raw_v = v.trim();
        let val = if raw_v.starts_with('[') || raw_v.starts_with('{') {
            parse_json_val(raw_v)?
        } else if let Ok(n) = raw_v.parse::<f64>() {
            Val::Num(n)
        } else {
            Val::Str(raw_v.trim_matches(['"', '\'']).to_owned())
        };
        entries.push((key, val));
    }
    Ok(Val::Map(entries))
}
