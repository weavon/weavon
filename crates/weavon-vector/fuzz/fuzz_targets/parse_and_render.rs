#![no_main]
//! Fuzzes SVG parsing with and without effects, PDF emission, anti-aliased
//! rasterization, and PNG encoding with tight resource limits.

use libfuzzer_sys::fuzz_target;
use weavon_vector::{
    SvgLimits, emit_pdf, emit_pdf_with_effects, encode_png, parse_svg, parse_svg_with_effects,
    render,
};

fuzz_target!(|data: &[u8]| {
    let limits = SvgLimits {
        max_bytes: 64 * 1024,
        max_elements: 1_024,
        max_depth: 32,
        max_path_segments: 8_192,
        max_use_expansions: 64,
        max_raster_dim: 256,
    };
    let Ok((scene, _unsupported)) = parse_svg(data, &limits) else {
        return;
    };
    let mut pdf = String::new();
    let _ = emit_pdf(&scene, &mut pdf, None);
    let Ok((scene, _unsupported)) = parse_svg_with_effects(data, &limits) else {
        return;
    };
    let mut pdf = String::new();
    let _ = emit_pdf_with_effects(&scene, &mut pdf, None, 1024 * 1024, &|| true);
    if let Ok(rgba) = render(&scene, 1.0, &limits, None) {
        let _ = encode_png(&rgba);
    }
});
