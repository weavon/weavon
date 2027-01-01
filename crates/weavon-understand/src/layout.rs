use crate::Result;
use weavon_ast::SortColdFn as _;
use weavon_core::Context;
use weavon_pages::layout::{LayoutRow, reading_bands};
use weavon_pages::{PageImage, Rect};

use crate::runs::union;
use crate::segments::TextLine;
use crate::tables::{self, CellBudget, Piece, TableModel};

const MAX_CUT_DEPTH: usize = 32;

pub(crate) enum Element<'p> {
    Text(TextLine<'p>),
    Image { image: &'p PageImage, bbox: Rect },
    Table(TableModel<'p>),
}

impl Element<'_> {
    pub(crate) fn bbox(&self) -> Rect {
        match self {
            Self::Text(line) => line.bbox,
            Self::Image { bbox, .. } => *bbox,
            Self::Table(table) => table.bbox,
        }
    }
}

pub(crate) struct Strip<'p> {
    pub(crate) elements: Vec<Element<'p>>,
    pub(crate) bbox: Rect,
}

pub(crate) fn reading_order<'p>(
    elements: Vec<Element<'p>>,
    em: f32,
    context: &Context,
    budget: &mut CellBudget,
) -> Result<Vec<Vec<Element<'p>>>> {
    let mut flows = Vec::new();
    cut(elements, 0, em, context, budget, &mut flows)?;
    Ok(flows)
}

fn cut<'p>(
    elements: Vec<Element<'p>>,
    depth: usize,
    em: f32,
    context: &Context,
    budget: &mut CellBudget,
    flows: &mut Vec<Vec<Element<'p>>>,
) -> Result<()> {
    context.check_deadline()?;
    for piece in tables::split_borderless(strips(elements)?, em, budget, context)? {
        let strips = match piece {
            Piece::Table(table) => {
                flows.push(vec![Element::Table(table)]);
                continue;
            }
            Piece::Strips(strips) => strips,
        };
        let rows: Vec<_> = strips
            .iter()
            .map(|strip| LayoutRow {
                bbox: strip.bbox,
                spans: strip
                    .elements
                    .iter()
                    .map(|e| {
                        let b = e.bbox();
                        (b.x0(), b.x1())
                    })
                    .collect(),
            })
            .collect();
        let mut strips = strips.into_iter();
        for section in reading_bands(&rows, em) {
            let band = strips.by_ref().take(section.rows);
            if section.gutters.is_empty() || depth >= MAX_CUT_DEPTH {
                let mut flow = Vec::new();
                for mut strip in band {
                    flow.append(&mut strip.elements);
                }
                flows.push(flow);
                continue;
            }
            for column in columns(band, &section.gutters) {
                cut(column, depth + 1, em, context, budget, flows)?;
            }
        }
    }
    Ok(())
}

fn strips(mut elements: Vec<Element<'_>>) -> Result<Vec<Strip<'_>>> {
    elements.sort_cold_fn(|a, b| a.bbox().y0().total_cmp(&b.bbox().y0()));
    let mut strips: Vec<Strip<'_>> = Vec::new();
    for element in elements {
        let rect = element.bbox();
        match strips.last_mut() {
            Some(strip)
                if rect.y0() < strip.bbox.y1() - 0.5 * rect.height().min(strip.bbox.height())
                    && (rect.y0() - strip.bbox.y0()) < rect.height() =>
            {
                strip.bbox = union(strip.bbox, rect)?;
                strip.elements.push(element);
            }
            _ => strips.push(Strip {
                elements: vec![element],
                bbox: rect,
            }),
        }
    }
    for strip in &mut strips {
        strip
            .elements
            .sort_cold_fn(|a, b| a.bbox().x0().total_cmp(&b.bbox().x0()));
    }
    Ok(strips)
}

fn columns<'p>(band: impl Iterator<Item = Strip<'p>>, middles: &[f32]) -> Vec<Vec<Element<'p>>> {
    let mut columns: Vec<Vec<Element<'_>>> = Vec::new();
    columns.resize_with(middles.len() + 1, Vec::new);
    for strip in band {
        for element in strip.elements {
            let center = element.bbox().center().x();
            let column = middles.partition_point(|&middle| middle < center);
            columns[column].push(element);
        }
    }
    columns.retain(|column| !column.is_empty());
    columns
}
