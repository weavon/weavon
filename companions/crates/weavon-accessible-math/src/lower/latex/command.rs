use super::{Alphabet, Atom, Font, MathNode, Parser, Problem, SourceError, Token, binomial, fail};
use crate::symbols::{self, Class};

fn font_command(name: &str) -> Option<Font> {
    let (alphabet, joins_letters) = match name {
        "mathrm" | "mathup" => (None, true),
        "mathnormal" => return Some(Font::default()),
        "mathit" => (Some(Alphabet::Italic), true),
        "mathbf" | "mathbfup" => (Some(Alphabet::Bold), true),
        "boldsymbol" | "bm" | "pmb" | "mathbold" => (Some(Alphabet::BoldItalic), false),
        "mathbfit" => (Some(Alphabet::BoldItalic), true),
        "mathcal" | "mathscr" => (Some(Alphabet::Script), true),
        "mathfrak" => (Some(Alphabet::Fraktur), true),
        "mathbb" | "mathds" | "mathbbm" | "Bbb" => (Some(Alphabet::DoubleStruck), true),
        "mathsf" => (Some(Alphabet::SansSerif), true),
        "mathtt" => (Some(Alphabet::Monospace), true),
        _ => return None,
    };
    Some(Font {
        alphabet,
        upright: alphabet.is_none(),
        joins_letters,
    })
}

fn font_switch(name: &str) -> Option<Font> {
    font_command(match name {
        "rm" => "mathrm",
        "it" => "mathit",
        "bf" => "mathbf",
        "cal" => "mathcal",
        "sf" => "mathsf",
        "tt" => "mathtt",
        "frak" => "mathfrak",
        "boldmath" => "boldsymbol",
        _ => return None,
    })
}

fn space_width(name: &str) -> Option<&'static str> {
    Some(match name {
        "," | "thinspace" => "0.1667em",
        ":" | ">" | "medspace" => "0.2222em",
        ";" | "thickspace" => "0.2778em",
        "!" | "negthinspace" | "negmedspace" | "negthickspace" => "-0.1667em",
        " " | "\n" | "\t" | "space" | "nobreakspace" => "0.3333em",
        "enspace" | "enskip" => "0.5em",
        "quad" => "1em",
        "qquad" => "2em",
        _ => return None,
    })
}

fn long_arrow(name: &str) -> Option<char> {
    Some(match name {
        "xrightarrow" => '→',
        "xleftarrow" => '←',
        "xleftrightarrow" => '↔',
        "xRightarrow" => '⇒',
        "xLeftarrow" => '⇐',
        "xmapsto" => '↦',
        "xhookrightarrow" => '↪',
        "xlongequal" => '=',
        _ => return None,
    })
}

fn enclosure(name: &str) -> Option<&'static str> {
    Some(match name {
        "boxed" | "fbox" => "box",
        "cancel" => "updiagonalstrike",
        "bcancel" => "downdiagonalstrike",
        "xcancel" => "updiagonalstrike downdiagonalstrike",
        _ => return None,
    })
}

fn space(width: &str) -> MathNode {
    MathNode::Mspace {
        width: width.to_owned(),
    }
}

impl<'a> Parser<'a> {
    pub(super) fn take_switch(&mut self, name: &str) -> bool {
        let font = font_switch(name);
        let is_switch = font.is_some()
            || matches!(
                name,
                "displaystyle"
                    | "textstyle"
                    | "scriptstyle"
                    | "scriptscriptstyle"
                    | "nonumber"
                    | "notag"
                    | "hfill"
                    | "allowbreak"
                    | "nobreak"
                    | "relax"
                    | "null"
                    | "mathstrut"
                    | "strut"
                    | "/"
            );
        if is_switch {
            self.next();
        }
        if let Some(font) = font {
            self.font = font;
        }
        is_switch
    }

    fn boxed_argument(&mut self) -> Result<Box<MathNode>, SourceError> {
        self.argument().map(Box::new)
    }

    pub(super) fn command(&mut self, name: &str, start: usize) -> Result<Atom, SourceError> {
        if let Some(font) = font_command(name) {
            return self.styled_argument(font).map(Atom::from);
        }
        if let Some(width) = space_width(name) {
            return Ok(space(width).into());
        }
        if let Some(arrow) = long_arrow(name) {
            return self.long_arrow(arrow).map(Atom::from);
        }
        if let Some(notation) = enclosure(name) {
            return self.enclosed(notation).map(Atom::from);
        }
        if let Some(size) = name.strip_prefix("big").or(name.strip_prefix("Big"))
            && matches!(size, "" | "l" | "r" | "m" | "g" | "gl" | "gr" | "gm")
        {
            return self.delimiter().map(Atom::from);
        }
        match name {
            "frac" | "dfrac" | "tfrac" | "cfrac" | "nicefrac" | "sfrac" => self.fraction(),
            "binom" | "dbinom" | "tbinom" => self.binomial(),
            "sqrt" => self.root(),
            "left" => self.fenced().map(Atom::from),
            "middle" => self.delimiter().map(Atom::from),
            "begin" => self.environment().map(Atom::from),
            "substack" => self.substack().map(Atom::from),
            "operatorname" | "operatornamewithlimits" => self.operator_name(name),
            "mathop" => self.large_operator(),
            "mathrel" | "mathbin" | "mathord" | "mathopen" | "mathclose" | "mathpunct"
            | "mathinner" | "mathclap" | "mathllap" | "mathrlap" | "smash" | "ensuremath" => {
                self.argument().map(Atom::from)
            }
            "phantom" | "hphantom" | "vphantom" => self.argument().map(|_| space("0").into()),
            "underline" => self.marked_below('¯'),
            "underbrace" => self.marked_below('⏟'),
            "underbracket" => self.marked_below('⎵'),
            "underparen" => self.marked_below('⏝'),
            "overset" | "stackrel" => self.overset(),
            "underset" => self.underset(),
            "not" => self.negated(start),
            "text" | "textrm" | "textnormal" | "textup" | "textmd" | "textbf" | "textit"
            | "textsl" | "textsc" | "textsf" | "texttt" | "emph" | "mbox" | "hbox" => {
                self.text().map(|text| MathNode::Mrow(text).into())
            }
            "color" | "label" => self.raw_group().map(|_| space("0").into()),
            "textcolor" | "mathcolor" => {
                self.raw_group()?;
                self.argument().map(Atom::from)
            }
            "tag" => self.tag(),
            "bmod" => Ok(MathNode::mi("mod").into()),
            "mod" | "pmod" => self.modulus(name == "pmod"),
            "dots" => {
                let ch = if self.is_before_operator() {
                    '⋯'
                } else {
                    '…'
                };
                Ok(self.character(ch).into())
            }
            "Re" => Ok(self.fraktur('R')),
            "Im" => Ok(self.fraktur('I')),
            "hspace" | "mspace" => {
                self.take(Token::Char('*'));
                self.raw_group().map(|width| space(width.trim()).into())
            }
            "kern" | "mkern" | "hskip" | "mskip" => Ok(space(self.length()).into()),
            _ => self.symbol(name, start),
        }
    }

    fn fraction(&mut self) -> Result<Atom, SourceError> {
        let node = MathNode::Mfrac {
            numerator: self.boxed_argument()?,
            denominator: self.boxed_argument()?,
            bar: true,
        };
        Ok(node.into())
    }

    fn binomial(&mut self) -> Result<Atom, SourceError> {
        let (upper, lower) = (self.boxed_argument()?, self.boxed_argument()?);
        Ok(MathNode::Mrow(binomial(upper, lower)).into())
    }

    fn root(&mut self) -> Result<Atom, SourceError> {
        let index = self.optional()?;
        let radicand = self.boxed_argument()?;
        let node = match index {
            Some(index) => MathNode::Mroot {
                radicand,
                index: Box::new(MathNode::Mrow(index)),
            },
            None => MathNode::Msqrt(vec![*radicand]),
        };
        Ok(node.into())
    }

    fn operator_name(&mut self, command: &str) -> Result<Atom, SourceError> {
        let has_star = self.take(Token::Char('*'));
        let font = Font {
            upright: true,
            joins_letters: true,
            ..Font::default()
        };
        Ok(Atom {
            node: joined_name(self.styled_argument(font)?),
            is_function: true,
            is_stacked: has_star || command == "operatornamewithlimits",
        })
    }

    fn large_operator(&mut self) -> Result<Atom, SourceError> {
        let node = joined_name(self.argument()?);
        Ok(Atom {
            is_function: matches!(&node, MathNode::Mi { text, .. } if text.len() > 1),
            is_stacked: true,
            node,
        })
    }

    fn overset(&mut self) -> Result<Atom, SourceError> {
        let over = self.boxed_argument()?;
        let base = self.boxed_argument()?;
        Ok(MathNode::Mover { base, over }.into())
    }

    fn underset(&mut self) -> Result<Atom, SourceError> {
        let under = self.boxed_argument()?;
        let base = self.boxed_argument()?;
        Ok(MathNode::Munder { base, under }.into())
    }

    fn negated(&mut self, start: usize) -> Result<Atom, SourceError> {
        match self.argument()? {
            MathNode::Mo(text) => Ok(MathNode::Mo(text + "\u{338}").into()),
            _ => fail(start, Problem::Expected("a relation after `\\not`")),
        }
    }

    fn tag(&mut self) -> Result<Atom, SourceError> {
        let has_star = self.take(Token::Char('*'));
        let mut tag = self.text()?;
        if !has_star {
            tag.insert(0, MathNode::Mtext("(".to_owned()));
            tag.push(MathNode::Mtext(")".to_owned()));
        }
        Ok(MathNode::Mrow(tag).into())
    }

    fn modulus(&mut self, has_parentheses: bool) -> Result<Atom, SourceError> {
        let mut row = vec![MathNode::mi("mod"), self.argument()?];
        if has_parentheses {
            row.insert(0, MathNode::mo('('));
            row.push(MathNode::mo(')'));
        }
        Ok(MathNode::Mrow(row).into())
    }

    fn symbol(&mut self, name: &str, start: usize) -> Result<Atom, SourceError> {
        if let Some(ch) = symbols::command(name) {
            return Ok(self.character(ch).into());
        }
        if let Some(function) = symbols::function_command(name) {
            return Ok(Atom {
                node: MathNode::mi(function.name),
                is_function: false,
                is_stacked: function.limits_below,
            });
        }
        if let Some(mark) = symbols::accent_command(name) {
            let node = MathNode::Mover {
                base: self.boxed_argument()?,
                over: Box::new(MathNode::mo(mark)),
            };
            return Ok(Atom {
                is_stacked: matches!(mark, '⏞' | '⎴' | '⏜'),
                ..node.into()
            });
        }
        fail(start, Problem::UnsupportedCommand(format!("\\{name}")))
    }

    fn is_before_operator(&mut self) -> bool {
        let ch = match self.peek() {
            Token::Char('-') => Some('−'),
            Token::Char('*') => Some('∗'),
            Token::Char(ch) => Some(ch),
            Token::Command(name) => symbols::command(name),
            _ => None,
        };
        matches!(
            ch.and_then(symbols::class),
            Some(Class::Binary | Class::Relation | Class::Large | Class::Integral)
        )
    }

    fn fraktur(&self, ch: char) -> Atom {
        MathNode::mi(Alphabet::Fraktur.apply(ch)).into()
    }

    fn styled_argument(&mut self, font: Font) -> Result<MathNode, SourceError> {
        let outer = self.font;
        let is_bold = |alphabet| matches!(alphabet, Some(Alphabet::Bold | Alphabet::BoldItalic));
        self.font = match (outer.alphabet, font.alphabet) {
            (outer, Some(inner)) if is_bold(outer) => Font {
                alphabet: Some(inner.bold()),
                ..font
            },
            (Some(inner), new) if is_bold(new) => Font {
                alphabet: Some(inner.bold()),
                ..outer
            },
            _ => font,
        };
        let node = self.argument();
        self.font = outer;
        node
    }

    fn marked_below(&mut self, mark: char) -> Result<Atom, SourceError> {
        let node = MathNode::Munder {
            base: self.boxed_argument()?,
            under: Box::new(MathNode::mo(mark)),
        };
        Ok(Atom {
            is_stacked: mark != '¯',
            ..node.into()
        })
    }

    fn long_arrow(&mut self, arrow: char) -> Result<MathNode, SourceError> {
        let under = self.optional()?.filter(|row| !row.is_empty());
        let over = self.boxed_argument()?;
        let base = Box::new(MathNode::mo(arrow));
        let is_empty = *over == MathNode::default();
        Ok(match under.map(|row| Box::new(MathNode::Mrow(row))) {
            Some(under) if is_empty => MathNode::Munder { base, under },
            Some(under) => MathNode::Munderover { base, under, over },
            None if is_empty => *base,
            None => MathNode::Mover { base, over },
        })
    }

    fn enclosed(&mut self, notation: &str) -> Result<MathNode, SourceError> {
        Ok(MathNode::Menclose {
            notation: notation.to_owned(),
            body: vec![self.argument()?],
        })
    }

    fn fenced(&mut self) -> Result<MathNode, SourceError> {
        let mut nodes = vec![self.delimiter()?];
        nodes.extend(self.row(super::Stop::Token)?);
        self.require(Token::Command("right"), "`\\right`")?;
        nodes.push(self.delimiter()?);
        Ok(MathNode::Mrow(nodes))
    }

    /// A period is the empty delimiter.
    fn delimiter(&mut self) -> Result<MathNode, SourceError> {
        self.skip_space();
        let start = self.offset;
        let ch = match self.next() {
            Token::Char('.') => return Ok(MathNode::default()),
            Token::Char('<') => '⟨',
            Token::Char('>') => '⟩',
            Token::Char(ch) => ch,
            Token::Command(name) => match symbols::command(name) {
                Some(ch) => ch,
                None => return fail(start, Problem::Expected("a delimiter")),
            },
            Token::End => return fail(start, Problem::UnexpectedEnd),
            _ => return fail(start, Problem::Expected("a delimiter")),
        };
        Ok(MathNode::mo(ch))
    }

    fn length(&mut self) -> &'a str {
        self.skip_space();
        let rest = self.rest();
        let number = rest.find(|ch: char| !ch.is_ascii_digit() && !matches!(ch, '-' | '+' | '.'));
        let number = number.unwrap_or(rest.len());
        let unit = rest.get(number..).unwrap_or_default();
        let space = unit.len() - unit.trim_start().len();
        let letters = unit
            .trim_start()
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
        let length = rest
            .get(..number + space + letters.min(2))
            .unwrap_or_default();
        self.offset += length.len();
        length
    }
}

fn joined_name(node: MathNode) -> MathNode {
    let MathNode::Mrow(body) = &node else {
        return node;
    };
    let mut name = String::new();
    for part in body {
        match part {
            MathNode::Mi { text, .. } | MathNode::Mn(text) | MathNode::Mtext(text) => {
                name.push_str(text);
            }
            MathNode::Mo(text) if matches!(text.as_str(), "-" | "∗") => name.push_str(text),
            MathNode::Mspace { width } if width.starts_with('-') => {}
            MathNode::Mspace { .. } => name.push(' '),
            _ => return node,
        }
    }
    if name.is_empty() {
        return node;
    }
    MathNode::mi(name)
}
