mod cache;
mod solver;
use crate::{
    BoundedVec,
    DrawingError::{InvalidGeometry, MissingPart},
    EvaluatedDrawing, EvaluatedLabel, EvaluatedPath, Fuel, LabelMeasurer, PathOp, Result,
    ThemePalette, nested, string,
    units::{Point, Rect, frame, round},
    xml::{Document, Node},
};
use alloc::string::String;

#[expect(
    clippy::too_many_arguments,
    reason = "SmartArt callers supply separate diagram parts and rendering inputs"
)]
pub fn evaluate_smartart(
    part_path: &str,
    data_xml: &str,
    layout_xml: &str,
    cached_drawing_xml: Option<&str>,
    frame_emu: Point,
    theme: &ThemePalette,
    measurer: &mut dyn LabelMeasurer,
    fuel: &mut Fuel,
) -> Result<EvaluatedDrawing> {
    nested(fuel, |f| {
        frame(frame_emu)?;
        let data = if data_xml.is_empty() {
            None
        } else {
            Some(Document::parse(data_xml, f)?)
        };
        let root = data.as_ref().map(Document::root);
        let graph = root
            .map(|n| solver::Graph::read(n, frame_emu, f))
            .transpose()?;
        let stale = root.is_some_and(|n| n.bool("stale") || n.bool("textChanged"));
        if let Some(xml) = cached_drawing_xml.filter(|_| !stale)
            && let Some(scene) = cache::read(xml, graph.as_ref(), frame_emu, theme, f)?
        {
            return scene.finish(f);
        }
        let Some(graph) = graph else {
            return Err(MissingPart(string(part_path, f)?));
        };
        let layout = Document::parse(layout_xml, f)?;
        solver::solve(graph, layout.root(), theme, measurer, f)?.finish(f)
    })
}
