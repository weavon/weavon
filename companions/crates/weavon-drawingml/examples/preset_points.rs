use weavon_drawingml::{PathOp, ThemePalette, default_fuel, evaluate_shape_xml, presets};

fn main() {
    let theme = ThemePalette::default();
    for (w, h) in [
        (914_400, 457_200),
        (6_858_000, 4_572_000),
        (10_000_000, 10_000_000),
    ] {
        for name in presets::names() {
            let xml = format!("<prstGeom prst='{name}'/>");
            let drawing = evaluate_shape_xml(&xml, (w, h), &theme, &mut default_fuel()).unwrap();
            print!("{w} {h} {name}");
            for op in drawing.paths.iter().flat_map(|path| path.ops.iter()) {
                if let PathOp::MoveTo(x, y) | PathOp::LineTo(x, y) = op {
                    print!(" {x},{y}");
                }
            }
            println!();
        }
    }
}
