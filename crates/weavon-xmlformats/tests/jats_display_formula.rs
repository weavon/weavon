//! Compares JATS display formulas with stored results of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use std::process::{Command, Stdio};

use weavon_core::{Context, Reader, ReaderOptions, Sources};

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
    use std::io::Write as _;
    let oracle = std::env::var_os("WEAVON_ORACLE_PANDOC").ok_or("no oracle path")?;
    for (input, expected) in cases()? {
        let mut child = Command::new(&oracle)
            .args(["-f", "jats", "-t", "json"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        child
            .stdin
            .take()
            .ok_or("no input pipe")?
            .write_all(input.as_bytes())?;
        let output = child.wait_with_output()?;
        assert_eq!(
            String::from_utf8(output.stdout)?.trim_end(),
            expected,
            "{input}"
        );
    }
    Ok(())
}
