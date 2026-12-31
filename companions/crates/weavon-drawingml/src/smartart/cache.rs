use super::*;
use crate::transform;

pub(super) fn read(
    xml: &str,
    graph: Option<&solver::Graph<'_>>,
    size: Point,
    theme: &ThemePalette,
    f: &mut Fuel,
) -> Result<Option<EvaluatedDrawing>> {
    let doc = Document::parse(xml, f)?;
    let root = doc.root();
    if root.bool("stale") {
        return Ok(None);
    }
    let Some(tree) = root.find("spTree").or_else(|| root.find("drawing")) else {
        return Err(InvalidGeometry("drawing cache"));
    };
    if !tree.all().any(|n| {
        matches!(
            n.name(),
            "sp" | "wsp" | "pic" | "cxnSp" | "prstGeom" | "custGeom"
        )
    }) {
        return Ok(None);
    }
    if let Some(graph) = graph
        && !graph.matches_cache(tree, f)?
    {
        return Ok(None);
    }
    let mut scene = transform::extract(tree, size, theme, f)?;
    scene.used_smartart_cache = true;
    Ok(Some(scene))
}
