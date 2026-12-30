include!("../examples/shared/mod.rs");
#[path = "../examples/shared/rfc.rs"]
mod rfc;

#[test]
fn example_one_updates_page_two_and_its_historical_plot() -> Result<()> {
    let f = &mut budget();
    let record = rfc::checked(rfc::growth(f)?, Outcome::Published, f)?;
    assert!(
        std::str::from_utf8(&record.wire)
            .map_err(|_| Error::Invalid)?
            .contains(r#""kind":"history","period_pairs":["#)
    );
    Ok(())
}
#[test]
fn example_two_retains_every_alert_in_tex() -> Result<()> {
    let f = &mut budget();
    let mut p = rfc::study(f)?;
    let plan = p.plan(f)?;
    assert_eq!(plan.evaluation().alerts.len(), 5);
    assert!(matches!(
        plan.evaluation().after["trend"].value,
        Value::Test(SignTest {
            num: 7,
            den: 32,
            ci_low: -6,
            ci_high: 2,
            ..
        })
    ));
    rfc::checked(p, Outcome::Refused(Refusal::ReviewRequired), f)?;
    Ok(())
}
#[test]
fn genuine_cent_mismatch_has_a_record() -> Result<()> {
    let f = &mut budget();
    rfc::checked(rfc::cent_sum("0.30", f)?, Outcome::Published, f)?;
    rfc::checked(
        rfc::cent_sum("0.31", f)?,
        Outcome::Refused(Refusal::UnevaluatedFormula),
        f,
    )?;
    Ok(())
}
#[test]
fn reused_history_and_cross_file_copy_are_refused() -> Result<()> {
    let f = &mut budget();
    let mut p = rfc::growth(f)?;
    let a = rfc::growth_period(1, 4, f)?;
    let b = rfc::growth_period(2, 4, f)?;
    let c = rfc::growth_period(3, 5, f)?;
    assert_eq!(
        History::bind(&p.base, &p.edges[2], [a.clone(), a.clone(), c.clone()]),
        Err(Error::MissingEvidence)
    );
    p.edges[2].authority = History::bind(&p.base, &p.edges[2], [a.clone(), b.clone(), c.clone()])?;
    assert_eq!(p.plan(f).err(), Some(Error::MissingEvidence));
    p.edges[1].authority = History::bind(&p.base, &p.edges[1], [a, b, c])?;
    assert_eq!(p.plan(f).err(), Some(Error::MissingEvidence));
    Ok(())
}

#[test]
fn an_equally_good_historical_series_blocks_the_plot() -> Result<()> {
    let f = &mut budget();
    let mut p = rfc::growth(f)?;
    p.base = rfc::period(7, 10, true, f)?;
    p.io.sites.insert(
        "other".into(),
        site("data.xlsx#Data/D1", Kind::XlsxCell, "count", 0),
    );
    p.edges[2].authority = History::bind(
        &p.base,
        &p.edges[2],
        [
            rfc::period(1, 5, true, f)?,
            rfc::period(2, 7, true, f)?,
            rfc::period(3, 9, true, f)?,
        ],
    )?;
    assert_eq!(p.plan(f).err(), Some(Error::Ambiguous));
    Ok(())
}

#[test]
fn repeated_reads_and_small_samples_can_be_independently_verified() -> Result<()> {
    let f = &mut budget();
    rfc::checked(rfc::small(f)?, Outcome::Refused(Refusal::ReviewRequired), f)?;
    rfc::checked(
        rfc::repeated(f)?,
        Outcome::Refused(Refusal::UnevaluatedFormula),
        f,
    )?;
    Ok(())
}
