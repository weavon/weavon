use crate::{
    MAX_PDF_OPS_BYTES, PdfResources, PdfXObjectData, SvgLimits, emit_pdf_with_effects,
    parse_svg_with_effects,
};

pub(super) fn effects_pdf(body: &str) -> (String, PdfResources) {
    let svg = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="80" height="40">{body}</svg>"#
    );
    let (scene, notices) = parse_svg_with_effects(svg.as_bytes(), &SvgLimits::default()).unwrap();
    assert!(notices.is_empty(), "{notices:?}");
    let mut ops = String::new();
    let resources =
        emit_pdf_with_effects(&scene, &mut ops, None, MAX_PDF_OPS_BYTES, &|| true).unwrap();
    assert_names_resolve(&ops, &resources);
    (ops, resources)
}

pub(super) fn assert_names_resolve(ops: &str, resources: &PdfResources) {
    let forms = resources
        .xobjects
        .iter()
        .filter_map(|object| match &object.data {
            PdfXObjectData::Form(content) => Some(content.as_str()),
            PdfXObjectData::Image(_) => None,
        });
    let cells = resources.patterns.iter().map(|p| p.content.as_str());
    for stream in std::iter::once(ops).chain(forms).chain(cells) {
        let words: Vec<&str> = stream.split_ascii_whitespace().collect();
        for pair in words.windows(2) {
            let Some(name) = pair[0].strip_prefix('/') else {
                continue;
            };
            let is_known = match pair[1] {
                "sh" => resources.shadings.iter().any(|s| s.name == name),
                "Do" => resources.xobjects.iter().any(|x| x.name == name),
                "gs" => {
                    resources.gstates.iter().any(|g| g.name == name)
                        || resources.soft_masks.iter().any(|m| m.name == name)
                }
                "scn" | "SCN" => {
                    resources.patterns.iter().any(|p| p.name == name)
                        || resources.shading_patterns.iter().any(|p| p.name == name)
                }
                _ => true,
            };
            assert!(is_known, "/{name} {} has no resource", pair[1]);
        }
        let count = |operator: &str| words.iter().filter(|word| **word == operator).count();
        assert_eq!(count("q"), count("Q"), "{stream}");
    }
}
