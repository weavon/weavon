//! Compiles a default template COUNT times, for a measurement from outside.
//!
//! ```text
//! cargo build --release -p weavon-templates --example compile_cost
//! /usr/bin/time -l "$CARGO_TARGET_DIR/release/examples/compile_cost" html 1000
//! ```

use weavon_templates::Template;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(format), Some(count)) = (args.next(), args.next()) else {
        return Err("usage: compile_cost FORMAT COUNT".into());
    };
    let count: usize = count.parse()?;
    let source = weavon_data::default_template(&format).ok_or("no default template")?;
    let path = format!("templates/default.{format}");
    let mut bytes = 0;
    for _ in 0..count {
        let template = Template::compile(&path, source, 128, &mut |name| {
            weavon_data::data_file(name)
                .and_then(|text| std::str::from_utf8(text).ok())
                .map(str::to_owned)
                .ok_or_else(|| name.to_owned())
        })?;
        bytes += template.estimated_size();
    }
    println!("{format}: {count} compiles, {bytes} bytes");
    Ok(())
}
