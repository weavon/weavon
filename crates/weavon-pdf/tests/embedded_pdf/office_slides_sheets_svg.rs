use super::*;

fn svg_pdf(svg: &str) -> (Vec<u8>, Context) {
    let mut context = media_context(&[("art.svg", svg.as_bytes())]);
    let document = doc(&[], vec![Block::Para(vec![image("art.svg", "Art", &[])])]);
    let pdf = render_with(&document, &mut context);
    (pdf, context)
}

#[test]
fn svg_gradients_and_masks_are_native_shadings_and_soft_masks() {
    let (pdf, context) = svg_pdf(
        r##"<svg width="120" height="60"><defs>
<linearGradient id="l"><stop offset="0" stop-color="#f00"/><stop offset="1" stop-color="#00f"/></linearGradient>
<radialGradient id="r"><stop offset="0" stop-color="#fff"/><stop offset="1" stop-color="#080"/></radialGradient>
<mask id="m"><rect width="120" height="60" fill="url(#w)"/></mask>
<linearGradient id="w"><stop offset="0" stop-color="#000"/><stop offset="1" stop-color="#fff"/></linearGradient></defs>
<rect width="50" height="50" fill="url(#l)"/>
<circle cx="80" cy="30" r="25" fill="none" stroke-width="4" stroke="url(#r)"/>
<rect x="50" width="60" height="50" fill="#048" mask="url(#m)"/></svg>"##,
    );
    let body = text(&pdf);
    assert!(body.contains("/ShadingType 2"), "a linear gradient");
    assert!(body.contains("/ShadingType 3"), "a radial gradient");
    assert!(body.contains("/SMask << /Type /Mask /S /Luminosity /G"));
    assert_eq!(codes(&context), [""; 0]);
}

#[test]
fn svg_shadows_and_data_images_become_image_objects_with_real_text() {
    let photo = png_rows(
        2,
        2,
        &[vec![255, 0, 0, 0, 255, 0], vec![0, 0, 255, 9, 9, 9]],
        0,
    );
    let svg = format!(
        r##"<svg width="120" height="60"><filter id="s"><feDropShadow dx="3" dy="3" stdDeviation="2"/></filter>
<filter id="b"><feGaussianBlur stdDeviation="1"/></filter>
<g filter="url(#s)"><rect width="50" height="30" fill="#c30"/><text x="5" y="20">Shadowed</text></g>
<text x="5" y="50" filter="url(#b)">Blurred</text>
<image x="70" y="5" width="40" height="40" href="data:image/png;base64,{}"/></svg>"##,
        weavon_archive::media::base64_encode(&photo)
    );
    let (pdf, context) = svg_pdf(&svg);
    let body = text(&pdf);
    assert!(body.contains("(Shadowed) Tj"), "the source keeps its text");
    assert!(!body.contains("(Blurred) Tj"), "a blur is an image");
    let images = body.matches("/Subtype /Image").count();
    assert_eq!(
        images, 5,
        "two filter results with alpha, and the PNG image"
    );
    assert_eq!(body.matches("/SMask ").count(), 2);
    assert_eq!(codes(&context), [""; 0]);
}
