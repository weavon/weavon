use crate::alphabet::Alphabet;
use crate::error::{Problem, SourceError, fail};
use crate::mathml::{Display, MathNode, single_char};
use crate::symbols;
use crate::xml::{self, Element};

pub(super) fn formula(source: &str) -> Result<MathNode, SourceError> {
    let root = xml::parse(source)?;
    match root.name {
        "oMath" => Ok(MathNode::Math {
            display: Display::Inline,
            body: row(&root)?,
        }),
        "oMathPara" => {
            let mut lines = Vec::new();
            for formula in root.elements().filter(|child| child.name == "oMath") {
                lines.push(row(formula)?);
            }
            Ok(MathNode::Math {
                display: Display::Block,
                body: match <[Vec<MathNode>; 1]>::try_from(lines) {
                    Ok([only]) => only,
                    Err(lines) => vec![table(lines.into_iter().map(|line| vec![line]))],
                },
            })
        }
        name => fail(root.offset, Problem::UnsupportedElement(name.to_owned())),
    }
}

fn row(element: &Element<'_>) -> Result<Vec<MathNode>, SourceError> {
    let mut nodes = Vec::new();
    let mut run: Option<Run> = None;
    for child in element.elements() {
        if child.name == "r" {
            let next = Run::read(child)?;
            match &mut run {
                Some(run) if run.is_joined_by(&next) => run.text.push_str(&next.text),
                _ => {
                    if let Some(run) = run.replace(next) {
                        run.push_nodes(&mut nodes);
                    }
                }
            }
        } else if !has_no_content(child.name) {
            if let Some(run) = run.take() {
                run.push_nodes(&mut nodes);
            }
            if is_structure_deleted(child) {
                push_parts(&mut nodes, child)?;
            } else {
                push(&mut nodes, child)?;
            }
        }
    }
    if let Some(run) = run {
        run.push_nodes(&mut nodes);
    }
    Ok(nodes)
}

fn push(nodes: &mut Vec<MathNode>, element: &Element<'_>) -> Result<(), SourceError> {
    let part = |name| argument(element, name);
    let node = match element.name {
        "f" => MathNode::Mfrac {
            numerator: part("num")?,
            denominator: part("den")?,
            bar: property(element, "type") != Some("noBar"),
        },
        "sSup" => MathNode::Msup {
            base: part("e")?,
            superscript: part("sup")?,
        },
        "sSub" => MathNode::Msub {
            base: part("e")?,
            subscript: part("sub")?,
        },
        "sSubSup" => MathNode::Msubsup {
            base: part("e")?,
            subscript: part("sub")?,
            superscript: part("sup")?,
        },
        "sPre" => {
            nodes.push(MathNode::Msubsup {
                base: Box::default(),
                subscript: part("sub")?,
                superscript: part("sup")?,
            });
            *part("e")?
        }
        "rad" => {
            let radicand = part("e")?;
            let index = part("deg")?;
            if is_on(element, "degHide") || *index == MathNode::default() {
                MathNode::Msqrt(vec![*radicand])
            } else {
                MathNode::Mroot { radicand, index }
            }
        }
        "nary" => {
            nodes.push(large_operator(element)?);
            *part("e")?
        }
        "d" => delimited(element)?,
        "func" => {
            nodes.push(*part("fName")?);
            nodes.push(MathNode::mo('\u{2061}'));
            *part("e")?
        }
        "limLow" => MathNode::Munder {
            base: part("e")?,
            under: part("lim")?,
        },
        "limUpp" => MathNode::Mover {
            base: part("e")?,
            over: part("lim")?,
        },
        "acc" => MathNode::Mover {
            base: part("e")?,
            over: Box::new(MathNode::mo(character(element, "chr", "\u{302}"))),
        },
        "bar" => marked(part("e")?, "¯", property(element, "pos") == Some("top")),
        "groupChr" => marked(
            part("e")?,
            character(element, "chr", "⏟"),
            property(element, "pos") == Some("top"),
        ),
        "m" => {
            let rows = element.elements().filter(|child| child.name == "mr");
            table(rows.map(lines).collect::<Result<Vec<_>, _>>()?)
        }
        "eqArr" => {
            let is_marker = |node: &MathNode| node.operator_char() == Some('&');
            let mut lines = lines(element)?;
            for line in &mut lines {
                line.retain(|node| !is_marker(node));
            }
            table(lines.into_iter().map(|line| vec![line]))
        }
        "borderBox" => boxed(element)?,
        "phant" if is_off(element, "show") => return Ok(()),
        "box" | "phant" => *part("e")?,
        "ins" | "moveTo" | "hyperlink" | "smartTag" | "customXml" | "sdt" | "sdtContent"
        | "oMath" => MathNode::Mrow(row(element)?),
        name => {
            return fail(element.offset, Problem::UnsupportedElement(name.to_owned()));
        }
    };
    nodes.push(node);
    Ok(())
}

fn push_parts(nodes: &mut Vec<MathNode>, element: &Element<'_>) -> Result<(), SourceError> {
    for part in element.elements() {
        if part.name == "mr" {
            push_parts(nodes, part)?;
        } else if !has_no_content(part.name) {
            nodes.push(MathNode::Mrow(row(part)?));
        }
    }
    Ok(())
}

fn has_no_content(name: &str) -> bool {
    const PROPERTIES: [&str; 26] = [
        "accPr",
        "argPr",
        "barPr",
        "borderBoxPr",
        "boxPr",
        "ctrlPr",
        "customXmlPr",
        "dPr",
        "eqArrPr",
        "fPr",
        "funcPr",
        "groupChrPr",
        "limLowPr",
        "limUppPr",
        "mPr",
        "naryPr",
        "phantPr",
        "rPr",
        "radPr",
        "sPrePr",
        "sSubPr",
        "sSubSupPr",
        "sSupPr",
        "sdtEndPr",
        "sdtPr",
        "smartTagPr",
    ];
    const MARKERS: [&str; 5] = [
        "bookmarkEnd",
        "bookmarkStart",
        "permEnd",
        "permStart",
        "proofErr",
    ];
    const DELETIONS: [&str; 2] = ["del", "moveFrom"];
    PROPERTIES.contains(&name)
        || MARKERS.contains(&name)
        || DELETIONS.contains(&name)
        || name.ends_with("RangeStart")
        || name.ends_with("RangeEnd")
}

/// A tracked deletion of the structure alone, for example of a fraction bar,
/// is in the control properties. The parts of the structure stay.
fn is_structure_deleted(element: &Element<'_>) -> bool {
    setting(element, "ctrlPr").is_some_and(|properties| {
        let mut marks = properties.elements();
        marks.any(|mark| matches!(mark.name, "del" | "moveFrom"))
    })
}

fn argument(element: &Element<'_>, name: &str) -> Result<Box<MathNode>, SourceError> {
    let nodes = match element.child(name) {
        Some(child) => row(child)?,
        None => Vec::new(),
    };
    Ok(Box::new(MathNode::Mrow(nodes)))
}

fn lines(element: &Element<'_>) -> Result<Vec<Vec<MathNode>>, SourceError> {
    let cells = element.elements().filter(|child| child.name == "e");
    cells.map(row).collect()
}

fn table(rows: impl IntoIterator<Item = Vec<Vec<MathNode>>>) -> MathNode {
    let cells = |row: Vec<Vec<MathNode>>| row.into_iter().map(MathNode::Mtd).collect();
    MathNode::Mtable(
        rows.into_iter()
            .map(|row| MathNode::Mtr(cells(row)))
            .collect(),
    )
}

fn setting<'e>(element: &'e Element<'_>, name: &str) -> Option<&'e Element<'e>> {
    element
        .elements()
        .filter(|child| child.name.ends_with("Pr"))
        .find_map(|properties| properties.child(name))
}

fn property<'e>(element: &'e Element<'_>, name: &str) -> Option<&'e str> {
    setting(element, name)?.property_value()
}

/// An empty value means that there is no character.
fn character<'e>(element: &'e Element<'_>, name: &str, usual: &'static str) -> &'e str {
    match setting(element, name) {
        Some(setting) => setting.property_value().unwrap_or_default(),
        None => usual,
    }
}

fn is_on(element: &Element<'_>, name: &str) -> bool {
    setting(element, name).is_some() && !is_off(element, name)
}

fn is_off(element: &Element<'_>, name: &str) -> bool {
    matches!(property(element, name), Some("0" | "off" | "false"))
}

fn marked(base: Box<MathNode>, mark: &str, is_top: bool) -> MathNode {
    let mark = Box::new(MathNode::mo(mark));
    if is_top {
        MathNode::Mover { base, over: mark }
    } else {
        MathNode::Munder { base, under: mark }
    }
}

fn large_operator(element: &Element<'_>) -> Result<MathNode, SourceError> {
    let limit = |name, hide| {
        if is_on(element, hide) {
            Ok(None)
        } else {
            argument(element, name)
                .map(|node| Some(node).filter(|node| **node != MathNode::default()))
        }
    };
    let base = Box::new(MathNode::mo(character(element, "chr", "∫")));
    let is_side = property(element, "limLoc") == Some("subSup");
    Ok(match (limit("sub", "subHide")?, limit("sup", "supHide")?) {
        (None, None) => *base,
        (Some(subscript), None) if is_side => MathNode::Msub { base, subscript },
        (None, Some(superscript)) if is_side => MathNode::Msup { base, superscript },
        (Some(subscript), Some(superscript)) if is_side => MathNode::Msubsup {
            base,
            subscript,
            superscript,
        },
        (Some(under), None) => MathNode::Munder { base, under },
        (None, Some(over)) => MathNode::Mover { base, over },
        (Some(under), Some(over)) => MathNode::Munderover { base, under, over },
    })
}

fn delimited(element: &Element<'_>) -> Result<MathNode, SourceError> {
    let separator = character(element, "sepChr", "|");
    let mut nodes = vec![MathNode::mo(character(element, "begChr", "("))];
    for (index, line) in lines(element)?.into_iter().enumerate() {
        if index > 0 {
            nodes.push(MathNode::mo(separator));
        }
        nodes.push(MathNode::Mrow(line));
    }
    nodes.push(MathNode::mo(character(element, "endChr", ")")));
    Ok(MathNode::Mrow(nodes))
}

fn boxed(element: &Element<'_>) -> Result<MathNode, SourceError> {
    const SIDES: [(&str, &str); 4] = [
        ("hideTop", "top"),
        ("hideBot", "bottom"),
        ("hideLeft", "left"),
        ("hideRight", "right"),
    ];
    const STRIKES: [(&str, &str); 4] = [
        ("strikeBLTR", "updiagonalstrike"),
        ("strikeTLBR", "downdiagonalstrike"),
        ("strikeH", "horizontalstrike"),
        ("strikeV", "verticalstrike"),
    ];
    let sides = SIDES.iter().filter(|(hide, _)| !is_on(element, hide));
    let mut names: Vec<&str> = sides.map(|(_, name)| *name).collect();
    if names.len() == SIDES.len() {
        names = vec!["box"];
    }
    let strikes = STRIKES.iter().filter(|(strike, _)| is_on(element, strike));
    names.extend(strikes.map(|(_, name)| *name));
    let body = vec![*argument(element, "e")?];
    Ok(if names.is_empty() {
        MathNode::Mrow(body)
    } else {
        MathNode::Menclose {
            notation: names.join(" "),
            body,
        }
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RunStyle {
    Text,
    Math {
        alphabet: Option<Alphabet>,
        joins_letters: bool,
    },
}

/// Word can split a name or a number into several runs.
struct Run {
    style: RunStyle,
    text: String,
    is_function: bool,
}

impl Run {
    fn read(element: &Element<'_>) -> Result<Self, SourceError> {
        let mut text = String::new();
        push_text(&mut text, element)?;
        if is_on(element, "nor") {
            return Ok(Self {
                style: RunStyle::Text,
                text,
                is_function: false,
            });
        }
        let style = property(element, "sty").unwrap_or("i");
        let is_bold = matches!(style, "b" | "bi");
        let alphabet = match property(element, "scr") {
            Some("script") => Some(Alphabet::Script),
            Some("fraktur") => Some(Alphabet::Fraktur),
            Some("double-struck") => Some(Alphabet::DoubleStruck),
            Some("sans-serif") => Some(Alphabet::SansSerif),
            Some("monospace") => Some(Alphabet::Monospace),
            _ => None,
        };
        let alphabet = match alphabet {
            Some(alphabet) if is_bold => Some(alphabet.bold()),
            None if style == "b" => Some(Alphabet::Bold),
            None if style == "bi" => Some(Alphabet::BoldItalic),
            alphabet => alphabet,
        };
        let joins_letters = matches!(style, "p" | "b");
        Ok(Self {
            style: RunStyle::Math {
                alphabet,
                joins_letters,
            },
            is_function: single_char(&text).is_none() && symbols::function_named(&text).is_some(),
            text,
        })
    }

    fn is_joined_by(&self, next: &Self) -> bool {
        self.style == next.style && !self.is_function && !next.is_function
    }

    fn push_nodes(self, nodes: &mut Vec<MathNode>) {
        let RunStyle::Math {
            alphabet,
            joins_letters,
        } = self.style
        else {
            nodes.push(MathNode::Mtext(self.text));
            return;
        };
        let styled = |part: &str| -> String {
            let style = |ch| alphabet.map_or(ch, |alphabet| alphabet.apply(ch));
            part.chars().map(style).collect()
        };
        let mut rest = self.text.as_str();
        while let Some(ch) = rest.chars().next() {
            let end = if ch.is_ascii_digit() {
                number_length(rest)
            } else if joins_letters && is_name_letter(ch) {
                rest.find(|ch| !is_name_letter(ch)).unwrap_or(rest.len())
            } else {
                ch.len_utf8()
            };
            let (part, tail) = rest.split_at_checked(end).unwrap_or((rest, ""));
            nodes.push(if ch.is_ascii_digit() {
                MathNode::Mn(styled(part))
            } else if ch.is_alphabetic() {
                MathNode::Mi {
                    upright: joins_letters && alphabet.is_none() && single_char(part).is_some(),
                    text: styled(part),
                }
            } else if ch.is_whitespace() {
                MathNode::Mspace {
                    width: "0.25em".to_owned(),
                }
            } else {
                MathNode::mo(ch)
            });
            rest = tail;
        }
    }
}

fn push_text(text: &mut String, element: &Element<'_>) -> Result<(), SourceError> {
    for child in element.elements() {
        match child.name {
            "t" => text.push_str(&child.text()),
            "br" | "tab" | "cr" => text.push(' '),
            "ins" | "moveTo" => push_text(text, child)?,
            "noBreakHyphen" => text.push('-'),
            "rPr"
            | "del"
            | "moveFrom"
            | "softHyphen"
            | "lastRenderedPageBreak"
            | "commentReference"
            | "annotationRef" => {}
            name => return fail(child.offset, Problem::UnsupportedElement(name.to_owned())),
        }
    }
    Ok(())
}

fn is_name_letter(ch: char) -> bool {
    ch.is_alphabetic() && !matches!(ch, 'Α'..='ω')
}

fn number_length(text: &str) -> usize {
    let digits = |text: &str| {
        text.bytes()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let whole = digits(text);
    let fraction = text
        .get(whole..)
        .and_then(|rest| rest.strip_prefix('.'))
        .map_or(0, digits);
    if fraction == 0 {
        whole
    } else {
        whole + 1 + fraction
    }
}
