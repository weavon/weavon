use super::*;

fn build_synthetic_cjk_ttf(chars: &str, centered_tc: bool) -> Vec<u8> {
    let mut uniq: Vec<char> = chars.chars().filter(|c| !c.is_ascii()).collect();
    uniq.sort_unstable();
    uniq.dedup();
    let n = (1 + uniq.len()) as u16;

    let make_rect = |x0: i16, y0: i16, x1: i16, y1: i16| -> Vec<u8> {
        let pts = [(x0, y0), (x0, y1), (x1, y1), (x1, y0)];
        let mut g = Vec::new();
        g.extend(1i16.to_be_bytes());
        for v in [x0, y0, x1, y1] {
            g.extend(v.to_be_bytes());
        }
        g.extend(3u16.to_be_bytes());
        g.extend(0u16.to_be_bytes());
        g.extend([1u8; 4]);
        let mut px = 0i16;
        for &(x, _) in &pts {
            g.extend((x - px).to_be_bytes());
            px = x;
        }
        let mut py = 0i16;
        for &(_, y) in &pts {
            g.extend((y - py).to_be_bytes());
            py = y;
        }
        g
    };

    let mut glyf = Vec::new();
    let mut loca = Vec::new();
    let mut hmtx = Vec::new();
    let mut push_glyph = |adv: u16, x0: i16, y0: i16, x1: i16, y1: i16| {
        loca.extend((glyf.len() as u32).to_be_bytes());
        glyf.extend(make_rect(x0, y0, x1, y1));
        while glyf.len() % 4 != 0 {
            glyf.push(0);
        }
        hmtx.extend(adv.to_be_bytes());
        hmtx.extend(x0.to_be_bytes());
    };
    push_glyph(500, 50, 0, 450, 700); // GID 0: .notdef
    for &c in &uniq {
        let cls = cjk::classify_char(c);
        let (x0, x1) = match cls {
            CjkClass::OpenPunct => (500, 920),
            CjkClass::Stop | CjkClass::Comma | CjkClass::ColonSemi if centered_tc => (360, 640),
            CjkClass::ClosePunct
            | CjkClass::Stop
            | CjkClass::Comma
            | CjkClass::ColonSemi
            | CjkClass::Dividing => (60, 460),
            CjkClass::MiddleDot => (380, 620),
            _ => (50, 950),
        };
        push_glyph(1000, x0, 0, x1, 800);
    }
    loca.extend((glyf.len() as u32).to_be_bytes());

    // Format 12 cmap: one group per char for exact 1:1 GID mapping.
    let mut sub = Vec::new();
    sub.extend(12u16.to_be_bytes());
    sub.extend(0u16.to_be_bytes());
    let sub_len = (16 + uniq.len() * 12) as u32;
    sub.extend(sub_len.to_be_bytes());
    sub.extend(0u32.to_be_bytes());
    sub.extend((uniq.len() as u32).to_be_bytes());
    for (i, &c) in uniq.iter().enumerate() {
        let cp = u32::from(c);
        sub.extend(cp.to_be_bytes());
        sub.extend(cp.to_be_bytes());
        sub.extend(((i + 1) as u32).to_be_bytes());
    }
    let mut cmap = Vec::new();
    cmap.extend([0u16, 1, 3, 10].iter().flat_map(|v| v.to_be_bytes()));
    cmap.extend(12u32.to_be_bytes());
    cmap.extend(sub);

    let mut head = vec![0u8; 54];
    head[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    head[12..16].copy_from_slice(&0x5F0F_3CF5u32.to_be_bytes());
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    head[36..38].copy_from_slice(&0i16.to_be_bytes());
    head[38..40].copy_from_slice(&(-120i16).to_be_bytes());
    head[40..42].copy_from_slice(&1000i16.to_be_bytes());
    head[42..44].copy_from_slice(&880i16.to_be_bytes());
    head[50..52].copy_from_slice(&1u16.to_be_bytes());

    let mut hhea = vec![0u8; 36];
    hhea[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    hhea[4..6].copy_from_slice(&880i16.to_be_bytes());
    hhea[6..8].copy_from_slice(&(-120i16).to_be_bytes());
    hhea[34..36].copy_from_slice(&n.to_be_bytes());

    let mut maxp = vec![0u8; 32];
    maxp[0..4].copy_from_slice(&0x0001_0000u32.to_be_bytes());
    maxp[4..6].copy_from_slice(&n.to_be_bytes());

    let mut os2 = vec![0u8; 96];
    os2[0..2].copy_from_slice(&4u16.to_be_bytes());
    os2[4..6].copy_from_slice(&400u16.to_be_bytes());
    os2[68..70].copy_from_slice(&880i16.to_be_bytes());
    os2[70..72].copy_from_slice(&(-120i16).to_be_bytes());
    os2[74..76].copy_from_slice(&880u16.to_be_bytes());
    os2[76..78].copy_from_slice(&120u16.to_be_bytes());

    let mut post = vec![0u8; 32];
    post[0..4].copy_from_slice(&0x0003_0000u32.to_be_bytes());

    let mut tables: Vec<([u8; 4], Vec<u8>)> = vec![
        (*b"OS/2", os2),
        (*b"cmap", cmap),
        (*b"glyf", glyf),
        (*b"head", head),
        (*b"hhea", hhea),
        (*b"hmtx", hmtx),
        (*b"loca", loca),
        (*b"maxp", maxp),
        (*b"post", post),
    ];
    tables.sort_by_key(|(tag, _)| *tag);
    let num_tables = tables.len() as u16;
    let mut out = Vec::new();
    out.extend(0x0001_0000u32.to_be_bytes());
    out.extend(num_tables.to_be_bytes());
    out.extend(128u16.to_be_bytes());
    out.extend(3u16.to_be_bytes());
    out.extend(((num_tables * 16).saturating_sub(128)).to_be_bytes());
    let mut offset = 12usize + tables.len() * 16;
    let mut body = Vec::new();
    for (tag, data) in tables {
        let len = data.len() as u32;
        let mut sum = 0u32;
        for chunk in data.chunks(4) {
            let mut b = [0u8; 4];
            b[..chunk.len()].copy_from_slice(chunk);
            sum = sum.wrapping_add(u32::from_be_bytes(b));
        }
        out.extend(tag);
        out.extend(sum.to_be_bytes());
        out.extend((offset as u32).to_be_bytes());
        out.extend(len.to_be_bytes());
        body.extend(&data);
        while body.len() % 4 != 0 {
            body.push(0);
        }
        offset = 12 + num_tables as usize * 16 + body.len();
    }
    out.extend(body);
    out
}

fn cjk_test_typeset(chars: &str, centered_tc: bool) -> Result<(Typeset, StyleId)> {
    use crate::font::{FontFile, Role};
    use weavon_core::{CompatMode, PureHost};

    let mut host = PureHost::default();
    host.files.insert(
        "/fonts/synth_cjk.ttf".into(),
        build_synthetic_cjk_ttf(chars, centered_tc),
    );
    let mut ctx = Context::new(Box::new(host)).with_compat(CompatMode::Native);
    let fonts = Fonts::load(
        &mut ctx,
        &[(
            Role::Fallback,
            FontFile {
                path: "/fonts/synth_cjk.ttf".into(),
                index: None,
                lang: None,
            },
        )],
        None,
    )?;
    let mut ts = Typeset::new(fonts);
    let style = RunStyle {
        cjk: 0,
        size: 10.0,
        bold: false,
        italic: false,
        mono: false,
        family: None,
        caps: false,
        color: TEXT,
        underline: false,
        strike: false,
        bg: None,
        code_box: None,
        scale: 1.0,
        rise: 0.0,
        link: None,
        emphasis: None,
    };
    let id = ts.intern(&style)?;
    Ok((ts, id))
}

fn cjk_cfg(width: f64) -> BreakConfig {
    BreakConfig {
        width,
        base_size: 10.0,
        align: Align::Justify,
        hyphens: Hyphens::Auto,
        lang: Some(HyphenLang::EnUs),
        protrusion: false,
        expansion: true,
        max_left_protrusion: 0.0,
        max_right_protrusion: 0.0,
        autospace: TextAutospace::Normal,
        spacing_trim: TextSpacingTrim::Normal,
        line_break: LineBreakStrictness::Normal,
        word_break: WordBreak::Normal,
        text_indent: 0.0,
    }
}

#[test]
fn cjk_spaceless_justified_uses_knuth_plass_not_greedy_and_hits_measure() -> Result<()> {
    let text = "中文排版系统在无空格段落中通过汉字之间的可伸缩弹性间距实现均匀两端对齐，\
                不再退化为贪心断行，也不会通过横向拉伸方块字形来勉强填满行宽，\
                同时严格遵守行首行尾禁则并保持整段视觉节奏平稳清晰。";
    let (mut ts, id) = cjk_test_typeset(text, false)?;
    let pieces = vec![Piece::Text(text.to_owned(), id)];
    // Measure = 154pt (15.4 em, NOT an integer multiple of 10pt!).
    // Without CJK inter-char glue, 15 chars = 150pt cannot expand to 154pt
    // under 2% Tz (max 153pt) and would fall back to unjustified greedy wrap.
    let measure = 154.0;
    let lines = break_paragraph(&pieces, cjk_cfg(measure), &mut ts)?;
    assert!(lines.len() >= 5, "expected multi-line CJK paragraph");
    for (idx, line) in lines[..lines.len() - 1].iter().enumerate() {
        assert!(
            line.justified,
            "line {idx} fell back to unjustified greedy wrapping: {:?}",
            line_text(line)
        );
        assert!(
            (line.width - measure).abs() < 0.02,
            "line {idx} width {:.3}pt != measure {measure}pt: {:?}",
            line.width,
            line_text(line)
        );
        assert!(
            (line.tz - 100.0).abs() < 0.01,
            "line {idx} distorted square CJK glyphs with Tz={}",
            line.tz
        );
        let actual_sum: f64 = line.segs.iter().map(|s| s.width + s.extra_advance).sum();
        assert!(
            (actual_sum - measure).abs() < 0.02,
            "line {idx} summed segment advance {actual_sum:.3}pt != {measure}pt"
        );
        assert!(
            line.join_without_space,
            "CJK line break must set join_without_space"
        );
    }
    Ok(())
}

#[test]
fn cjk_autospace_rules_edges_punct_spaces_supsub_and_hangul() -> Result<()> {
    let sample = "中文Rust开发2026年，中文 Rust 2026，中文，ABC中文123한국어PDF를2026년에";
    let (mut ts, id) = cjk_test_typeset(sample, false)?;
    let mut sup_style = ts.style(id).clone();
    sup_style.scale = 0.7;
    sup_style.rise = 4.0;
    let sup_id = ts.intern(&sup_style)?;

    let cfg = BreakConfig {
        align: Align::Left,
        ..cjk_cfg(500.0)
    };
    let measure_single = |pieces: &[Piece], ts: &mut Typeset| -> Result<Line> {
        let lines = break_paragraph(pieces, cfg, ts)?;
        assert_eq!(lines.len(), 1);
        Ok(lines.into_iter().next().expect("single line"))
    };

    // 1. Mid-line CJK <-> Latin and CJK <-> digit get 0.25em = 2.5pt.
    let l1 = measure_single(&[Piece::Text("中文Rust2026年".into(), id)], &mut ts)?;
    let seg_文 = l1.segs.iter().find(|s| s.text == "文").expect("文");
    assert!(
        (seg_文.extra_advance - 2.5).abs() < 0.01,
        "expected 2.5pt autospace between 文 and Rust, got {}",
        seg_文.extra_advance
    );
    let seg_2026 = l1
        .segs
        .iter()
        .find(|s| s.text == "Rust2026")
        .expect("Rust2026");
    assert!(
        (seg_2026.extra_advance - 2.5).abs() < 0.01,
        "expected 2.5pt autospace between 2026 and 年, got {}",
        seg_2026.extra_advance
    );

    // 2. Explicit source space suppresses autospace (no double gap).
    let l2 = measure_single(
        &[
            Piece::Text("中文".into(), id),
            Piece::Space(id),
            Piece::Text("Rust".into(), id),
        ],
        &mut ts,
    )?;
    assert!(
        l2.segs.iter().all(|s| s.extra_advance.abs() < 1e-6),
        "explicit space must not add extra autospace: {:?}",
        l2.segs
            .iter()
            .map(|s| (&s.text, s.extra_advance))
            .collect::<Vec<_>>()
    );
    let expected_w2 = ts.measure("中文", id) + ts.measure(" ", id) + ts.measure("Rust", id);
    assert!(
        (l2.width - expected_w2).abs() < 0.02,
        "explicit space width mismatch: got {:.3}, expected {:.3}",
        l2.width,
        expected_w2
    );

    // 3. Adjacent to fullwidth punctuation: no autospace added on top of punct space.
    let l3 = measure_single(&[Piece::Text("中文，ABC".into(), id)], &mut ts)?;
    let seg_comma = l3.segs.iter().find(|s| s.text == "，").expect("，");
    assert!(
        (seg_comma.extra_advance - 5.0).abs() < 0.01,
        "comma outer space should be 0.5em (5.0pt), not 7.5pt: {}",
        seg_comma.extra_advance
    );

    // 4. Superscript footnote marker after CJK gets NO autospace.
    let l4 = measure_single(
        &[
            Piece::Text("中文".into(), id),
            Piece::Text("1".into(), sup_id),
        ],
        &mut ts,
    )?;
    assert!(
        l4.segs.iter().all(|s| s.extra_advance.abs() < 1e-6),
        "superscript footnote marker must not receive autospace: {:?}",
        l4.segs
            .iter()
            .map(|s| (&s.text, s.extra_advance))
            .collect::<Vec<_>>()
    );

    // 5. Korean Hangul <-> Latin/digit gets NO autospace (KLReq & CSS Text 4).
    let l5 = measure_single(&[Piece::Text("한국어PDF를2026년에".into(), id)], &mut ts)?;
    for seg in &l5.segs {
        assert!(
            seg.extra_advance.abs() < 1e-6,
            "Hangul transition `{}` must not insert autospace, got {}",
            seg.text,
            seg.extra_advance
        );
    }

    // 6. Line break between CJK and Latin discards autospace glue at line edges.
    let narrow = BreakConfig {
        align: Align::Left,
        ..cjk_cfg(25.0)
    };
    let wrapped = break_paragraph(&[Piece::Text("中文Rust".into(), id)], narrow, &mut ts)?;
    assert_eq!(wrapped.len(), 2);
    let end_seg = wrapped[0].segs.last().expect("last seg on line 0");
    assert!(
        end_seg.extra_advance.abs() < 1e-6,
        "discarded autospace at line end must be 0, got {}",
        end_seg.extra_advance
    );
    assert!(wrapped[1].segs[0].lead_shift.abs() < 1e-6);
    Ok(())
}

#[test]
fn cjk_punctuation_compression_freed_stretch_and_line_edge_trimming() -> Result<()> {
    let sample = "中文（「测试」），下一句。「引言」中文中文中文中文。";
    let (mut ts, id) = cjk_test_typeset(sample, false)?;

    // 1. Natural single-line measurement: adjacent punctuation compresses!
    let left_cfg = BreakConfig {
        align: Align::Left,
        ..cjk_cfg(500.0)
    };
    let lines = break_paragraph(
        &[Piece::Text("中文（「测试」），下一句。".into(), id)],
        left_cfg,
        &mut ts,
    )?;
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    // Uncompressed 13 chars = 130pt.
    // Compressed:
    //   中(10) 文(10) + outer 5 + （(5) + comp 0 + 「(5) + 测(10) 试(10)
    //   + 」(5) + comp 0 + ）(5) + comp 0 + ，(5) + outer 5 + 下(10) 一(10) 句(10) + 。(5)
    //   = 110pt (1.5em saved from （「, 」）, ）, plus 0.5em trailing trim on 。).
    assert!(
        (line.width - 110.0).abs() < 0.05,
        "expected compressed width 110.0pt (vs 130pt uncompressed), got {:.3}pt",
        line.width
    );

    // 2. Justification spreads slack evenly across character gaps and freed
    //    punctuation space (as xeCJK does) instead of opening wide holes
    //    after single commas or stops, while NEVER opening space before
    //    closing marks/commas (`）」`, `），`) or inside nested openers (`（「`).
    let just_text = "「测」「试」「文中文中文中文中文中文中文。";
    let measure = 98.0;
    let jlines = break_paragraph(
        &[Piece::Text(just_text.into(), id)],
        cjk_cfg(measure),
        &mut ts,
    )?;
    assert!(jlines.len() >= 2);
    let line0 = &jlines[0];
    assert!(line0.justified && (line0.width - measure).abs() < 0.02);
    let close_q = line0.segs.iter().find(|s| s.text == "」").expect("」");
    assert!(
        close_q.extra_advance >= 5.0 && close_q.extra_advance <= 6.2,
        "compressed pair 」「 should share slack gently without opening a wide hole, got {}",
        close_q.extra_advance
    );
    let inter_char_stretched = line0
        .segs
        .iter()
        .any(|s| s.text == "文" && s.extra_advance > 0.05);
    assert!(
        inter_char_stretched,
        "even xeCJK-style justification must spread slack across inter-character CJK gaps"
    );
    // Verify nested openers `（「` and closing+comma `），` NEVER stretch before `「`/`）`/`，`.
    let nested_just = break_paragraph(
        &[Piece::Text(
            "中（「测」），文中文中文中文中文中文。".into(),
            id,
        )],
        cjk_cfg(98.0),
        &mut ts,
    )?;
    let nl0 = &nested_just[0];
    for mark in ["（", "」", "）"] {
        let seg = nl0.segs.iter().find(|s| s.text == mark).expect(mark);
        assert!(
            seg.extra_advance.abs() < 1e-6,
            "compressed tight pair after {mark:?} must never stretch, got {}",
            seg.extra_advance
        );
    }

    // 3. Wrapped line start `「` trims lead_shift = -5.0pt flush to left margin,
    //    and line-end `。` trims trailing half-em so ink sits flush at right margin.
    let wrap_sample = "中文中文中文。「新行引言」结束。";
    let wlines = break_paragraph(
        &[Piece::Text(wrap_sample.into(), id)],
        BreakConfig {
            align: Align::Left,
            ..cjk_cfg(70.0)
        },
        &mut ts,
    )?;
    assert!(wlines.len() >= 2, "expected break after 。 before 「");
    let last_l0 = wlines[0].segs.last().expect("line 0 end");
    assert_eq!(last_l0.text, "。");
    assert!(
        (last_l0.width - 5.0).abs() < 0.01 && last_l0.extra_advance.abs() < 0.01,
        "line-end 。 must trim trailing half-em to 5.0pt: width={} extra={}",
        last_l0.width,
        last_l0.extra_advance
    );
    let first_l1 = &wlines[1].segs[0];
    assert_eq!(first_l1.text, "「");
    assert!(
        (first_l1.lead_shift + 5.0).abs() < 0.01 && (first_l1.width - 5.0).abs() < 0.01,
        "wrapped line-start 「 must trim left half-em (lead_shift=-5.0): shift={} width={}",
        first_l1.lead_shift,
        first_l1.width
    );

    // 4. Paragraph-start `「`: fullwidth in SpaceFirst mode, trimmed in Normal / TrimStart mode.
    let para_open = vec![Piece::Text("「引言」测试。".into(), id)];
    let space_first_p = break_paragraph(
        &para_open,
        BreakConfig {
            spacing_trim: TextSpacingTrim::SpaceFirst,
            ..left_cfg
        },
        &mut ts,
    )?;
    assert!(
        space_first_p[0].segs[0].lead_shift.abs() < 1e-6,
        "SpaceFirst mode preserves fullwidth 「 at paragraph start"
    );
    let normal_p = break_paragraph(&para_open, left_cfg, &mut ts)?;
    assert!(
        (normal_p[0].segs[0].lead_shift + 5.0).abs() < 0.01,
        "Normal mode trims 「 at paragraph start"
    );

    // 5. Traditional Chinese centered punctuation trims <= 0.25em per side.
    let (mut tc_ts, tc_id) = cjk_test_typeset("繁體中文，測試。", true)?;
    let tc_lines = break_paragraph(
        &[Piece::Text("繁體中文，測試。".into(), tc_id)],
        left_cfg,
        &mut tc_ts,
    )?;
    let tc_comma = tc_lines[0]
        .segs
        .iter()
        .find(|s| s.text == "，")
        .expect("，");
    assert!(
        tc_comma.lead_shift < -1.5 && tc_comma.lead_shift >= -2.51,
        "TC centered ， should have balanced ~0.25em left trim, got lead_shift={}",
        tc_comma.lead_shift
    );
    Ok(())
}

#[test]
fn cjk_text_indent_and_word_break_keep_all() -> Result<()> {
    let text = "中文首行缩进两字宽测试段落，其余各行回到版心左边界对齐。";
    let (mut ts, id) = cjk_test_typeset(text, false)?;
    let lines = break_paragraph(
        &[Piece::Text(text.into(), id)],
        BreakConfig {
            text_indent: 20.0,
            ..cjk_cfg(100.0)
        },
        &mut ts,
    )?;
    assert!(lines.len() >= 3);
    assert!((lines[0].indent - 20.0).abs() < 0.01);
    assert!((lines[0].width - 80.0).abs() < 0.05);
    assert!(lines[1].indent.abs() < 1e-6);
    assert!((lines[1].width - 100.0).abs() < 0.05);

    // word-break: keep-all prevents mid-word Korean syllable splits.
    let ko = "대한민국 한글레이아웃 테스트";
    let (mut ko_ts, ko_id) = cjk_test_typeset(ko, false)?;
    let pieces = vec![
        Piece::Text("대한민국".into(), ko_id),
        Piece::Space(ko_id),
        Piece::Text("한글레이아웃".into(), ko_id),
        Piece::Space(ko_id),
        Piece::Text("테스트".into(), ko_id),
    ];
    let keep_lines = break_paragraph(
        &pieces,
        BreakConfig {
            align: Align::Left,
            word_break: WordBreak::KeepAll,
            ..cjk_cfg(75.0)
        },
        &mut ko_ts,
    )?;
    let rendered: Vec<String> = keep_lines.iter().map(line_text).collect();
    assert!(
        rendered.iter().any(|l| l.trim() == "한글레이아웃"),
        "word-break: keep-all must keep 한글레이아웃 intact across lines: {rendered:?}"
    );
    Ok(())
}
