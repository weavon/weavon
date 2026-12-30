mod support;
use std::{env, fs, path::PathBuf};
fn review_cases() -> weavon_office_merge::Result<[(&'static str, weavon_office_merge::Merge); 2]> {
    use support::{X, cell, row, sheet, word};
    use weavon_office_merge::merge;
    let cells = |a: &str, b: &str| sheet(&row(1, &(cell("A1", a) + &cell("B1", b))));
    let identical = merge(&cells("10", "0")?, &cells("20", "10")?, &cells("10", "10")?)?;
    let para = r#"<w:p w14:paraId="00000001"><w:r><w:t>Hi</w:t></w:r></w:p>"#;
    let base = word(para)?;
    let mixed = word(&format!(r#"{para}<x:sheet xmlns:x="{X}" sheetId="1"/>"#))?;
    Ok([
        ("xlsx-identical-paste", identical),
        ("docx-embedded-sheet", merge(&base, &mixed, &base)?),
    ])
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = PathBuf::from(env::args_os().nth(1).ok_or("Pass an output directory")?);
    fs::create_dir_all(&dir)?;
    for (name, merged) in support::fixtures()?.into_iter().chain(review_cases()?) {
        let report = merged.report.canonical_json();
        fs::write(dir.join(format!("{name}.json")), report)?;
        println!(
            "{name} {} bytes, {} conflicts",
            report.len(),
            merged.report.conflicts.len()
        );
    }
    Ok(())
}
