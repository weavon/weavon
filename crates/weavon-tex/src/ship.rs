//! `\shipout`: the walk over a complete page that gives each part its
//! position.

#![allow(
    unexpected_cfgs,
    reason = "the Kani verifier sets the configuration `kani`"
)]

use std::rc::Rc;

use crate::budget::MeteredVec;
use crate::canvas::Canvas;
use crate::drawing::{Drawing, FillRule, Ink, Matrix, Segment, Shading};
use crate::engine::{Engine, Run};
use crate::error::Problem;
use crate::node::{
    BoxKind, BoxNode, BoxRef, GlueSet, LeaderItem, LeaderKind, Leaders, Node, RUNNING, Rule,
    Whatsit,
};
use crate::primitives::{DimenParam, IntParam, PageInt};
use crate::scaled::{Glue, MAX_DIMEN, Scaled, within};
use crate::store::Scalars;

/// A position on a page. The point (0, 0) is one inch from the left edge and
/// one inch from the top edge of the paper. A larger `y` is further down.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Point {
    /// The distance to the right.
    pub x: Scaled,
    /// The distance down.
    pub y: Scaled,
}

/// One part of a [`Page`], in the order in which a program has to paint it.
///
/// Each [`Item::Restore`] ends the last [`Item::Save`] that is open, and a page
/// has the same number of both. A page starts with [`Item::Ink`] in black.
#[derive(Debug, Clone, PartialEq)]
pub enum Item {
    /// A character.
    Glyph {
        /// The number of the font, for [`Engine::font_info`].
        font: u16,
        /// The code of the character in the font.
        code: u8,
        /// The reference point, which is at the left on the baseline.
        at: Point,
    },
    /// A character that has no font. The packages `CJK` and `CJKutf8` in
    /// `packs/latex/shims` give the Chinese, Japanese and Korean text in this
    /// form, and the program that paints the page selects a font.
    Character {
        /// The character.
        character: char,
        /// The size of the font. The character has a square with this side.
        size: Scaled,
        /// The reference point, which is at the left on the baseline.
        at: Point,
    },
    /// A filled rectangle.
    Rule {
        /// The lower left corner.
        at: Point,
        /// The size to the right.
        width: Scaled,
        /// The size up.
        height: Scaled,
    },
    /// The text of a `\special` that the engine does not know.
    Special {
        /// The current point of TeX at the command.
        at: Point,
        /// The text.
        text: Rc<str>,
    },
    /// The ink of the glyphs and rules until the next change. An
    /// [`Item::Restore`] does not change it.
    Ink(Ink),
    /// The start of a scope.
    Save,
    /// The end of a scope and of its transformations and clips.
    Restore,
    /// Changes the places of all items that follow. The map of an earlier
    /// `Transform` applies after this one.
    Transform(Rc<Matrix>),
    /// Hides each part of the items that follow that is not in the path.
    Clip {
        /// The path. An open part has a straight line to its start.
        path: Rc<[Segment]>,
        /// The inside of the path.
        rule: FillRule,
    },
    /// A path with a fill, a line or both.
    Drawing(Rc<Drawing>),
    /// A rectangle with a color that changes.
    Shading(Rc<Shading>),
}

/// A page that the program shipped.
#[derive(Debug)]
pub struct Page {
    /// The width of the box of the page.
    pub width: Scaled,
    /// The height and the depth of the box of the page together.
    pub height: Scaled,
    /// The value of `\mag`, which is 1000 for the natural size.
    pub magnification: i32,
    /// The values of `\count0` to `\count9`.
    pub counts: [i32; 10],
    pub(crate) items: MeteredVec<Item>,
}

impl Page {
    /// The parts of the page.
    pub fn items(&self) -> &[Item] {
        &self.items
    }
}

/// The sum of the glue of a box, which TeX rounds as one number.
#[derive(Debug, Clone, Copy, Default)]
struct GlueSum {
    exact: f64,
    rounded: Scaled,
}

impl GlueSum {
    fn width(&mut self, set: GlueSet, glue: Glue) -> Scaled {
        let ratio = match set {
            GlueSet::Stretch(order, ratio) if order == glue.stretch_order => {
                self.exact += f64::from(glue.stretch.0);
                ratio
            }
            GlueSet::Shrink(order, ratio) if order == glue.shrink_order => {
                self.exact -= f64::from(glue.shrink.0);
                ratio
            }
            _ => return glue.width,
        };
        let before = std::mem::replace(&mut self.rounded, rounded(ratio * self.exact));
        glue.width - before + self.rounded
    }
}

/// Rounds a size as TeX does. A size that is not possible becomes a large
/// size.
pub(crate) fn rounded(size: f64) -> Scaled {
    const BILLION: f64 = 1e9;
    Scaled(size.clamp(-BILLION, BILLION).round() as i32)
}

/// The distance of the origin of TeX from the left edge and from the upper edge
/// of the page.
const INCH: Scaled = Scaled(4_736_286);

#[derive(Debug)]
struct Shipper {
    canvas: Canvas,
    at: Point,
    in_leaders: bool,
    height: Scaled,
}

struct Copies {
    next: i64,
    step: i64,
    end: i64,
}

/// TeX makes the space for leaders larger by this size, because the sizes of
/// glue are not exact.
const LEADER_SLACK: i64 = 10;

impl Copies {
    const NONE: Copies = Copies {
        next: 1,
        step: 1,
        end: 0,
    };

    /// Each copy ends in the space, and at a position that fits in 32 bits.
    fn new(kind: LeaderKind, start: Scaled, space: Scaled, size: Scaled, edge: Scaled) -> Self {
        if size <= Scaled::ZERO || space <= Scaled::ZERO {
            return Copies::NONE;
        }
        let [start, space, size, edge] = [start, space, size, edge].map(|size| i64::from(size.0));
        let space = space + LEADER_SLACK;
        let rest = space % size;
        let (offset, gap) = match kind {
            LeaderKind::Aligned => ((edge - start).rem_euclid(size), 0),
            LeaderKind::Centered => (rest / 2, 0),
            LeaderKind::Expanded => {
                let gaps = space / size + 1;
                (rest / gaps + rest % gaps / 2, rest / gaps)
            }
        };
        Copies {
            next: start + offset,
            step: size + gap,
            end: (start + space).min(i64::from(i32::MAX)) - size,
        }
    }
}

impl Iterator for Copies {
    type Item = Scaled;

    fn next(&mut self) -> Option<Scaled> {
        let at = self.next;
        (at <= self.end).then(|| {
            self.next += self.step;
            Scaled(at as i32)
        })
    }
}

fn or_running(size: Scaled, around: Scaled) -> Scaled {
    if size == RUNNING { around } else { size }
}

impl Engine<'_> {
    pub(crate) fn ship_out(&mut self, boxed: &BoxRef) -> Run<()> {
        self.page_ints[PageInt::DeadCycles as usize] = 0;
        let h_offset = self.vars.size(DimenParam::HOffset);
        let v_offset = self.vars.size(DimenParam::VOffset);
        let [width, height, depth, right, down] =
            [boxed.width, boxed.height, boxed.depth, h_offset, v_offset]
                .map(|size| i64::from(size.0));
        let sizes = [height, depth, height + depth, width];
        let edges = [
            down,
            down + height,
            down + height + depth,
            right,
            right + width,
        ];
        let mut sizes = sizes.iter().chain(&edges);
        if sizes.any(|size| within(*size, MAX_DIMEN).is_none()) {
            return self.report(Problem::HugePage, "");
        }
        let magnification = self.fixed_mag()? as i32;
        let mut ship = Shipper {
            canvas: Canvas::new(&self.meter),
            at: Point {
                x: h_offset,
                y: boxed.height + v_offset,
            },
            in_leaders: false,
            height: match self.vars.size(DimenParam::PdfPageHeight) {
                Scaled::ZERO => boxed.height + boxed.depth + (v_offset + INCH).times(2),
                height => height,
            },
        };
        self.ship_box(&mut ship, boxed)?;
        self.finish_canvas(&mut ship.canvas)?;
        let counts = std::array::from_fn(|index| self.vars.scalar(Scalars::Count, index as u32));
        self.shipped.push_back(Page {
            width: boxed.width,
            height: boxed.height + boxed.depth,
            magnification,
            counts,
            items: ship.canvas.items,
        });
        Ok(())
    }

    fn ship_box(&mut self, ship: &mut Shipper, boxed: &BoxNode) -> Run<()> {
        match boxed.kind {
            BoxKind::Horizontal => self.ship_hbox(ship, boxed),
            BoxKind::Vertical => self.ship_vbox(ship, boxed),
        }
    }

    fn ship_glyph(&mut self, ship: &mut Shipper, font: u16, code: u8) -> Run<()> {
        let mut at = ship.at;
        at.x += self.font(font).spacing.half();
        let glyph = Item::Glyph { font, code, at };
        ship.canvas.add_text(glyph, self.text_color.current)
    }

    fn ship_rule(&mut self, ship: &mut Shipper, at: Point, size: (Scaled, Scaled)) -> Run<()> {
        let (width, height) = size;
        if width > Scaled::ZERO && height > Scaled::ZERO {
            let rule = Item::Rule { at, width, height };
            ship.canvas.add_text(rule, self.text_color.current)?;
        }
        Ok(())
    }

    fn ship_hbox(&mut self, ship: &mut Shipper, boxed: &BoxNode) -> Run<()> {
        let start = ship.at;
        let mut sum = GlueSum::default();
        let rule_at = |x: Scaled, rule: Rule| {
            let depth = or_running(rule.depth, boxed.depth);
            let height = or_running(rule.height, boxed.height) + depth;
            let at = Point {
                x,
                y: start.y + depth,
            };
            (at, height)
        };
        for node in boxed.list.nodes() {
            self.charge(1)?;
            let x = ship.at.x;
            let width = match node {
                Node::Char(glyph) => {
                    self.ship_glyph(ship, glyph.font, glyph.code)?;
                    self.char_info(*glyph).width
                }
                Node::Ligature(ligature) => {
                    let glyph = ligature.glyph;
                    self.ship_glyph(ship, glyph.font, glyph.code)?;
                    self.char_info(glyph).width
                }
                Node::Box(inner) => {
                    ship.at.y = start.y + inner.shift;
                    self.ship_box(ship, inner)?;
                    inner.width
                }
                Node::Rule(rule) => {
                    let (at, height) = rule_at(x, *rule);
                    self.ship_rule(ship, at, (rule.width, height))?;
                    rule.width
                }
                Node::Glue(glue, _) => sum.width(boxed.glue, *glue),
                Node::Leaders(leaders) => {
                    let width = sum.width(boxed.glue, leaders.glue);
                    match &leaders.item {
                        LeaderItem::Rule(rule) => {
                            let (at, height) = rule_at(x, *rule);
                            self.ship_rule(ship, at, (width, height))?;
                        }
                        LeaderItem::Box(inner) => {
                            self.ship_leaders(ship, leaders, inner, start, width, false)?;
                        }
                    }
                    width
                }
                Node::Kern(width, _) | Node::Math(_, width) => *width,
                Node::Whatsit(whatsit) => {
                    self.ship_whatsit(ship, whatsit)?;
                    Scaled::ZERO
                }
                _ => Scaled::ZERO,
            };
            ship.at = Point {
                x: x + width,
                y: start.y,
            };
        }
        Ok(())
    }

    fn ship_vbox(&mut self, ship: &mut Shipper, boxed: &BoxNode) -> Run<()> {
        let start = Point {
            x: ship.at.x,
            y: ship.at.y - boxed.height,
        };
        ship.at = start;
        let mut sum = GlueSum::default();
        for node in boxed.list.nodes() {
            self.charge(1)?;
            let y = ship.at.y;
            let height = match node {
                Node::Box(inner) => {
                    ship.at = Point {
                        x: start.x + inner.shift,
                        y: y + inner.height,
                    };
                    self.ship_box(ship, inner)?;
                    inner.height + inner.depth
                }
                Node::Rule(rule) => {
                    let height = rule.height + rule.depth;
                    let width = or_running(rule.width, boxed.width);
                    let at = Point {
                        x: start.x,
                        y: y + height,
                    };
                    self.ship_rule(ship, at, (width, height))?;
                    height
                }
                Node::Glue(glue, _) => sum.width(boxed.glue, *glue),
                Node::Leaders(leaders) => {
                    let height = sum.width(boxed.glue, leaders.glue);
                    match &leaders.item {
                        LeaderItem::Rule(rule) => {
                            let width = or_running(rule.width, boxed.width);
                            let at = Point {
                                x: start.x,
                                y: y + height,
                            };
                            self.ship_rule(ship, at, (width, height))?;
                        }
                        LeaderItem::Box(inner) => {
                            self.ship_leaders(ship, leaders, inner, start, height, true)?;
                        }
                    }
                    height
                }
                Node::Kern(size, _) => *size,
                Node::Whatsit(whatsit) => {
                    self.ship_whatsit(ship, whatsit)?;
                    Scaled::ZERO
                }
                _ => Scaled::ZERO,
            };
            ship.at = Point {
                x: start.x,
                y: y + height,
            };
        }
        Ok(())
    }

    fn ship_leaders(
        &mut self,
        ship: &mut Shipper,
        leaders: &Leaders,
        inner: &BoxNode,
        edge: Point,
        space: Scaled,
        vertical: bool,
    ) -> Run<()> {
        let (size, start, edge_at) = match vertical {
            true => (inner.height + inner.depth, ship.at.y, edge.y),
            false => (inner.width, ship.at.x, edge.x),
        };
        let copies = Copies::new(leaders.kind, start, space, size, edge_at);
        let outer = std::mem::replace(&mut ship.in_leaders, true);
        for at in copies {
            self.charge(1)?;
            ship.at = match vertical {
                true => Point {
                    x: edge.x + inner.shift,
                    y: at + inner.height,
                },
                false => Point {
                    x: at,
                    y: edge.y + inner.shift,
                },
            };
            self.ship_box(ship, inner)?;
        }
        ship.in_leaders = outer;
        Ok(())
    }

    fn ship_whatsit(&mut self, ship: &mut Shipper, whatsit: &Whatsit) -> Run<()> {
        match whatsit {
            Whatsit::Special(text) => {
                let text = self.text_of(text.tokens())?;
                let text = self.config.encoding.to_host_text(text);
                self.add_output(text.len())?;
                if self.draw_special(&mut ship.canvas, ship.at, &text)? {
                    return Ok(());
                }
                ship.canvas.items.push(Item::Special {
                    at: ship.at,
                    text: text.into(),
                })
            }
            Whatsit::SavePosition => {
                self.last_position = Point {
                    x: ship.at.x + INCH,
                    y: ship.height - (ship.at.y + INCH),
                };
                Ok(())
            }
            _ if ship.in_leaders => Ok(()),
            whatsit => self.run_whatsit(whatsit),
        }
    }

    /// Returns `\mag`. The first use of a `true` unit or the first page fixes
    /// the value for the rest of the run.
    pub(crate) fn fixed_mag(&mut self) -> Run<i64> {
        let mut mag = self.vars.int(IntParam::Mag);
        let fixed = self.fixed_mag.unwrap_or(mag);
        if mag != fixed || !(1..=32_768).contains(&mag) {
            self.report(Problem::BadMagnification, mag.to_string())?;
            mag = if mag == fixed { 1000 } else { fixed };
            let value = crate::store::Value::Int(mag);
            self.vars.set(IntParam::Mag.into(), value, true)?;
        }
        self.fixed_mag = Some(mag);
        Ok(i64::from(mag))
    }
}

#[cfg(kani)]
mod proofs {
    use super::*;

    fn each_copy_is_in_the_space(kind: LeaderKind) {
        let [start, space, size, edge]: [i32; 4] = kani::any();
        let sizes = [start, space, size, edge].map(Scaled);
        let mut copies = Copies::new(kind, sizes[0], sizes[1], sizes[2], sizes[3]);
        if space <= 0 || size <= 0 {
            assert!(copies.next().is_none());
            return;
        }
        let [start, space, size] = [start, space, size].map(i64::from);
        assert!(copies.next >= start);
        let last = (start + space + LEADER_SLACK).min(i64::from(i32::MAX)) - size;
        let at: i64 = kani::any();
        if at < copies.next {
            return;
        }
        copies.next = at;
        let copy = copies.next().map(|at| i64::from(at.0));
        assert!(copy == (at <= last).then_some(at));
        assert!(copy.is_none() || copies.next >= at + size);
    }

    #[kani::proof]
    fn each_copy_of_aligned_leaders_is_in_the_space() {
        each_copy_is_in_the_space(LeaderKind::Aligned);
    }

    #[kani::proof]
    fn each_copy_of_centered_leaders_is_in_the_space() {
        each_copy_is_in_the_space(LeaderKind::Centered);
    }

    #[kani::proof]
    fn each_copy_of_expanded_leaders_is_in_the_space() {
        each_copy_is_in_the_space(LeaderKind::Expanded);
    }
}
