#[path = "../tests/common/mod.rs"]
pub mod common;
use common::*;
use std::{fs, path::PathBuf};
use weavon_flow::LayoutDocument;
use weavon_word_layout::default_fuel;

fn main() {
    let out = PathBuf::from(std::env::args_os().nth(1).expect("output directory"));
    fs::create_dir_all(&out).unwrap();
    let mut fixtures = Vec::new();
    for n in [12, 14, 15] {
        fixtures.push((
            format!("mode-{n}"),
            doc(&p("layout").repeat(60), &mode(n), &[]),
        ));
    }
    let float = format!("{}{}{}", p("before"), table(true, 5, 24), page(200, 98));
    let drawing = format!(
        "<w:p>{}<w:r><w:t>wrapped body</w:t></w:r></w:p>",
        anchor(1, "Through", 90, 60, 0, 0)
    );
    let omml = "<w:p><m:oMathPara><m:oMath><m:rad><m:e><m:r><m:t>abc</m:t></m:r></m:e></m:rad></m:oMath></m:oMathPara></w:p>";
    let cjk = r#"<w:p><w:pPr><w:kinsoku/><w:overflowPunct/></w:pPr><w:r><w:t>日本語。日本語。</w:t></w:r></w:p><w:p><w:pPr><w:bidi/></w:pPr><w:r><w:t>سلام 12</w:t></w:r></w:p>"#;
    for (name, body) in [
        ("floating-table", float.as_str()),
        ("anchor", &drawing),
        ("omml", omml),
        ("cjk-rtl", cjk),
    ] {
        fixtures.push((name.to_owned(), doc(body, &mode(15), &[])));
    }
    fixtures.extend(controls::load());
    for (name, bytes) in fixtures {
        let result = render(&bytes);
        let text = std::str::from_utf8(&result.rfc13_json).unwrap();
        let layout = LayoutDocument::from_json_verified(text, &mut default_fuel()).unwrap();
        assert_eq!(layout.to_json(&mut default_fuel()).unwrap(), text);
        fs::write(out.join(format!("{name}.json")), text).unwrap();
        println!(
            "{name} pages={} anchors={} atoms={} steps={}",
            layout.page_count,
            result.replay.anchors.len(),
            result.atoms.len(),
            result.replay.steps_executed
        );
    }
}
