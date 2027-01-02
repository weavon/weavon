use weavon_font_subset::*;
#[test]
fn unicode_sequences_and_ranges() -> Result<()> {
    let mut map = std::collections::BTreeMap::new();
    for (gid, text) in [
        (1, "fi"),
        (2, "😀"),
        (3, "A"),
        (4, "B"),
        (5, "क्ष"),
        (6, "لا"),
    ] {
        map.insert(gid, text.chars().collect());
    }
    for i in 100..301 {
        map.insert(i, vec!['x']);
    }
    let s = to_unicode(&map, &mut Fuel::new(100000, 10000, 4))?;
    for part in [
        "<0001> <00660069>",
        "<0002> <D83DDE00>",
        "<0003> <0004> <0041>",
        "<0005> <0915094D0937>",
        "<0006> <06440627>",
        "100 beginbfchar",
        "5 beginbfchar",
    ] {
        assert!(s.contains(part), "{part}")
    }
    assert!(matches!(
        to_unicode(&map, &mut Fuel::new(1, 10000, 1)),
        Err(Error::Budget(_))
    ));
    Ok(())
}
