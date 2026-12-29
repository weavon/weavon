//! The styles of a document that has no reference document.

use std::collections::BTreeMap;

use super::props::{
    Align, Baseline, Border, LineSpacing, Outline, ParaProps, RunProps, Space, TabKind, TabLeader,
    TabStop, Underline,
};
use super::style::{
    Defaults, FontFace, PartLook, Role, Style, StyleId, StyleKind, StyleSheet, TablePart,
    TableStyle,
};
use super::table::{Insets, TableBorders, TableProps};
use crate::units::{Color, EighthPoints, HalfPoints, HeadingLevel, Rgb, SignedTwips, Twips};

/// The fonts of a document that has no reference document.
///
/// Each plan has a font of Office and the open font of Compatifont with equal
/// widths. The font table names one as the alternative of the other, so Word
/// shows the same lines with either of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FontPlan {
    /// The font of the headings.
    pub heading: FontFace,
    /// The font of the text.
    pub body: FontFace,
    /// The font of the code.
    pub code: FontFace,
    /// The size of the text.
    pub size: HalfPoints,
}

/// The Compatifont family of each font of Office that a plan uses.
const COMPATIFONT: [(&str, &str); 7] = [
    ("Aptos", "Intos CF"),
    ("Aptos Display", "Intos Display CF"),
    ("Arial", "Arimo CF"),
    ("Calibri", "Celeborn CF"),
    ("Cambria", "Caladea CF"),
    ("Courier New", "Curunír CF"),
    ("Times New Roman", "Tinos CF"),
];

/// A font, with the open font that has its widths as the alternative.
pub(crate) fn font_face(name: &str) -> FontFace {
    let pair = COMPATIFONT.iter().find(|(office, _)| *office == name);
    FontFace {
        name: name.to_owned(),
        alternative: pair.map(|(_, open)| (*open).to_owned()),
    }
}

impl FontPlan {
    fn of(heading: &str, body: &str, points: u16) -> Self {
        Self {
            heading: font_face(heading),
            body: font_face(body),
            code: font_face("Courier New"),
            size: HalfPoints::new(points * 2),
        }
    }

    /// Aptos, the font of Word since 2023.
    pub fn aptos() -> Self {
        Self::of("Aptos Display", "Aptos", 12)
    }

    /// Calibri, the font of Word from 2007 to 2023.
    pub fn calibri() -> Self {
        Self::of("Calibri", "Calibri", 11)
    }

    /// Cambria headings with Calibri text, as in Word 2007 and 2010.
    pub fn cambria() -> Self {
        Self::of("Cambria", "Calibri", 11)
    }

    /// Times New Roman, for courts and journals that ask for it.
    pub fn times() -> Self {
        Self::of("Times New Roman", "Times New Roman", 12)
    }

    /// Arial.
    pub fn arial() -> Self {
        Self::of("Arial", "Arial", 11)
    }

    /// The same plan with the Compatifont families as the main fonts and the
    /// fonts of Office as the alternatives.
    #[must_use]
    pub fn compatifont(self) -> Self {
        let swap = |face: FontFace| match face.alternative {
            Some(open) => FontFace {
                name: open,
                alternative: Some(face.name),
            },
            None => face,
        };
        Self {
            heading: swap(self.heading),
            body: swap(self.body),
            code: swap(self.code),
            size: self.size,
        }
    }

    pub(crate) fn faces(&self) -> Vec<FontFace> {
        let mut faces = vec![self.body.clone(), self.heading.clone(), self.code.clone()];
        faces.sort();
        faces.dedup();
        faces
    }
}

impl Default for FontPlan {
    fn default() -> Self {
        Self::aptos()
    }
}

/// The names that a style for a role has in Word files. The first one that a file
/// has is the one to use.
pub(crate) fn role_names(role: Role) -> &'static [&'static str] {
    const HEADINGS: [&str; 9] = [
        "heading 1",
        "heading 2",
        "heading 3",
        "heading 4",
        "heading 5",
        "heading 6",
        "heading 7",
        "heading 8",
        "heading 9",
    ];
    match role {
        Role::Heading(level) => {
            let at = usize::from(level.get()) - 1;
            HEADINGS.get(at..=at).unwrap_or_default()
        }
        Role::Body => &["Body Text"],
        Role::Title => &["Title"],
        Role::Subtitle => &["Subtitle"],
        Role::Author => &["Author"],
        Role::Date => &["Date"],
        Role::Abstract => &["Abstract"],
        Role::Quote => &["Quote", "Block Text", "Intense Quote"],
        Role::Code => &["Source Code", "HTML Preformatted", "Plain Text", "Code"],
        Role::Caption => &["caption"],
        Role::ListItem => &["List Paragraph", "List Bullet", "List Number"],
        Role::TableText => &["Table Text", "Table Contents"],
        Role::Note => &["footnote text", "endnote text"],
        Role::Comment => &["annotation text"],
        Role::Header => &["header"],
        Role::Footer => &["footer"],
    }
}

/// Whether Word has a style with this name of its own.
pub(crate) fn is_built_in(name: &str) -> bool {
    const CUSTOM: [&str; 9] = [
        "Author",
        "Abstract",
        "Source Code",
        "Code",
        "Table Text",
        "Table Contents",
        "Table Heading",
        "Verbatim Char",
        "Table",
    ];
    !CUSTOM.contains(&name)
}

const HEADING_COLOR: Color = Color::Rgb(Rgb(0x0F, 0x47, 0x61));
const LINK_COLOR: Color = Color::Rgb(Rgb(0x05, 0x63, 0xC1));
const GRAY: Color = Color::Rgb(Rgb(0x59, 0x59, 0x59));

/// The space above, the space below and the font size of each heading level. A
/// size of 0 is the size of the text.
const HEADINGS: [(u32, u32, u16); 9] = [
    (360, 80, 40),
    (160, 80, 32),
    (160, 80, 28),
    (80, 40, 0),
    (80, 40, 0),
    (40, 0, 0),
    (40, 0, 0),
    (0, 0, 0),
    (0, 0, 0),
];

fn spaced(before: u32, after: u32) -> ParaProps {
    ParaProps {
        space_before: Some(Space::Twips(Twips::new(before))),
        space_after: Some(Space::Twips(Twips::new(after))),
        ..ParaProps::default()
    }
}

fn single() -> ParaProps {
    ParaProps {
        line: Some(LineSpacing::SINGLE),
        ..spaced(0, 0)
    }
}

fn colored(color: Color) -> RunProps {
    RunProps {
        color: Some(color),
        ..RunProps::default()
    }
}

fn sized(size: u16) -> RunProps {
    RunProps::default().with_size(HalfPoints::new(size))
}

fn raised() -> RunProps {
    RunProps {
        baseline: Some(Baseline::Superscript),
        ..RunProps::default()
    }
}

/// Collects the styles, each based on the default style of its kind.
struct Sheet {
    styles: Vec<Style>,
    roles: BTreeMap<Role, StyleId>,
}

impl Sheet {
    fn paragraph(&mut self, role: Role, id: &str, name: &str, para: ParaProps, run: RunProps) {
        let mut style = Style::new(id, name, StyleKind::PARAGRAPH);
        style.based_on = Some(StyleId::new("Normal"));
        style.quick = true;
        style.custom = !is_built_in(name);
        style.para = para;
        style.run = run;
        if matches!(role, Role::Heading(_) | Role::Title | Role::Subtitle) {
            style.next = Some(StyleId::new("Normal"));
        }
        self.roles.insert(role, style.id.clone());
        self.styles.push(style);
    }

    fn character(&mut self, id: &str, name: &str, run: RunProps) {
        let mut style = Style::new(id, name, StyleKind::Character);
        style.based_on = Some(StyleId::new("DefaultParagraphFont"));
        style.custom = !is_built_in(name);
        style.run = run;
        self.styles.push(style);
    }

    fn table(&mut self, id: &str, name: &str, table: TableStyle) {
        let mut style = Style::new(id, name, StyleKind::Table(Box::new(table)));
        style.based_on = Some(StyleId::new("TableNormal"));
        style.custom = !is_built_in(name);
        self.styles.push(style);
    }
}

impl StyleSheet {
    /// The usual styles of Word in the fonts of `plan`.
    pub fn new(plan: &FontPlan) -> Self {
        let mut normal = Style::new("Normal", "Normal", StyleKind::PARAGRAPH);
        normal.default = true;
        normal.quick = true;
        let mut font = Style::new(
            "DefaultParagraphFont",
            "Default Paragraph Font",
            StyleKind::Character,
        );
        font.default = true;
        let side = Twips::new(108);
        let plain = TableStyle {
            table: TableProps {
                cell_margins: Some(Insets {
                    left: side,
                    right: side,
                    ..Insets::default()
                }),
                ..TableProps::default()
            },
            ..TableStyle::default()
        };
        let mut table = Style::new(
            "TableNormal",
            "Normal Table",
            StyleKind::Table(Box::new(plain)),
        );
        table.default = true;
        let mut sheet = Sheet {
            styles: vec![normal, font, table],
            roles: BTreeMap::from([(Role::Body, StyleId::new("Normal"))]),
        };
        sheet.headings(plan);
        sheet.text(plan);
        sheet.characters(plan);
        sheet.tables();
        Self {
            defaults: Defaults {
                para: ParaProps {
                    line: Some(LineSpacing::Multiple(Twips::new(259))),
                    space_after: Some(Space::Twips(Twips::new(160))),
                    ..ParaProps::default()
                },
                run: RunProps {
                    language: Some("en-US".to_owned()),
                    ..RunProps::default()
                        .with_font(&plan.body.name)
                        .with_size(plan.size)
                },
            },
            styles: sheet.styles,
            roles: sheet.roles,
            table: Some(StyleId::new("Table")),
        }
    }
}

impl Sheet {
    fn headings(&mut self, plan: &FontPlan) {
        for (level, (before, after, size)) in HeadingLevel::all().zip(HEADINGS) {
            let para = ParaProps {
                keep_next: Some(true),
                keep_lines: Some(true),
                outline: Some(Outline::Heading(level)),
                ..spaced(before, after)
            };
            let mut run = colored(HEADING_COLOR).with_font(&plan.heading.name);
            if size > 0 {
                run = run.with_size(HalfPoints::new(size));
            } else {
                run.bold = Some(level.get().is_multiple_of(2));
                run.italic = Some(level.get() > 5);
            }
            let id = format!("Heading{level}");
            let name = format!("heading {level}");
            self.paragraph(Role::Heading(level), &id, &name, para, run);
        }
        let title = ParaProps {
            keep_next: Some(true),
            align: Some(Align::Center),
            contextual_spacing: Some(true),
            line: Some(LineSpacing::SINGLE),
            ..spaced(0, 80)
        };
        let run = RunProps::default()
            .with_font(&plan.heading.name)
            .with_size(HalfPoints::new(56));
        self.paragraph(Role::Title, "Title", "Title", title, run);
        let centered = |after| ParaProps {
            align: Some(Align::Center),
            ..spaced(0, after)
        };
        let run = colored(GRAY).with_size(HalfPoints::new(28));
        self.paragraph(Role::Subtitle, "Subtitle", "Subtitle", centered(160), run);
        let none = RunProps::default();
        self.paragraph(Role::Author, "Author", "Author", centered(80), none.clone());
        self.paragraph(Role::Date, "Date", "Date", centered(240), none);
    }

    fn text(&mut self, plan: &FontPlan) {
        let indented = |para: ParaProps| ParaProps {
            indent_start: Some(SignedTwips::new(720)),
            indent_end: Some(SignedTwips::new(720)),
            ..para
        };
        let none = RunProps::default;
        let quote = indented(ParaProps::default());
        self.paragraph(
            Role::Abstract,
            "Abstract",
            "Abstract",
            quote.clone(),
            sized(20),
        );
        self.paragraph(Role::Quote, "Quote", "Quote", quote, none());
        let code = ParaProps {
            line: Some(LineSpacing::SINGLE),
            widow_control: Some(false),
            ..ParaProps::default()
        };
        let mono = sized(20).with_font(&plan.code.name);
        self.paragraph(Role::Code, "SourceCode", "Source Code", code, mono);
        let caption = ParaProps {
            line: Some(LineSpacing::SINGLE),
            ..spaced(0, 200)
        };
        let run = RunProps {
            italic: Some(true),
            ..sized(18)
        };
        self.paragraph(Role::Caption, "Caption", "caption", caption, run);
        let item = ParaProps {
            contextual_spacing: Some(true),
            ..ParaProps::default()
        };
        self.paragraph(
            Role::ListItem,
            "ListParagraph",
            "List Paragraph",
            item,
            none(),
        );
        self.paragraph(Role::TableText, "TableText", "Table Text", single(), none());
        self.paragraph(
            Role::Note,
            "FootnoteText",
            "footnote text",
            single(),
            sized(20),
        );
        self.paragraph(
            Role::Comment,
            "CommentText",
            "annotation text",
            single(),
            sized(20),
        );
        let stop = |position, kind| TabStop {
            position: SignedTwips::new(position),
            kind,
            leader: TabLeader::None,
        };
        let edge = ParaProps {
            tabs: Some(vec![stop(4680, TabKind::Center), stop(9360, TabKind::End)]),
            ..single()
        };
        self.paragraph(Role::Header, "Header", "header", edge.clone(), none());
        self.paragraph(Role::Footer, "Footer", "footer", edge, none());
    }

    fn characters(&mut self, plan: &FontPlan) {
        let mono = RunProps::default().with_font(&plan.code.name);
        self.character("VerbatimChar", "Verbatim Char", mono);
        let link = RunProps {
            underline: Some(Underline::SINGLE),
            ..colored(LINK_COLOR)
        };
        self.character("Hyperlink", "Hyperlink", link);
        self.character("FootnoteReference", "footnote reference", raised());
        self.character("EndnoteReference", "endnote reference", raised());
        self.character("CommentReference", "annotation reference", sized(16));
    }

    fn tables(&mut self) {
        let line = Border::single(EighthPoints::new(4), Color::Auto);
        let grid = TableStyle {
            table: TableProps {
                borders: TableBorders::all(line),
                ..TableProps::default()
            },
            ..TableStyle::default()
        };
        self.table("TableGrid", "Table Grid", grid);
        let mut header = PartLook::default();
        header.run.bold = Some(true);
        header.cell.borders.bottom = Some(line);
        let ruled = TableStyle {
            table: TableProps {
                borders: TableBorders {
                    top: Some(line),
                    bottom: Some(line),
                    ..TableBorders::default()
                },
                ..TableProps::default()
            },
            parts: BTreeMap::from([(TablePart::FirstRow, header)]),
            ..TableStyle::default()
        };
        self.table("Table", "Table", ruled);
    }
}
