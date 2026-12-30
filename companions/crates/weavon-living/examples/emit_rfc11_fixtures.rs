include!("shared/mod.rs");
#[path = "shared/rfc.rs"]
mod rfc;
use std::{fs, path::PathBuf};
fn main() -> std::result::Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(
        std::env::args_os()
            .nth(1)
            .ok_or("supply a fixture directory")?,
    );
    fs::create_dir_all(&out)?;
    for (i, case) in CASES.into_iter().enumerate() {
        let record = run(case, i, None, &mut weavon_living::budget())?;
        let path = out.join(format!("{case:?}.json"));
        fs::write(&path, &record.wire)?;
        println!(
            "{case:?} {:?} bytes={}",
            record.commit.outcome,
            record.wire.len()
        );
    }
    let f = &mut budget();
    for (name, p, expected) in [
        (
            "RepeatedReference",
            rfc::repeated(f)?,
            Outcome::Refused(Refusal::UnevaluatedFormula),
        ),
        (
            "InsufficientSample",
            rfc::small(f)?,
            Outcome::Refused(Refusal::ReviewRequired),
        ),
        ("CentSum", rfc::cent_sum("0.30", f)?, Outcome::Published),
        ("Example1", rfc::growth(f)?, Outcome::Published),
        (
            "Example2",
            rfc::study(f)?,
            Outcome::Refused(Refusal::ReviewRequired),
        ),
        (
            "CacheMismatch",
            rfc::cent_sum("0.31", f)?,
            Outcome::Refused(Refusal::UnevaluatedFormula),
        ),
    ] {
        let record = rfc::checked(p, expected, f)?;
        fs::write(out.join(format!("{name}.json")), &record.wire)?;
        println!(
            "{name} {:?} bytes={}",
            record.commit.outcome,
            record.wire.len()
        );
    }
    Ok(())
}
