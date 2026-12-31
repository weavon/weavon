//! Check the original figure streams from arXiv 2612.00515v1.
use std::{env, fs};
use weavon_unplot::{ChartKind, Coordinate, Figure, panels, parse_pdf_form};

fn number(v: &Coordinate) -> Result<f64, String> {
    v.number()
        .map(|v| v.value)
        .ok_or("Missing numeric coordinate.".into())
}
fn close(a: f64, b: f64) -> Result<(), String> {
    if (a - b).abs() < 0.00001 {
        Ok(())
    } else {
        Err(format!("Expected {b}. Found {a}."))
    }
}
fn one_figure(pdf: &[u8], id: u32) -> Result<Figure, String> {
    parse_pdf_form(pdf, id).map_err(|e| format!("Form {id} failed with {e:?}."))
}
fn main() -> Result<(), String> {
    let file = env::args()
        .nth(1)
        .ok_or("Supply the PDF of arXiv 2612.00515v1.")?;
    let pdf = fs::read(file).map_err(|e| e.to_string())?;
    let lines = one_figure(&pdf, 537)?;
    let panels_537 = panels(&lines).map_err(|e| format!("Line chart failed with {e:?}."))?;
    let [a, b] = panels_537.as_slice() else {
        return Err("Expected two line charts.".into());
    };
    for (panel, expected) in [(a, &[2, 39, 200, 237][..]), (b, &[167, 2][..])] {
        let counts = panel
            .series
            .iter()
            .map(|s| s.points.len())
            .collect::<Vec<_>>();
        if counts != expected || panel.kind != ChartKind::Line {
            return Err(format!("Unexpected rows {counts:?}."));
        }
        for s in &panel.series {
            if s.name.is_none() {
                return Err("Missing legend label.".into());
            }
            let (Some(first), Some(last)) = (s.points.first(), s.points.last()) else {
                return Err("Empty series.".into());
            };
            close(number(&first.x)?, -12.)?;
            close(number(&last.x)?, 0.)?;
        }
        println!("Form 537 has line series with {counts:?} rows.");
    }
    close(number(&a.series[0].points[0].y)?, 1.)?;
    let clipped_y =
        64.320873 + (498.964098 - 498.9312) * (76.737539 - 64.320873) / (498.964098 - 301.037707);
    close(
        number(&b.series[1].points[1].y)?,
        -8. + (clipped_y - 64.320873) * 0.2 / (64.320873 - 37.458327),
    )?;
    let mut bars = one_figure(&pdf, 513)?;
    bars.paths
        .retain(|p| p.bounds().is_some_and(|r| r.right < 260.));
    bars.text.retain(|s| s.bounds.right < 260.);
    let panels_513 = panels(&bars).map_err(|e| format!("Bar chart failed with {e:?}."))?;
    let [grouped] = panels_513.as_slice() else {
        return Err("Expected a grouped bar chart.".into());
    };
    if grouped.kind != ChartKind::GroupedBar || grouped.series.len() != 2 {
        return Err("Unexpected series.".into());
    }
    if grouped.x_axis.ticks.len() != 4
        || grouped.series[0]
            .points
            .iter()
            .zip(&grouped.series[1].points)
            .any(|(a, b)| a.x != b.x)
    {
        return Err("The grouped series must share four categories.".into());
    }
    for (series, expected) in grouped.series.iter().zip([
        [112.644682, 112.518836, 92.117909, 87.505756],
        [36.115627, 39.723445, 50.299529, 61.543604],
    ]) {
        if series.points.len() != 4 {
            return Err("Expected four bars.".into());
        }
        for (point, y) in series.points.iter().zip(expected) {
            close(
                number(&point.y)?,
                (y - 36.1152) * 10. / (62.633354 - 36.1152),
            )?
        }
        println!(
            "Form 513, left panel. {} has four bars.",
            series.name.as_deref().ok_or("Missing bar label.")?
        )
    }
    Ok(())
}
