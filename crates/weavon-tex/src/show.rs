//! The text of `\showbox`, as TeX writes it in the log.

use std::fmt::{self, Write};

use crate::engine::{Engine, Run};
use crate::node::{
    BoxKind, BoxNode, GlueKind, GlueSet, Glyph, KernKind, LeaderItem, LeaderKind, List, Margin,
    MathEdge, Node, RUNNING, Rule, Unset, Whatsit,
};
use crate::pdf::Late;
use crate::primitives::IntParam;
use crate::scaled::{Glue, Order, Scaled, write_scaled};
use crate::text::LimitedText;

/// The largest ratio of a glue set that TeX writes.
const LARGEST_RATIO: f64 = 20_000.0;

struct Shown {
    out: LimitedText,
    prefix: String,
    depth: usize,
    breadth: usize,
}

fn sized(size: Scaled) -> String {
    let mut text = String::new();
    write_scaled(&mut text, size.0, "");
    text
}

fn rule_size(size: Scaled) -> String {
    if size == RUNNING {
        "*".to_owned()
    } else {
        sized(size)
    }
}

pub(crate) fn rule_sizes(rule: Rule) -> String {
    let [height, depth, width] = [rule.height, rule.depth, rule.width].map(rule_size);
    format!("({height}+{depth})x{width}")
}

fn component(size: Scaled, order: Order) -> String {
    let unit = match order {
        Order::Normal => "",
        Order::Fil => "fil",
        Order::Fill => "fill",
        Order::Filll => "filll",
    };
    sized(size) + unit
}

pub(crate) fn glue_text(glue: Glue, unit: &str) -> String {
    let mut text = String::new();
    glue.write(&mut text, unit);
    text
}

impl Engine<'_> {
    pub(crate) fn show_box(&mut self, register: u32) -> Run<()> {
        let threshold = self.vars.int(IntParam::ShowBoxDepth);
        let breadth = self.vars.int(IntParam::ShowBoxBreadth);
        let mut shown = Shown {
            out: self.empty_output(),
            prefix: String::new(),
            depth: usize::try_from(threshold).unwrap_or(0),
            breadth: usize::try_from(breadth).unwrap_or(0),
        };
        if shown.breadth == 0 {
            shown.breadth = 5;
        }
        self.write_paid(&mut shown.out, |engine, out| {
            write!(out, "> ")?;
            engine.write_command(out, "box")?;
            write!(out, "{register}=")
        })?;
        match self.vars.boxed(register).cloned() {
            None => self.write_paid(&mut shown.out, |_, out| out.write_str("void"))?,
            Some(boxed) if threshold >= 0 => self.show_node(&mut shown, &Node::Box(boxed))?,
            Some(_) => self.write_paid(&mut shown.out, |_, out| out.write_str(" []"))?,
        }
        self.add_message(shown.out.into_string())
    }

    fn show_list(&mut self, shown: &mut Shown, list: &List, mark: char) -> Run<()> {
        shown.prefix.push(mark);
        if shown.prefix.len() > shown.depth {
            if !list.is_empty() {
                self.write_paid(&mut shown.out, |_, out| out.write_str(" []"))?;
            }
        } else {
            for (index, node) in list.nodes().iter().enumerate() {
                if index == shown.breadth {
                    let prefix = &shown.prefix;
                    self.write_paid(&mut shown.out, |_, out| write!(out, "\n{prefix}etc."))?;
                    break;
                }
                self.show_node(shown, node)?;
            }
        }
        shown.prefix.pop();
        Ok(())
    }

    fn show_node(&mut self, shown: &mut Shown, node: &Node) -> Run<()> {
        let prefix = &shown.prefix;
        self.write_paid(&mut shown.out, |engine, out| {
            write!(out, "\n{prefix}")?;
            engine.write_node(out, node)
        })?;
        match node {
            Node::Box(boxed) => self.show_list(shown, &boxed.list, '.'),
            Node::Unset(unset) => self.show_list(shown, &unset.list, '.'),
            Node::Insert(insert) => self.show_list(shown, &insert.list, '.'),
            Node::Adjust(list) => self.show_list(shown, list, '.'),
            Node::Leaders(leaders) => {
                let item = match &leaders.item {
                    LeaderItem::Box(boxed) => Node::Box(boxed.clone()),
                    LeaderItem::Rule(rule) => Node::Rule(*rule),
                };
                shown.prefix.push('.');
                if shown.prefix.len() > shown.depth {
                    self.write_paid(&mut shown.out, |_, out| out.write_str(" []"))?;
                } else {
                    self.show_node(shown, &item)?;
                }
                shown.prefix.pop();
                Ok(())
            }
            Node::Discretionary(parts) => {
                self.show_list(shown, &parts.pre, '.')?;
                self.show_list(shown, &parts.post, '|')
            }
            Node::Mark(mark) => self.show_tokens(shown, mark.text.tokens()),
            Node::Whatsit(whatsit) => match &**whatsit {
                Whatsit::Special(Late { text, .. }) | Whatsit::Write(_, text) => {
                    self.show_tokens(shown, text.tokens())
                }
                _ => Ok(()),
            },
            _ => Ok(()),
        }
    }

    fn show_tokens(&mut self, shown: &mut Shown, tokens: &[crate::token::Token]) -> Run<()> {
        self.write_paid(&mut shown.out, |_, out| out.write_char('{'))?;
        self.write_tokens(&mut shown.out, tokens)?;
        self.write_paid(&mut shown.out, |_, out| out.write_char('}'))
    }

    fn write_glyph(&self, out: &mut LimitedText, glyph: Glyph) -> fmt::Result {
        self.write_name(out, self.font(glyph.font).identifier)?;
        out.write_char(' ')?;
        self.write_code(out, glyph.code)
    }

    /// Writes a character as TeX does. `\newlinechar` is the end of a line, and
    /// a different code that is not printable ASCII has the notation `^^`.
    fn write_code(&self, out: &mut LimitedText, code: u8) -> fmt::Result {
        match code {
            _ if self.char_param(IntParam::NewLineChar) == Some(char::from(code)) => {
                out.write_char('\n')
            }
            b' '..=b'~' => out.write_char(char::from(code)),
            0..=0x7f => write!(out, "^^{}", char::from(code ^ 0x40)),
            _ => write!(out, "^^{code:02x}"),
        }
    }

    fn write_box(&self, out: &mut LimitedText, boxed: &BoxNode) -> fmt::Result {
        self.write_command(
            out,
            match boxed.kind {
                BoxKind::Horizontal => "hbox(",
                BoxKind::Vertical => "vbox(",
            },
        )?;
        let [height, depth, width] = [boxed.height, boxed.depth, boxed.width].map(sized);
        write!(out, "{height}+{depth})x{width}")?;
        let (sign, order, ratio) = match boxed.glue {
            GlueSet::Natural => ("", Order::Normal, 0.0),
            GlueSet::Stretch(order, ratio) => ("", order, ratio),
            GlueSet::Shrink(order, ratio) => ("- ", order, ratio),
        };
        if ratio != 0.0 {
            write!(out, ", glue set {sign}")?;
            if ratio.abs() > LARGEST_RATIO {
                out.write_str(if ratio > 0.0 { ">" } else { "< -" })?;
                out.write_str(&component(Scaled(20_000 << 16), order))?;
            } else {
                let ratio = Scaled((65_536.0 * ratio).round() as i32);
                out.write_str(&component(ratio, order))?;
            }
        }
        if boxed.shift != Scaled::ZERO {
            write!(out, ", shifted {}", sized(boxed.shift))?;
        }
        if boxed.is_display {
            out.write_str(", display")?;
        }
        Ok(())
    }

    fn write_unset(&self, out: &mut LimitedText, unset: &Unset) -> fmt::Result {
        self.write_command(out, "unsetbox(")?;
        let [height, depth, width] = [unset.height, unset.depth, unset.width].map(sized);
        write!(out, "{height}+{depth})x{width}")?;
        if unset.spans > 0 {
            write!(out, " ({} columns)", unset.spans + 1)?;
        }
        for (word, (size, order)) in [("stretch", unset.stretch), ("shrink", unset.shrink)] {
            if size != Scaled::ZERO {
                write!(out, ", {word} {}", component(size, order))?;
            }
        }
        Ok(())
    }

    fn write_rule(&self, out: &mut LimitedText, rule: Rule) -> fmt::Result {
        self.write_command(out, "rule")?;
        out.write_str(&rule_sizes(rule))
    }

    fn write_stream(&self, out: &mut LimitedText, name: &str, stream: i32) -> fmt::Result {
        self.write_command(out, name)?;
        match stream {
            0..=15 => write!(out, "{stream}"),
            ..0 => out.write_char('-'),
            18 => out.write_char('-'),
            _ => out.write_char('*'),
        }
    }

    fn write_node(&self, out: &mut LimitedText, node: &Node) -> fmt::Result {
        match node {
            Node::Char(glyph) => self.write_glyph(out, *glyph),
            Node::Ligature(ligature) => {
                self.write_glyph(out, ligature.glyph)?;
                out.write_str(" (ligature ")?;
                if ligature.left_boundary {
                    out.write_char('|')?;
                }
                for code in ligature.original.items() {
                    self.write_code(out, *code)?;
                }
                if ligature.right_boundary {
                    out.write_char('|')?;
                }
                out.write_char(')')
            }
            Node::Kern(size, kind) => {
                let name = if *kind == KernKind::Mu {
                    "mkern"
                } else {
                    "kern"
                };
                self.write_command(out, name)?;
                if matches!(kind, KernKind::Explicit | KernKind::Accent) {
                    out.write_char(' ')?;
                }
                out.write_str(&sized(*size))?;
                out.write_str(match kind {
                    KernKind::Accent => " (for accent)",
                    KernKind::Mu => "mu",
                    KernKind::Margin(Margin::Left) => " (left margin)",
                    KernKind::Margin(Margin::Right) => " (right margin)",
                    _ => "",
                })
            }
            Node::Glue(glue, kind) => {
                self.write_command(out, "glue")?;
                match kind {
                    GlueKind::Normal => {}
                    GlueKind::Param(param) => {
                        out.write_char('(')?;
                        self.write_command(out, param.name())?;
                        out.write_char(')')?;
                    }
                    GlueKind::NonScript => {
                        out.write_char('(')?;
                        self.write_command(out, "nonscript")?;
                        return out.write_char(')');
                    }
                    GlueKind::Mu => {
                        out.write_char('(')?;
                        self.write_command(out, "mskip")?;
                        out.write_char(')')?;
                    }
                }
                let unit = if *kind == GlueKind::Mu { "mu" } else { "" };
                write!(out, " {}", glue_text(*glue, unit))
            }
            Node::Leaders(leaders) => {
                self.write_command(
                    out,
                    match leaders.kind {
                        LeaderKind::Aligned => "leaders ",
                        LeaderKind::Centered => "cleaders ",
                        LeaderKind::Expanded => "xleaders ",
                    },
                )?;
                out.write_str(&glue_text(leaders.glue, ""))
            }
            Node::Penalty(penalty) => {
                self.write_command(out, "penalty ")?;
                write!(out, "{penalty}")
            }
            Node::Rule(rule) => self.write_rule(out, *rule),
            Node::Box(boxed) => self.write_box(out, boxed),
            Node::Unset(unset) => self.write_unset(out, unset),
            Node::Discretionary(parts) => {
                self.write_command(out, "discretionary")?;
                if parts.replace > 0 {
                    write!(out, " replacing {}", parts.replace)?;
                }
                Ok(())
            }
            Node::Mark(mark) => {
                self.write_command(out, "mark")?;
                if mark.class != 0 {
                    write!(out, "s{}", mark.class)?;
                }
                Ok(())
            }
            Node::Insert(insert) => {
                self.write_command(out, "insert")?;
                let glue = glue_text(insert.split_top, "");
                let [size, depth] = [insert.size, insert.max_depth].map(sized);
                let (class, cost) = (insert.class, insert.cost);
                write!(
                    out,
                    "{class}, natural size {size}; split({glue},{depth}); float cost {cost}"
                )
            }
            Node::Adjust(_) => self.write_command(out, "vadjust"),
            Node::Whatsit(whatsit) => match &**whatsit {
                Whatsit::Special(late) => {
                    self.write_command(out, "special")?;
                    out.write_str(if late.at_ship_out { " shipout" } else { "" })
                }
                Whatsit::SavePosition => self.write_command(out, "pdfsavepos"),
                Whatsit::Write(stream, _) => self.write_stream(out, "write", *stream),
                Whatsit::OpenOut(stream, name) => {
                    self.write_stream(out, "openout", *stream)?;
                    write!(out, "={}", String::from_utf8_lossy(name.items()))
                }
                Whatsit::CloseOut(stream) => self.write_stream(out, "closeout", *stream),
                Whatsit::Language(language) => {
                    self.write_command(out, "setlanguage")?;
                    let (left, right) = (language.left_min, language.right_min);
                    write!(out, "{} (hyphenmin {left},{right})", language.number)
                }
                Whatsit::Pdf(node) => self.write_pdf_node(out, node),
            },
            Node::Math(edge, width) => {
                self.write_command(
                    out,
                    match edge {
                        MathEdge::On => "mathon",
                        MathEdge::Off => "mathoff",
                    },
                )?;
                if *width != Scaled::ZERO {
                    write!(out, ", surrounded {}", sized(*width))?;
                }
                Ok(())
            }
            // Only a formula that is not complete has such nodes.
            Node::Noad(_) | Node::Style(_) | Node::Choice(_) => out.write_str("formula"),
        }
    }
}
