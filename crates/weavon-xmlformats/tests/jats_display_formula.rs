//! Compares JATS display formulas with stored results of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_core::{Context, Reader, ReaderOptions, Sources};
use weavon_testkit::parity::{oracle_text, root};

type TestResult = Result<(), Box<dyn std::error::Error>>;

fn cases() -> Result<Vec<(String, String)>, Box<dyn std::error::Error>> {
    let cases: Vec<serde_json::Value> =
        serde_json::from_str(include_str!("jats_display_formula.json"))?;
    let field = |case: &serde_json::Value, name: &str| {
        case[name]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("no {name} in {case}"))
    };
    let mut out = Vec::new();
    for case in &cases {
        let input = format!(
            r#"<article xmlns:xlink="http://www.w3.org/1999/xlink" xmlns:mml="http://www.w3.org/1998/Math/MathML"><body>{}</body></article>"#,
            field(case, "body")?
        );
        out.push((input, field(case, "json")?));
    }
    Ok(out)
}

#[test]
fn compat_display_formulas_match_the_stored_pandoc_results() -> TestResult {
    let Some(Reader::Text(reader)) = weavon_xmlformats::reader("jats") else {
        return Err("no text reader for jats".into());
    };
    let cases = cases()?;
    assert!(!cases.is_empty());
    for (input, expected) in cases {
        let doc = reader.read(
            &Sources::from_text(&input),
            &ReaderOptions::default(),
            &mut Context::pure(),
        )?;
        assert_eq!(weavon_ast::json::to_json(&doc), expected, "{input}");
    }
    Ok(())
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn the_stored_results_match_the_oracle() -> TestResult {
    for (input, expected) in cases()? {
        let output = oracle_text(&["-f", "jats", "-t", "json"], &input, &root())?;
        assert_eq!(output.trim_end(), expected, "{input}");
    }
    Ok(())
}
