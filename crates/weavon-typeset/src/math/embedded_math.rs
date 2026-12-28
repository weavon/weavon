//! Tests of the formula layout with the `MATH` table of the fixture font.

use std::sync::Arc;

use weavon_font::{FaceData, FontLimits};

use super::fixture::math_font;
use super::*;
use crate::display::TEST_CANVAS;
use crate::font::Role;

const EM: f64 = 2048.0;

fn fonts() -> Fonts {
    fonts_with(math_font())
}

fn fonts_with(font: Vec<u8>) -> Fonts {
    let face = FaceData::new(font, &FontLimits::default()).unwrap();
    Fonts::with_extras(vec![(Role::Fallback, Arc::new(face))]).unwrap()
}

struct Formula {
    fonts: Fonts,
    list: MathList,
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Placed {
    shape: char,
    text: char,
    x: f64,
    y: f64,
    size: f64,
}

impl Formula {
    fn new(tex: &str, display: bool) -> Self {
        let fonts = fonts();
        let list = layout_tex(tex, display, 64, &fonts).unwrap();
        Self { fonts, list }
    }

    fn items(&self) -> &[Item] {
        match &self.list.items {
            Items::OpenType(items) => items,
            Items::Body(items) => panic!("the body fonts draw the formula: {items:?}"),
        }
    }

    fn advance(&self, c: char) -> f64 {
        let face = self.fonts.math_face().unwrap();
        f64::from(face.advance(face.glyph(c).unwrap()))
    }

    fn ink(&self, c: char) -> (f64, f64) {
        let face = self.fonts.math_face().unwrap();
        let ink = face.ink_box(face.glyph(c).unwrap()).unwrap();
        (f64::from(ink.y_max), f64::from(ink.y_min))
    }

    fn placed(&self) -> Vec<Placed> {
        let face = self.fonts.math_face().unwrap();
        let shape = |glyph| {
            (' '..='~')
                .chain('\u{A0}'..='\u{2FFF}')
                .find(|&c| face.glyph(c) == Some(glyph))
                .unwrap()
        };
        let mut placed = Vec::new();
        for item in self.items() {
            let mut add = |glyph, text, dx: f64, dy: f64, size| {
                placed.push(Placed {
                    shape: shape(glyph),
                    text,
                    x: (item.x + dx) * EM,
                    y: (item.y + dy) * EM,
                    size,
                });
            };
            match &item.ink {
                Ink::Glyphs { size, glyphs } => {
                    let mut dx = 0.0;
                    for &(glyph, text) in glyphs {
                        add(glyph, text, dx, 0.0, *size);
                        dx += f64::from(face.advance(glyph)) / EM * size;
                    }
                }
                Ink::Assembly {
                    size,
                    symbol,
                    parts,
                } => {
                    for &(dx, dy, glyph) in parts {
                        add(glyph, *symbol, dx, dy, *size);
                    }
                }
                Ink::Text { .. } | Ink::Rule { .. } | Ink::Line { .. } => {}
            }
        }
        placed
    }

    fn glyph(&self, text: char) -> Placed {
        let found: Vec<_> = self.placed();
        let mut found = found.into_iter().filter(|glyph| glyph.text == text);
        let first = found.next().unwrap_or_else(|| panic!("no {text}"));
        assert_eq!(found.next(), None, "more than one {text}");
        first
    }

    fn rules(&self) -> Vec<[f64; 4]> {
        let of_rule = |item: &Item| match item.ink {
            Ink::Rule { width, height } => Some([item.x, item.y, width, height].map(|v| v * EM)),
            _ => None,
        };
        self.items().iter().filter_map(of_rule).collect()
    }

    fn draw(&mut self) -> DisplayList {
        let mut out = DisplayList::new(TEST_CANVAS);
        let at = (0.0, 0.0);
        draw(
            &self.list,
            &mut self.fonts,
            &mut out,
            at,
            10.0,
            [0.0; 3],
            false,
        );
        out
    }
}

#[track_caller]
fn close(actual: f64, expected: f64) {
    assert!(
        (actual - expected).abs() < 0.01,
        "{actual} is not {expected}"
    );
}

#[test]
fn a_font_without_a_math_table_keeps_the_layout_of_the_body_fonts() {
    let list = layout_tex("x^2", false, 64, &Fonts::core().unwrap()).unwrap();
    assert!(matches!(list.items, Items::Body(_)));
    assert!(matches!(
        Formula::new("x^2", false).list.items,
        Items::OpenType(_)
    ));
}

#[test]
fn a_fraction_takes_its_shifts_from_the_style() {
    let text = Formula::new(r"\frac{a}{c}", false);
    close(text.glyph('a').y, 800.0);
    close(text.glyph('c').y, -700.0);
    close(text.glyph('a').size, 0.7);
    let display = Formula::new(r"\frac{a}{c}", true);
    close(display.glyph('a').y, 1400.0);
    close(display.glyph('c').y, -1300.0);
    close(display.glyph('a').size, 1.0);
}

#[test]
fn the_bar_of_a_fraction_lies_on_the_axis() {
    let formula = Formula::new(r"\frac{a}{b}", true);
    let [[x, y, width, height]] = formula.rules()[..] else {
        panic!("{:?}", formula.rules());
    };
    close(height, 80.0);
    close(y + height / 2.0, 512.0);
    close(width, formula.advance('b'));
    close(formula.list.width * EM, width + 2.0 * x);
}

#[test]
fn a_deep_numerator_keeps_its_gap_to_the_bar() {
    let formula = Formula::new(r"\frac{\frac{a}{g}}{b}", true);
    let (_, bottom) = formula.ink('g');
    let lowest = formula.glyph('g').y + bottom * 0.7;
    close(lowest, 512.0 + 40.0 + 300.0);
}

#[test]
fn a_binomial_has_no_bar_and_keeps_the_stack_gap() {
    let formula = Formula::new(r"\binom{n}{k}", false);
    assert!(formula.rules().is_empty());
    let (top, bottom) = (formula.glyph('n'), formula.glyph('k'));
    close(top.y - bottom.y, 900.0 + 700.0);
    let tight = Formula::new(r"\binom{g}{k}", false);
    let gap =
        tight.glyph('g').y + tight.ink('g').1 * 0.7 - (tight.glyph('k').y + tight.ink('k').0 * 0.7);
    close(gap, 300.0);
}

#[test]
fn a_superscript_moves_less_in_cramped_style() {
    close(Formula::new("x^2", false).glyph('2').y, 800.0);
    let cramped = Formula::new(r"\sqrt{x^2}", false);
    close(cramped.glyph('2').y, 600.0);
}

#[test]
fn scripts_on_scripts_take_the_second_percentage() {
    let formula = Formula::new("x^{y^z}", false);
    close(formula.glyph('x').size, 1.0);
    close(formula.glyph('y').size, 0.7);
    close(formula.glyph('z').size, 0.5);
}

#[test]
fn two_scripts_keep_their_minimum_gap() {
    let formula = Formula::new("x_b^g", false);
    let (sub, sup) = (formula.glyph('b'), formula.glyph('g'));
    close(sub.x, sup.x);
    let gap = (sup.y + formula.ink('g').1 * 0.7) - (sub.y + formula.ink('b').0 * 0.7);
    close(gap, 400.0);
}

#[test]
fn the_italics_correction_moves_only_the_superscript() {
    let formula = Formula::new("f_a^b", false);
    close(formula.glyph('a').x, formula.advance('f'));
    close(formula.glyph('b').x, formula.advance('f') + 200.0);
}

#[test]
fn a_kern_applies_at_the_heights_of_the_script() {
    // The bottom of the script is below the height of the kern step, and the
    // top of `V` is above. The smaller kern applies.
    let formula = Formula::new("V^a", false);
    close(formula.glyph('a').x, formula.advance('V') - 300.0);
    close(
        Formula::new("V_a", false).glyph('a').x,
        formula.advance('V'),
    );
}

#[test]
fn a_prime_of_the_font_keeps_its_size_and_its_place() {
    let formula = Formula::new("x'", false);
    let prime = formula.glyph('\u{2032}');
    close(prime.y, 0.0);
    close(prime.size, 1.0);
}

#[test]
fn a_fence_takes_the_smallest_glyph_that_covers_the_row() {
    assert_eq!(Formula::new(r"\left(x\right)", true).glyph('(').shape, '(');
    let tall = Formula::new(r"\left(\frac{a}{b}\right)", false);
    assert_eq!(tall.glyph('(').shape, '[');
    // The ink of the fence has its center on the axis.
    let (top, bottom) = tall.ink('[');
    close(tall.glyph('(').y + (top + bottom) / 2.0, 512.0);
}

#[test]
fn a_fence_above_the_largest_glyph_is_an_assembly() {
    let rows = ["a"; 12].join(r"\\");
    let formula = Formula::new(
        &format!(r"\left(\begin{{matrix}}{rows}\end{{matrix}}\right."),
        true,
    );
    let parts: Vec<_> = formula
        .placed()
        .into_iter()
        .filter(|part| part.text == '(')
        .collect();
    let shapes: String = parts.iter().map(|part| part.shape).collect();
    assert!(
        shapes.starts_with("LI") && shapes.ends_with("IF"),
        "{shapes}"
    );
    let bottom = parts[0].y + formula.ink('L').1;
    let top = parts[parts.len() - 1].y + formula.ink('F').0;
    let height = (formula.list.ascent + formula.list.descent) * EM;
    assert!(top - bottom >= 0.9 * height, "{} of {height}", top - bottom);
    for pair in parts.windows(2) {
        let overlap = 1409.0 - (pair[1].y - pair[0].y);
        assert!((100.0..=400.0).contains(&overlap), "{overlap}");
    }
}

#[test]
fn an_assembly_is_one_symbol_for_a_reader() {
    let rows = ["a"; 12].join(r"\\");
    let tex = format!(r"\left(\begin{{matrix}}{rows}\end{{matrix}}\right.");
    let out = Formula::new(&tex, true).draw();
    let ops = out.ops();
    let start = ops
        .iter()
        .position(|op| matches!(op, DrawOp::BeginActual(text) if text == "("))
        .unwrap();
    let end = ops.iter().position(|op| matches!(op, DrawOp::End)).unwrap();
    assert!(end - start > 3, "{ops:?}");
    let texts = |op: &DrawOp| matches!(op, DrawOp::Text(text) if text.actual.is_none());
    assert!(ops[start + 1..end].iter().all(texts), "{ops:?}");
}

#[test]
fn an_extender_without_a_length_does_not_repeat() {
    let rows = ["a"; 12].join(r"\\");
    let tex = format!(r"\left|\begin{{matrix}}{rows}\end{{matrix}}\right.");
    let formula = Formula::new(&tex, true);
    assert_eq!(formula.glyph('|').shape, '|');
}

#[test]
fn the_big_commands_give_a_fixed_height() {
    for (tex, shape) in [(r"\big(", '['), (r"\bigg(", '{'), (r"\Bigg(", 'L')] {
        let formula = Formula::new(tex, false);
        assert_eq!(formula.placed()[0].shape, shape, "{tex}");
    }
}

#[test]
fn a_large_operator_grows_in_display_style() {
    let text = Formula::new(r"\sum x", false);
    assert_eq!(text.glyph('\u{2211}').shape, '\u{2211}');
    let display = Formula::new(r"\sum x", true);
    assert_eq!(display.glyph('\u{2211}').shape, 'E');
    let (top, bottom) = display.ink('E');
    close(display.glyph('\u{2211}').y + (top + bottom) / 2.0, 512.0);
}

#[test]
fn the_lower_script_of_an_integral_moves_back_by_the_slant() {
    let formula = Formula::new(r"\int_a^b", true);
    let sign = formula.glyph('\u{222B}');
    assert_eq!(sign.shape, 'J');
    close(formula.glyph('b').x, formula.advance('J'));
    close(formula.glyph('a').x, formula.advance('J') - 400.0);
}

#[test]
fn limits_keep_their_distance_to_the_operator() {
    let formula = Formula::new(r"\sum_a^b", true);
    let sign = formula.glyph('\u{2211}').y;
    let (top, bottom) = formula.ink('E');
    let upper = formula.glyph('b');
    // The baseline rise is larger than the gap here.
    close(upper.y, sign + top + 300.0);
    let gap = Formula::new(r"\sum^g", true);
    let deep = gap.glyph('\u{2211}').y + top + 200.0 - gap.ink('g').1 * 0.7;
    close(gap.glyph('g').y, deep);
    let below = (250.0 + formula.ink('a').0 * 0.7).max(1200.0);
    close(formula.glyph('a').y, sign + bottom - below);
    let center = |c: char, x: f64, size: f64| x + formula.advance(c) * size / 2.0;
    close(
        center('a', formula.glyph('a').x, 0.7),
        center('b', upper.x, 0.7),
    );
}

#[test]
fn a_radical_covers_its_body_with_a_rule() {
    let formula = Formula::new(r"\sqrt{x}", false);
    let [[x, y, width, height]] = formula.rules()[..] else {
        panic!("{:?}", formula.rules());
    };
    let sign = formula.glyph('\u{221A}');
    close(height, 100.0);
    close(x, formula.advance(sign.shape));
    close(width, formula.advance('x'));
    close(y + height, sign.y + formula.ink(sign.shape).0);
    assert!(y >= formula.ink('x').0 + 120.0, "{y}");
    close(formula.list.ascent * EM, y + height + 60.0);
}

#[test]
fn the_degree_of_a_radical_lies_over_the_sign() {
    let formula = Formula::new(r"\sqrt[3]{x}", false);
    let (degree, sign) = (formula.glyph('3'), formula.glyph('\u{221A}'));
    close(degree.x, 128.0);
    close(degree.size, 0.5);
    close(sign.x, 128.0 + formula.advance('3') * 0.5 - 256.0);
    let (top, bottom) = formula.ink(sign.shape);
    let raised = sign.y + bottom + 0.6 * (top - bottom);
    close(degree.y + formula.ink('3').1.min(0.0) * 0.5, raised);
}

#[test]
fn an_accent_aligns_its_attachment_point_with_the_letter() {
    let formula = Formula::new(r"\hat{v}", false);
    let accent = formula.glyph('\u{302}');
    close(accent.x, 900.0 + 300.0);
    close(accent.y, (formula.ink('v').0 - 1000.0).max(0.0));
    close(formula.list.width * EM, formula.advance('v'));
    // A base above the accent base height raises the accent.
    let tall = Formula::new(r"\hat{V}", false);
    close(tall.glyph('\u{302}').y, tall.ink('V').0 - 1000.0);
}

#[test]
fn an_accent_on_a_word_takes_the_widest_glyph_that_fits() {
    let formula = Formula::new(r"\widehat{xy}", false);
    assert_eq!(formula.glyph('\u{302}').shape, 'T');
    let single = Formula::new(r"\widehat{M}", false);
    assert_eq!(single.glyph('\u{302}').shape, '\u{302}');
}

#[test]
fn a_line_over_and_under_a_word_is_a_rule() {
    let over = Formula::new(r"\overline{ab}", false);
    let [[_, y, width, height]] = over.rules()[..] else {
        panic!("{:?}", over.rules());
    };
    close(width, over.advance('a') + over.advance('b'));
    close(height, 90.0);
    close(y, over.ink('b').0 + 180.0);
    let under = Formula::new(r"\underline{a}", false);
    let [[_, y, _, height]] = under.rules()[..] else {
        panic!("{:?}", under.rules());
    };
    close(height, 95.0);
    close(y + height, under.ink('a').1.min(0.0) - 190.0);
}

#[test]
fn an_arrow_grows_to_the_width_of_its_label() {
    let formula = Formula::new(r"\xrightarrow{abcdefgh}", true);
    let parts: Vec<_> = formula
        .placed()
        .into_iter()
        .filter(|part| part.text == '\u{2192}')
        .collect();
    let shapes: String = parts.iter().map(|part| part.shape).collect();
    assert_eq!(shapes, "\u{2014}\u{2014}\u{2014}\u{2192}");
    let (label, end) = (formula.glyph('a').x, formula.glyph('h').x);
    assert!(parts[0].x < label && parts[3].x + 2048.0 > end);
}

#[test]
fn symbols_have_the_spaces_of_their_classes() {
    let gap = |tex: &str, before: char, after: char, size: f64| {
        let formula = Formula::new(tex, false);
        let (before, after) = (formula.glyph(before), formula.glyph(after));
        let end = before.x + formula.advance(before.shape) * size;
        (after.x - end) / EM * 18.0
    };
    close(gap("a=b", 'a', '=', 1.0), 5.0);
    close(gap("a+b", '+', 'b', 1.0), 4.0);
    close(gap("a,b", ',', 'b', 1.0), 3.0);
    close(gap("a,b", 'a', ',', 1.0), 0.0);
    close(gap("(a)", '(', 'a', 1.0), 0.0);
    close(gap(r"\sin x", 'n', 'x', 1.0), 3.0);
    close(gap(r"\sin(x)", 'n', '(', 1.0), 0.0);
    close(gap("y^{a=b}", 'a', '=', 0.7), 0.0);
    close(gap("a=-b", '\u{2212}', 'b', 1.0), 0.0);
}

#[test]
fn a_matrix_has_its_center_on_the_axis() {
    let formula = Formula::new(r"\begin{matrix}a&b\\c&d\end{matrix}", true);
    let [a, b, c, d] = ['a', 'b', 'c', 'd'].map(|text| formula.glyph(text));
    close(a.y, b.y);
    close(
        a.x + formula.advance('a') / 2.0,
        c.x + formula.advance('c') / 2.0,
    );
    close(a.y - c.y, 1.2 * EM);
    assert!(d.x > c.x + formula.advance('c') + 0.9 * EM);
    close(formula.list.ascent - 0.25, formula.list.descent + 0.25);
}

#[test]
fn aligned_columns_touch_at_the_relation() {
    let formula = Formula::new(r"\begin{aligned}aaa&=b\\c&=d\end{aligned}", true);
    let c = formula.glyph('c');
    let relations: Vec<_> = formula
        .placed()
        .into_iter()
        .filter(|glyph| glyph.text == '=')
        .collect();
    close(relations[0].x, relations[1].x);
    let gap = relations[1].x - c.x - formula.advance('c');
    close(gap / EM * 18.0, 5.0);
}

#[test]
fn letters_of_an_italic_alphabet_extract_as_plain_letters() {
    // Arimo has no math italic, so the plain letter also gives the glyph.
    let formula = Formula::new(r"x\alpha h", false);
    let texts: String = formula.placed().iter().map(|glyph| glyph.text).collect();
    assert_eq!(texts, "x\u{3B1}h");
    assert_eq!(symbols::italic('h'), '\u{210E}');
    assert_eq!(symbols::italic('\u{3B1}'), '\u{1D6FC}');
    for (styled, plain) in [
        ('\u{1D465}', 'x'),
        ('\u{1D400}', 'A'),
        ('\u{1D7CF}', '1'),
        ('\u{211D}', '\u{211D}'),
        ('\u{1D55C}', '\u{1D55C}'),
        ('\u{1D56C}', '\u{1D56C}'),
    ] {
        assert_eq!(symbols::source(styled), plain);
    }
}

#[test]
fn text_and_symbols_without_a_math_glyph_use_the_body_fonts() {
    let formula = Formula::new(r"\text{else} + \nabla", false);
    let texts: Vec<_> = formula
        .items()
        .iter()
        .filter_map(|item| match &item.ink {
            Ink::Text { text, .. } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, ["else", "\u{2207}"]);
}

#[test]
fn a_frame_and_a_strike_surround_the_body() {
    assert_eq!(Formula::new(r"\boxed{x}", false).rules().len(), 4);
    let strike = Formula::new(r"\cancel{x}", false);
    let lines = strike.items().iter().filter_map(|item| match item.ink {
        Ink::Line { to, .. } => Some((item.y, to)),
        _ => None,
    });
    let [(from, (width, to))] = lines.collect::<Vec<_>>()[..] else {
        panic!("{:?}", strike.items());
    };
    assert!(from <= 0.0 && to > 0.0);
    close(width * EM, strike.advance('x'));
}

#[test]
fn a_phantom_keeps_its_room_and_draws_nothing() {
    let phantom = Formula::new(r"\phantom{ab}c", false);
    assert_eq!(phantom.placed().len(), 1);
    close(
        phantom.glyph('c').x,
        phantom.advance('a') + phantom.advance('b'),
    );
}

#[test]
fn a_very_deep_formula_keeps_the_layout_of_the_body_fonts() {
    let deep = format!("{}x{}", "x^{x".repeat(60), "}".repeat(60));
    let list = layout_tex(&deep, false, 256, &fonts()).unwrap();
    assert!(matches!(list.items, Items::Body(_)));
}

#[test]
fn a_damaged_math_table_gives_a_finite_layout() {
    let font = math_font();
    let rows = ["a"; 12].join(r"\\");
    let tex = format!(
        r"\left(\begin{{matrix}}{rows}\end{{matrix}}\right) \sum_a^b \sqrt[3]{{x}} \hat{{v}} \xrightarrow{{abc}} V^a"
    );
    let mut tables = fixture::tables(&font).into_iter();
    let (_, math) = tables.find(|(tag, _)| tag == b"MATH").unwrap();
    for at in math {
        for value in [0x00, 0x7F, 0xFF] {
            let mut damaged = font.clone();
            damaged[at] = value;
            let list = layout_tex(&tex, true, 64, &fonts_with(damaged)).unwrap();
            assert!(
                list.width.is_finite() && list.ascent.is_finite(),
                "byte {at}"
            );
        }
    }
}

#[test]
fn ltr_math_run_scans_linearly_in_open_type_row() {
    let fonts = fonts();
    for n in [250usize, 1000] {
        let tex = format!(r"\mathrm{{{}}}", "a".repeat(n));
        let _ = OT_BIDI_INSPECTIONS.with(|c| c.replace(0));
        let list = layout_tex(&tex, false, 64, &fonts).unwrap();
        let inspections = OT_BIDI_INSPECTIONS.with(|c| c.replace(0));
        let Items::OpenType(items) = &list.items else {
            panic!("expected OpenType items for n={n}");
        };
        assert_eq!(items.len(), n, "n={n}");
        assert!(
            inspections <= 2 * n + 10,
            "expected O(N) bidi inspections for n={n}, got {inspections}"
        );
    }
}
