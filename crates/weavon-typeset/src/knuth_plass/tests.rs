use super::*;
use crate::font::Fonts;
use crate::layout::{RunStyle, TEXT, push_words, wrap};
use std::time::Instant;
use weavon_core::{Context, Result};

mod cjk_text;

fn test_typeset() -> Result<(Typeset, StyleId)> {
    let mut ctx = Context::pure();
    let fonts = Fonts::load(&mut ctx, &[], None)?;
    let mut ts = Typeset::new(fonts);
    let style = RunStyle {
        cjk: 0,
        size: 11.0,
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

fn line_text(line: &Line) -> String {
    line.segs.iter().map(|s| s.text.as_str()).collect()
}

/// Computes sum of squared slacks across non-final lines (a direct measure
/// of line-length unevenness).
fn line_variance(lines: &[Line], width: f64, ts: &mut Typeset) -> f64 {
    if lines.len() <= 1 {
        return 0.0;
    }
    lines[..lines.len() - 1]
        .iter()
        .map(|line| {
            let natural: f64 = line.segs.iter().map(|s| ts.measure(&s.text, s.style)).sum();
            let slack = (width - natural).max(0.0);
            slack * slack
        })
        .sum()
}

#[test]
fn knuth_plass_beats_greedy_variance_on_classic_paragraph() -> Result<()> {
    let (mut ts, id) = test_typeset()?;
    // Carefully chosen paragraph where greedy packs early lines tightly and
    // leaves a very loose penultimate line before a long word.
    let sample = "In olden times when wishing still helped one, there lived a king whose daughters were all beautiful, and the youngest was so extraordinary that the sun itself wondered whenever it shone upon her face.";
    let mut pieces = Vec::new();
    push_words(&mut pieces, sample, id, false);

    let width = 190.0;
    let greedy = wrap(&pieces, width, &mut ts)?;
    let kp = break_paragraph(
        &pieces,
        BreakConfig {
            width,
            base_size: 11.0,
            align: Align::Justify,
            hyphens: Hyphens::None,
            lang: Some(HyphenLang::EnUs),
            protrusion: false,
            expansion: false,
            max_left_protrusion: 40.0,
            max_right_protrusion: 40.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        },
        &mut ts,
    )?;

    assert!(kp.len() >= 3);
    let greedy_var = line_variance(&greedy, width, &mut ts);
    let kp_var = line_variance(&kp, width, &mut ts);
    assert!(
        kp_var < greedy_var,
        "expected Knuth-Plass variance ({kp_var:.1}) < greedy variance ({greedy_var:.1})\ngreedy: {:?}\nkp: {:?}",
        greedy.iter().map(line_text).collect::<Vec<_>>(),
        kp.iter().map(line_text).collect::<Vec<_>>(),
    );
    Ok(())
}

#[test]
fn hyphenation_inserts_discretionary_hyphen_and_respects_none() -> Result<()> {
    let (mut ts, id) = test_typeset()?;
    let sample = "Optimal internationalization algorithms prevent extraordinarily loose justification rivers across narrow columns.";
    let mut pieces = Vec::new();
    push_words(&mut pieces, sample, id, false);

    let with_hyph = break_paragraph(
        &pieces,
        BreakConfig {
            width: 145.0,
            base_size: 11.0,
            align: Align::Justify,
            hyphens: Hyphens::Auto,
            lang: Some(HyphenLang::EnUs),
            protrusion: true,
            expansion: true,
            max_left_protrusion: 40.0,
            max_right_protrusion: 40.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        },
        &mut ts,
    )?;
    let without_hyph = break_paragraph(
        &pieces,
        BreakConfig {
            width: 145.0,
            base_size: 11.0,
            align: Align::Justify,
            hyphens: Hyphens::None,
            lang: Some(HyphenLang::EnUs),
            protrusion: true,
            expansion: true,
            max_left_protrusion: 40.0,
            max_right_protrusion: 40.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        },
        &mut ts,
    )?;

    assert!(
        with_hyph
            .iter()
            .any(|l| l.segs.last().is_some_and(|s| s.discretionary_hyphen)),
        "expected at least one line ending in a discretionary hyphen: {:?}",
        with_hyph.iter().map(line_text).collect::<Vec<_>>()
    );
    assert!(
        !without_hyph.iter().any(|l| line_text(l).ends_with('-')),
        "hyphens: none must not insert hyphens"
    );
    Ok(())
}

#[test]
fn justified_lines_fill_width_with_bounded_tz_and_flush_left_last_line() -> Result<()> {
    let (mut ts, id) = test_typeset()?;
    let sample = "\u{201C}Typography exists to honor content,\u{201D} wrote Robert Bringhurst in his celebrated guide to the elements of typographic style and proportion across printed pages.";
    let mut pieces = Vec::new();
    push_words(&mut pieces, sample, id, false);

    let width = 200.0;
    let lines = break_paragraph(
        &pieces,
        BreakConfig {
            width,
            base_size: 11.0,
            align: Align::Justify,
            hyphens: Hyphens::Auto,
            lang: Some(HyphenLang::EnUs),
            protrusion: true,
            expansion: true,
            max_left_protrusion: 40.0,
            max_right_protrusion: 40.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        },
        &mut ts,
    )?;
    assert!(lines.len() >= 3);
    // First line starts with left double quote -> hangs slightly into left margin.
    assert!(
        lines[0].left_protrusion > 0.5,
        "expected opening-quote left protrusion, got {}",
        lines[0].left_protrusion
    );
    // Every non-final line is justified with Tz strictly in [98, 102].
    for line in &lines[..lines.len() - 1] {
        assert!(line.justified);
        assert!(
            (MIN_TZ..=MAX_TZ).contains(&line.tz),
            "Tz out of bounds: {}",
            line.tz
        );
        let drawn: f64 = line
            .segs
            .iter()
            .map(|s| {
                let scale = if s.boxed.is_none() && s.expandable {
                    line.tz / 100.0
                } else {
                    1.0
                };
                s.width * scale + s.extra_advance
            })
            .sum();
        // Drawn width must equal `width + left_protrusion + right_protrusion`.
        assert!(
            drawn >= width - 0.02,
            "justified line did not reach margin: drawn={drawn:.2}, width={width:.2}"
        );
    }
    // Final line is flush-left with unscaled Tz = 100.
    let last = &lines[lines.len() - 1];
    assert!(!last.justified);
    assert_eq!(last.tz, 100.0);
    assert!(last.segs.iter().all(|s| s.extra_advance == 0.0));
    Ok(())
}

#[test]
fn falls_back_cleanly_on_unbreakable_overlong_url() -> Result<()> {
    let (mut ts, id) = test_typeset()?;
    let sample = "Visit https://example.org/very/long/unbreakable/path/segment/with/many/characters/that/exceeds/width now.";
    let mut pieces = Vec::new();
    push_words(&mut pieces, sample, id, false);

    let lines = break_paragraph(
        &pieces,
        BreakConfig {
            width: 90.0,
            base_size: 11.0,
            align: Align::Justify,
            hyphens: Hyphens::Auto,
            lang: Some(HyphenLang::EnUs),
            protrusion: true,
            expansion: true,
            max_left_protrusion: 40.0,
            max_right_protrusion: 40.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        },
        &mut ts,
    )?;
    assert!(lines.len() >= 2);
    let joined: String = lines.iter().map(line_text).collect();
    assert!(joined.contains("https://example.org"));
    assert!(joined.contains("now."));
    Ok(())
}

#[test]
fn bounds_item_construction_and_solver_budget_on_adversarial_inputs() -> Result<()> {
    let (mut ts, id) = test_typeset()?;

    // 1. Single whitespace-free token with 20,000 fragments must abort early
    //    during `build_items` in linear time (no O(N^2) token rescanning).
    let mut huge_token = Vec::with_capacity(40_000);
    for _ in 0..20_000 {
        huge_token.push(Piece::Text("a".to_owned(), id));
        huge_token.push(Piece::Soft);
    }
    let cfg = BreakConfig {
        width: 200.0,
        base_size: 11.0,
        align: Align::Justify,
        hyphens: Hyphens::Auto,
        lang: Some(HyphenLang::EnUs),
        protrusion: true,
        expansion: true,
        max_left_protrusion: 40.0,
        max_right_protrusion: 40.0,
        autospace: TextAutospace::Normal,
        spacing_trim: TextSpacingTrim::Normal,
        line_break: LineBreakStrictness::Normal,
        word_break: WordBreak::Normal,
        text_indent: 0.0,
    };
    let t0 = Instant::now();
    assert!(
        build_items(&huge_token, cfg, &mut ts).is_none(),
        "oversized token must abort incrementally during build_items"
    );
    let lines = break_paragraph(&huge_token, cfg, &mut ts)?;
    assert!(!lines.is_empty());
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            t0.elapsed().as_secs_f64() < 2.0,
            "oversized token took too long: {:?}",
            t0.elapsed()
        );
    }

    // 2. Wide line with thousands of tiny 1-char space-separated tokens
    //    creates a large active set; the solver work budget must cap work
    //    and cleanly fall back to greedy wrapping.
    let mut dense_active = Vec::with_capacity(12_000);
    for i in 0..6_000 {
        if i > 0 {
            dense_active.push(Piece::Space(id));
        }
        dense_active.push(Piece::Text("i".to_owned(), id));
    }
    let wide_cfg = BreakConfig {
        width: 2_000.0,
        ..cfg
    };
    let t1 = Instant::now();
    let BuiltItems { items, .. } = build_items(&dense_active, wide_cfg, &mut ts)
        .expect("6000 1-char words fit under MAX_KP_ITEMS");
    let mut prefix = Prefix::default();
    prefix.fill(&items);
    let mut budget = MAX_KP_WORK_BUDGET;
    let solved = Solver::default().solve(
        &items,
        &prefix,
        wide_cfg,
        false,
        false,
        10.0,
        0.0,
        &mut budget,
    );
    assert!(
        solved.is_none() && budget == 0,
        "pathological active-node fan-out must exhaust work budget and return None"
    );
    let fallback_lines = break_paragraph(&dense_active, wide_cfg, &mut ts)?;
    assert!(!fallback_lines.is_empty());
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            t1.elapsed().as_secs_f64() < 2.0,
            "pathological active-node paragraph took too long: {:?}",
            t1.elapsed()
        );
    }
    Ok(())
}

#[test]
fn final_line_never_overflows_by_relying_on_unapplied_shrink() -> Result<()> {
    let (mut ts, id) = test_typeset()?;
    // `abcdefghijklmn` at 11pt Arimo is ~73.36pt — slightly wider than 72pt,
    // within 2% expansion tolerance, so a solver that allowed shrinking on
    // the un-justified final line would accept it and overflow 72pt.
    let mut pieces = Vec::new();
    push_words(&mut pieces, "abcdefghijklmn", id, false);
    let width = 72.0;
    let lines = break_paragraph(
        &pieces,
        BreakConfig {
            width,
            base_size: 11.0,
            align: Align::Justify,
            hyphens: Hyphens::None,
            lang: Some(HyphenLang::EnUs),
            protrusion: true,
            expansion: true,
            max_left_protrusion: 0.0,
            max_right_protrusion: 0.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        },
        &mut ts,
    )?;
    assert!(
        lines.len() >= 2,
        "73.36pt unhyphenated word on 72pt width must break across lines"
    );
    for line in &lines {
        assert!(
            line.width <= width + 0.02,
            "line {:?} overflowed 72pt width: {:.2}pt",
            line_text(line),
            line.width
        );
    }
    Ok(())
}

#[test]
fn greedy_fallback_preserves_explicit_soft_hyphens() -> Result<()> {
    let (mut ts, id) = test_typeset()?;
    // Overlong unbreakable token forces fallback from Knuth–Plass to greedy
    // `wrap_with_soft_hyphens`; explicit U+00AD in the neighboring word must
    // still produce a discretionary hyphen break, and unused U+00AD must be stripped.
    let sample = "super\u{00AD}cali\u{00AD}fragilistic\u{00AD}expialidocious https://example.org/unbreakable/overlong/segment/exceeding/width re\u{00AD}use";
    let mut pieces = Vec::new();
    push_words(&mut pieces, sample, id, false);

    let lines = break_paragraph(
        &pieces,
        BreakConfig {
            width: 90.0,
            base_size: 11.0,
            align: Align::Justify,
            hyphens: Hyphens::Manual,
            lang: Some(HyphenLang::EnUs),
            protrusion: false,
            expansion: false,
            max_left_protrusion: 0.0,
            max_right_protrusion: 0.0,
            autospace: TextAutospace::Normal,
            spacing_trim: TextSpacingTrim::Normal,
            line_break: LineBreakStrictness::Normal,
            word_break: WordBreak::Normal,
            text_indent: 0.0,
        },
        &mut ts,
    )?;
    assert!(
        lines
            .iter()
            .any(|l| l.segs.last().is_some_and(|s| s.discretionary_hyphen)),
        "greedy fallback under hyphens: manual must break at U+00AD with a discretionary hyphen: {:?}",
        lines.iter().map(line_text).collect::<Vec<_>>()
    );
    for line in &lines {
        assert!(
            !line_text(line).contains('\u{00AD}'),
            "unused U+00AD must be stripped from rendered text"
        );
    }
    let joined: String = lines.iter().map(line_text).collect();
    assert!(
        joined.contains("reuse"),
        "unbroken soft hyphen in `re\\u{{00AD}}use` must render cleanly as `reuse`: {joined:?}"
    );
    Ok(())
}
