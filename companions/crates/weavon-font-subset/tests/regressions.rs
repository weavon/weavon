#[cfg(test)]
mod common;
use common::*;
use weavon_font_subset::*;

fn cut(data: &[u8], text: &str) -> Result<Subset> {
    subset(data, &SubsetRequest::text(text), &mut fuel())
}

#[test]
fn corrupt_subtable_does_not_leak_substitutions_or_cancel_neighbors() -> Result<()> {
    let invalid = single(&[(1, 5), (2, 400)]);
    let valid = single(&[(1, 3)]);
    let gsub = simple(vec![(1, 0, vec![invalid, valid])], &[0]);
    let bytes = font(6, &[(97, 1), (98, 2)], vec![(*b"GSUB", gsub)]);
    let s = cut(&bytes, "ab")?;
    assert_eq!(
        s.old_to_new.keys().copied().collect::<Vec<_>>(),
        [0, 1, 2, 3]
    );
    assert_eq!(s.report.dropped_subtables, [(*b"GSUB", 0, 0)].into());
    assert_eq!(hb(&s.font, "ab", &[])[0].0, 3);
    Ok(())
}

#[test]
fn duplicate_coverage_keeps_the_original_index() -> Result<()> {
    let gsub = simple(vec![(1, 0, vec![single(&[(1, 3), (1, 4), (2, 5)])])], &[0]);
    let bytes = font(6, &[(97, 1), (98, 2)], vec![(*b"GSUB", gsub)]);
    let s = cut(&bytes, "ab")?;
    assert_eq!(
        s.old_to_new.keys().copied().collect::<Vec<_>>(),
        [0, 1, 2, 3, 5]
    );
    assert_eq!(
        hb(&s.font, "ab", &[])
            .iter()
            .map(|x| x.0)
            .collect::<Vec<_>>(),
        [3, 4]
    );
    Ok(())
}

#[test]
fn exact_clusters_and_reverse_text_have_distinct_priorities() -> Result<()> {
    let data = font(
        5,
        &[(0, 1), (9, 1), (32, 1), (97, 2), (102, 3), (0xfb01, 4)],
        vec![],
    );
    let req = SubsetRequest::shaped([(4, "fi"), (2, "α"), (2, "a"), (1, "")]);
    let s = subset(&data, &req, &mut fuel())?;
    assert_eq!(s.new_to_unicode[&1], [' ']);
    assert_eq!(s.new_to_unicode[&2], ['α']);
    assert_eq!(s.new_to_unicode[&3], ['f', 'i']);
    assert_eq!(s.old_to_new.len(), 4);
    let mut req = SubsetRequest::text("fi");
    req.glyph_ids.insert(4);
    let s = subset(&data, &req, &mut fuel())?;
    assert_eq!(s.new_to_unicode[&s.old_to_new[&4]], ['f', 'i']);
    assert_eq!(s.report.unmapped_codepoints, ['i'].into());
    Ok(())
}

#[test]
fn conflicts_in_different_lookups_resolve_in_the_same_order() -> Result<()> {
    let mut lookups = vec![
        (1, 0, vec![single(&[(1, 3)])]),
        (1, 0, vec![single(&[(2, 3)])]),
    ];
    for _ in 0..2 {
        let data = font(
            4,
            &[(97, 1), (98, 2)],
            vec![(*b"GSUB", simple(lookups.clone(), &[0, 1]))],
        );
        assert_eq!(cut(&data, "ab")?.new_to_unicode[&3], ['a']);
        lookups.reverse();
    }
    Ok(())
}

#[test]
fn oversized_pair_matrix_is_split_at_first_glyph_boundaries() -> Result<()> {
    let ids: Vec<_> = (1..=100).collect();
    let mut sub = w16(&[2, 0, 20, 0, 0, 0, 100, 140]);
    for _ in 0..14000 {
        sub.extend(w16(&[65526, 0]));
    }
    let classes = |n| w16(&[&[1, 1, n], &(0..n).collect::<Vec<_>>()[..]].concat());
    let pair = tie(
        sub,
        &[2, 8, 10],
        &[Some(cov(&ids)), Some(classes(100)), Some(classes(140))],
    );
    let pos = layout(
        vec![(2, 0, vec![pair])],
        &[(*b"kern", vec![0])],
        &[(*b"DFLT", vec![0], vec![])],
    );
    let chars: Vec<_> = (1..=140).map(|g| (0x4e00 + u32::from(g), g)).collect();
    let data = font(141, &chars, vec![(*b"GPOS", pos)]);
    let text: String = chars
        .iter()
        .filter_map(|&(c, _)| char::from_u32(c))
        .collect();
    let s = cut(&data, &text)?;
    let gpos = table(&s.font, b"GPOS").ok_or(Error::Invalid)?;
    let list = u(gpos, 8);
    let lookup = list + u(gpos, list + 2);
    assert_eq!(u(gpos, lookup), 9);
    assert!(u(gpos, lookup + 4) >= 2);
    for sample in ["\u{4e01}\u{4e02}", "\u{4e64}\u{4e02}"] {
        let original = hb(&data, sample, &[]);
        assert_eq!(original[0].1[0], 490 + 10 * i32::from(original[0].0));
        assert_eq!(hb(&s.font, sample, &[]), original);
    }
    Ok(())
}

#[test]
fn unicode_closure_includes_hangul_lao_and_canonical_pairs() -> Result<()> {
    let chars = [
        'a', 'é', 'e', '\u{301}', '\u{eb3}', '\u{ecd}', '\u{eb2}', '각', '가', 'ᄀ', 'ᅡ', 'ᆨ', '∈',
        '∋',
    ];
    let mut mapping: Vec<_> = chars
        .iter()
        .enumerate()
        .map(|(i, &c)| (c as u32, i as u16 + 1))
        .collect();
    mapping.sort();
    let data = font(15, &mapping, vec![]);
    for text in ["e\u{301}ຳ각∈", "éຳ각∋"] {
        let s = cut(&data, text)?;
        assert_eq!(
            s.old_to_new.keys().copied().collect::<Vec<_>>(),
            [0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
        );
    }
    Ok(())
}

#[test]
fn kern_unsupported_subtable_is_reported_and_format_zero_survives() -> Result<()> {
    let kern = w16(&[0, 2, 0, 6, 0x201, 0, 20, 1, 1, 6, 0, 0, 1, 3, 65436]);
    let data = font(4, &[(97, 1), (98, 3)], vec![(*b"kern", kern)]);
    let s = cut(&data, "ab")?;
    assert_eq!(s.report.dropped_subtables, [(*b"kern", 0, 0)].into());
    assert_eq!(hb(&s.font, "ab", &[])[0].1[0], 460);
    Ok(())
}

#[test]
fn symbol_aliases_work_in_both_directions() -> Result<()> {
    for c in [0x41, 0xf041] {
        let data = font(4, &[], vec![(*b"cmap", cmap(3, 0, &[(c, 3)]))]);
        let s = cut(&data, "A\u{f041}Ω")?;
        assert_eq!(s.report.unmapped_codepoints, ['Ω'].into());
        assert_eq!(
            hb(&s.font, "A\u{f041}", &[])
                .iter()
                .map(|g| g.0)
                .collect::<Vec<_>>(),
            [1, 1]
        );
    }
    Ok(())
}

#[test]
fn vertical_origin_exceptions_follow_the_dense_map() -> Result<()> {
    let data = font(
        6,
        &[(97, 4)],
        vec![(*b"VORG", w16(&[1, 0, 880, 2, 2, 900, 4, 920]))],
    );
    assert_eq!(
        table(&cut(&data, "a")?.font, b"VORG"),
        Some(w16(&[1, 0, 880, 1, 1, 920]).as_slice())
    );
    Ok(())
}

#[test]
fn sbix_references_keep_the_target_and_rewrite_its_id() -> Result<()> {
    let mut sbix = w16(&[1, 1, 0, 1, 0, 12, 20, 72, 0, 24, 0, 24, 0, 24, 0, 36, 0, 46]);
    sbix.extend(b"\0\0\0\0png data\0\0\0\0dupe\0\x02");
    let data = font(4, &[(97, 3)], vec![(*b"sbix", sbix.clone())]);
    let s = cut(&data, "a")?;
    assert_eq!(s.old_to_new.keys().copied().collect::<Vec<_>>(), [0, 2, 3]);
    let images = table(&s.font, b"sbix").ok_or(Error::Invalid)?;
    assert!(images.ends_with(b"dupe\0\x01"));
    sbix[52..56].copy_from_slice(b"????");
    let data = font(4, &[(97, 3)], vec![(*b"sbix", sbix)]);
    assert_eq!(cut(&data, "a"), Err(Error::Unsupported(*b"sbix")));
    Ok(())
}

#[test]
fn colr_layers_and_svg_references_follow_the_dense_map() -> Result<()> {
    let colr = w16(&[0, 1, 0, 14, 0, 20, 1, 4, 0, 1, 2, 0]);
    let xml = br##"<svg><g id="glyph4"><use href="#glyph2"/></g><g id="glyph2"/></svg>"##;
    let mut svg = w16(&[0, 0, 10, 0, 0, 1, 2, 4, 0, 14, 0, xml.len() as u16]);
    svg.extend(xml);
    let cpal = w16(&[0, 1, 1, 1, 0, 14, 0, 0, 255]);
    let data = font(
        6,
        &[(97, 4)],
        vec![(*b"COLR", colr), (*b"CPAL", cpal.clone()), (*b"SVG ", svg)],
    );
    let s = cut(&data, "a")?;
    assert_eq!(table(&s.font, b"CPAL"), Some(cpal.as_slice()));
    assert_eq!(
        table(&s.font, b"COLR"),
        Some(w16(&[0, 1, 0, 14, 0, 20, 1, 2, 0, 1, 1, 0]).as_slice())
    );
    let svg = table(&s.font, b"SVG ").ok_or(Error::Invalid)?;
    assert_eq!((u(svg, 12), u(svg, 14)), (1, 2));
    assert!(
        svg.ends_with(br##"<svg><g id="glyph2"><use href="#glyph1"/></g><g id="glyph1"/></svg>"##)
    );
    Ok(())
}

#[test]
fn cbdt_indexes_only_the_retained_bitmap() -> Result<()> {
    let mut loc = w16(&[3, 0, 0, 1, 0, 56, 0, 28, 0, 1, 0, 0]);
    loc.resize(48, 0);
    loc.extend(w16(&[
        2, 3, 0x1010, 0x2001, 2, 3, 0, 8, 1, 17, 0, 4, 0, 12, 0, 24, 0, 36,
    ]));
    let mut cbdt = w16(&[3, 0]);
    cbdt.extend([1; 12]);
    cbdt.extend([2; 12]);
    cbdt.extend([3; 12]);
    let data = font(4, &[(97, 3)], vec![(*b"CBLC", loc), (*b"CBDT", cbdt)]);
    let s = cut(&data, "a")?;
    assert_eq!(
        table(&s.font, b"CBDT"),
        Some([w16(&[3, 0]), vec![3; 12]].concat().as_slice())
    );
    let loc = table(&s.font, b"CBLC").ok_or(Error::Invalid)?;
    assert_eq!((u(loc, 48), u(loc, 50), long(loc, 68)), (1, 1, 4));
    assert_eq!(cut(&s.font, "a")?.report.tables[b"CBDT"], 16);
    Ok(())
}

#[test]
fn unreadable_optional_tables_are_reported_and_required_tables_still_fail() -> Result<()> {
    let data = font(
        4,
        &[(97, 1)],
        vec![
            (*b"GSUB", vec![0]),
            (*b"GDEF", vec![0]),
            (*b"MATH", vec![0]),
        ],
    );
    let subset = cut(&data, "a")?;
    for tag in [b"GSUB", b"GDEF", b"MATH"] {
        assert!(!subset.report.tables.contains_key(tag));
        assert!(
            subset
                .report
                .dropped_subtables
                .contains(&(*tag, u16::MAX, u16::MAX))
        );
    }
    let invalid = font(4, &[(97, 1)], vec![(*b"head", vec![0])]);
    assert_eq!(cut(&invalid, "a"), Err(Error::Invalid));
    Ok(())
}

#[test]
fn unsupported_colour_only_rejects_a_selected_paint() -> Result<()> {
    let mut colr = w16(&[1, 0, 0, 0, 0, 0, 0, 0, 34]);
    colr.resize(34, 0);
    colr.extend(w16(&[0, 1, 3, 0, 10]));
    let data = font(4, &[(97, 1), (98, 3)], vec![(*b"COLR", colr)]);
    assert!(!cut(&data, "a")?.report.tables.contains_key(b"COLR"));
    assert_eq!(cut(&data, "b"), Err(Error::Unsupported(*b"COLR")));
    let mut svg = w16(&[0, 0, 10, 0, 0, 1, 3, 3, 0, 14, 0, 2]);
    svg.extend([0x1f, 0x8b]);
    let data = font(4, &[(97, 1), (98, 3)], vec![(*b"SVG ", svg)]);
    assert!(!cut(&data, "a")?.report.tables.contains_key(b"SVG "));
    assert_eq!(cut(&data, "b"), Err(Error::Unsupported(*b"SVG ")));
    Ok(())
}

#[test]
fn copyright_licence_and_url_survive_together() -> Result<()> {
    let mut names = w16(&[0, 3, 42]);
    for (i, id) in [0, 13, 14].into_iter().enumerate() {
        names.extend(w16(&[3, 1, 0x409, id, 2, i as u16 * 2]));
    }
    names.extend(w16(&[67, 76, 85]));
    let data = font(3, &[(97, 2)], vec![(*b"name", names.clone())]);
    let s = cut(&data, "a")?;
    assert_eq!(table(&s.font, b"name"), Some(names.as_slice()));
    Ok(())
}

#[test]
fn constant_cmap_ranges_keep_the_requested_characters() -> Result<()> {
    let mut map = cmap(3, 10, &[(0, 4), (0x10000, 2)]);
    map[12..14].copy_from_slice(&13u16.to_be_bytes());
    map[32..36].copy_from_slice(&0xd7ffu32.to_be_bytes());
    let data = font(5, &[], vec![(*b"cmap", map)]);
    let mut request = SubsetRequest::text("א)");
    request.glyph_ids.insert(2);
    let s = subset(&data, &request, &mut fuel())?;
    assert!(s.report.unmapped_codepoints.is_empty());
    assert_eq!(s.new_to_unicode[&1], ['𐀀']);
    assert_eq!(s.new_to_unicode[&2], [')']);
    assert_eq!(
        hb(&s.font, "א)", &[])
            .iter()
            .map(|g| g.0)
            .collect::<Vec<_>>(),
        [2, 2]
    );
    assert_eq!(cut(&data, "a b")?.new_to_unicode[&1], [' ']);
    Ok(())
}

#[test]
fn kerx_pairs_replace_legacy_pairs_and_report_unsupported_formats() -> Result<()> {
    let kern = w16(&[0, 1, 0, 20, 1, 1, 6, 0, 0, 1, 3, 65436]);
    let kerx = w16(&[
        3, 0, 0, 2, 0, 12, 0, 4, 0, 0, 0, 34, 0, 0, 0, 0, 0, 1, 0, 6, 0, 0, 0, 0, 1, 3, 65486,
    ]);
    let data = font(
        4,
        &[(97, 1), (98, 3)],
        vec![(*b"kern", kern), (*b"kerx", kerx)],
    );
    let s = cut(&data, "ab")?;
    assert_eq!(s.report.dropped_subtables, [(*b"kerx", 0, 0)].into());
    assert_eq!(hb(&s.font, "ab", &[])[0].1[0], 485);
    Ok(())
}

#[test]
fn unicode_mappings_precede_symbol_aliases_and_direct_symbol_entries() -> Result<()> {
    let uni = cmap(0, 3, &[(97, 1), (98, 2)]);
    let sym = cmap(3, 0, &[(98, 3), (0xf061, 4), (0xf063, 5), (0x10000, 6)]);
    let mut t = w16(&[0, 2, 0, 3, 0, 20, 3, 0, 0, (8 + uni.len()) as u16]);
    t.extend(&uni[12..]);
    t.extend(&sym[12..]);
    let data = font(7, &[], vec![(*b"cmap", t)]);
    let mut by_id = SubsetRequest::default();
    by_id.glyph_ids.extend(1..=5);
    for request in [SubsetRequest::text("abc"), by_id] {
        let s = subset(&data, &request, &mut fuel())?;
        let ids: Vec<_> = hb(&s.font, "abc", &[]).iter().map(|g| g.0).collect();
        assert_eq!(ids, [s.old_to_new[&1], s.old_to_new[&2], s.old_to_new[&5]]);
    }
    Ok(())
}

#[test]
fn deep_context_preserves_inputs_for_later_calls() -> Result<()> {
    let mut lookups = vec![(6, 0, vec![chain(&[&[1]], &[(0, 1), (0, 41)])])];
    for target in 2..=40 {
        lookups.push((6, 0, vec![chain(&[&[1]], &[(0, target)])]));
    }
    lookups.push((1, 0, vec![single(&[(1, 5)])]));
    lookups.push((1, 0, vec![single(&[(5, 6)])]));
    let data = font(7, &[(97, 1)], vec![(*b"GSUB", simple(lookups, &[0]))]);
    assert_eq!(hb(&data, "a", &[])[0].0, 6);
    let s = cut(&data, "a")?;
    assert_eq!(hb(&s.font, "a", &[])[0].0, s.old_to_new[&6]);
    Ok(())
}
