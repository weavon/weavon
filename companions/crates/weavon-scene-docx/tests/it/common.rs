//! A small XML parser that shares no code with the crate, and a sample document.

use std::collections::BTreeMap;

use weavon_scene_docx::units::{
    Color, EighthPoints, Emu, HalfPoints, HeadingLevel, ListLevel, Rgb, SignedTwips, Twips,
};
use weavon_scene_docx::*;

#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) struct Xml {
    pub(crate) name: String,
    pub(crate) attributes: BTreeMap<String, String>,
    pub(crate) children: Vec<Xml>,
    pub(crate) text: String,
}

impl Xml {
    /// Parses a document, and panics when it is not well formed.
    pub(crate) fn parse(bytes: &[u8]) -> Self {
        let text = std::str::from_utf8(bytes).expect("the part is UTF-8");
        for c in text.chars() {
            let ok = matches!(c, '\t' | '\n' | '\r' | ' '..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}')
                || c >= '\u{10000}';
            assert!(ok, "U+{:04X} is not a character of XML 1.0", u32::from(c));
        }
        let mut stack = vec![Self::default()];
        let mut rest = text;
        while !rest.is_empty() {
            let Some(tail) = rest.strip_prefix('<') else {
                let end = rest.find('<').unwrap_or(rest.len());
                let value = unescape(&rest[..end]);
                assert!(
                    stack.len() > 1 || value.trim().is_empty(),
                    "text outside of the root"
                );
                stack.last_mut().unwrap().text.push_str(&value);
                rest = &rest[end..];
                continue;
            };
            let end = tail.find('>').expect("a tag ends");
            let tag = &tail[..end];
            rest = &tail[end + 1..];
            if tag.starts_with('?') {
                assert!(tag.ends_with('?') && stack.len() == 1);
            } else if let Some(name) = tag.strip_prefix('/') {
                let node = stack.pop().unwrap();
                assert_eq!(node.name, name, "the end tag matches");
                stack
                    .last_mut()
                    .expect("the element has a parent")
                    .children
                    .push(node);
            } else {
                let (tag, is_empty) = tag
                    .strip_suffix('/')
                    .map_or((tag, false), |tag| (tag, true));
                let node = Self::start(tag);
                if is_empty {
                    stack.last_mut().unwrap().children.push(node);
                } else {
                    stack.push(node);
                }
            }
        }
        assert_eq!(stack.len(), 1, "each element has an end tag");
        let mut document = stack.pop().unwrap();
        assert_eq!(document.children.len(), 1, "the document has one root");
        let root = document.children.pop().unwrap();
        let mut names = vec!["xml".to_owned()];
        names.extend(
            root.attributes
                .keys()
                .filter_map(|key| Some(key.strip_prefix("xmlns:")?.to_owned())),
        );
        root.each(&mut |node| {
            let own = node.attributes.keys().filter_map(|key| key.split_once(':'));
            for (prefix, _) in own.chain(node.name.split_once(':')) {
                assert!(
                    prefix == "xmlns" || declared(node, &names, prefix),
                    "{prefix} has a namespace"
                );
            }
        });
        root
    }

    fn start(tag: &str) -> Self {
        let (name, mut rest) = tag.split_once(' ').unwrap_or((tag, ""));
        assert!(
            name.chars().all(|c| c.is_ascii_alphanumeric() || c == ':'),
            "name {name}"
        );
        let mut attributes = BTreeMap::new();
        while !rest.trim().is_empty() {
            let (key, tail) = rest
                .trim_start()
                .split_once("=\"")
                .expect("an attribute has a value");
            let (value, tail) = tail.split_once('"').expect("a value ends");
            assert!(!value.contains('<'), "a value has no tag");
            assert!(
                tail.is_empty() || tail.starts_with(' '),
                "space between attributes"
            );
            let old = attributes.insert(key.to_owned(), unescape(value));
            assert!(old.is_none(), "{key} is there two times");
            rest = tail;
        }
        Self {
            name: name.to_owned(),
            attributes,
            ..Self::default()
        }
    }

    pub(crate) fn each<'a>(&'a self, visit: &mut dyn FnMut(&'a Self)) {
        visit(self);
        for child in &self.children {
            child.each(visit);
        }
    }

    pub(crate) fn all(&self, name: &str) -> Vec<&Self> {
        let mut found = Vec::new();
        self.each(&mut |node| {
            if node.name == name {
                found.push(node);
            }
        });
        found
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        !self.all(name).is_empty()
    }

    pub(crate) fn child(&self, name: &str) -> Option<&Self> {
        self.children.iter().find(|node| node.name == name)
    }

    /// The child at a path of names, for example `w:pPr/w:jc`.
    pub(crate) fn at(&self, path: &str) -> &Self {
        path.split('/').fold(self, |node, name| {
            node.child(name)
                .unwrap_or_else(|| panic!("{} has no {name}: {node:?}", node.name))
        })
    }

    pub(crate) fn attribute(&self, name: &str) -> &str {
        self.attributes
            .get(name)
            .unwrap_or_else(|| panic!("{} has no {name}", self.name))
    }

    pub(crate) fn val(&self) -> &str {
        self.attribute("w:val")
    }

    /// The text of each `w:t`.
    pub(crate) fn words(&self) -> String {
        self.all("w:t")
            .iter()
            .map(|node| node.text.as_str())
            .collect()
    }

    pub(crate) fn names(&self) -> Vec<&str> {
        self.children
            .iter()
            .map(|node| node.name.as_str())
            .collect()
    }
}

fn declared(node: &Xml, names: &[String], prefix: &str) -> bool {
    names.iter().any(|name| name == prefix)
        || node.attributes.contains_key(&format!("xmlns:{prefix}"))
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some((before, tail)) = rest.split_once('&') {
        out.push_str(before);
        let (name, tail) = tail.split_once(';').expect("a reference ends");
        out.push(match name {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "apos" => '\'',
            _ => {
                let code = name.strip_prefix('#').unwrap();
                let value = match code.strip_prefix('x') {
                    Some(hex) => u32::from_str_radix(hex, 16).unwrap(),
                    None => code.parse().unwrap(),
                };
                char::from_u32(value).unwrap()
            }
        });
        rest = tail;
    }
    out + rest
}

pub(crate) fn package(scene: &SceneDoc) -> Package {
    let Route::Scene(job) = route(WriteMode::NativeScene, Some(scene), false) else {
        panic!("the native mode writes a scene");
    };
    job.write(&EmitOptions::default())
        .expect("the scene fits in a file")
}

/// Writes a scene and parses one part.
pub(crate) fn part(scene: &SceneDoc, name: &str) -> Xml {
    parsed(&package(scene), name)
}

pub(crate) fn parsed(package: &Package, name: &str) -> Xml {
    Xml::parse(
        package
            .part(name)
            .unwrap_or_else(|| panic!("the file has {name}")),
    )
}

pub(crate) fn document(scene: &SceneDoc) -> Xml {
    part(scene, "word/document.xml")
}

pub(crate) fn scene(blocks: Vec<Block>) -> SceneDoc {
    SceneDoc {
        sections: vec![Section {
            blocks,
            ..Section::default()
        }],
        ..SceneDoc::default()
    }
}

pub(crate) fn text(role: Role, text: &str) -> Block {
    Block::Paragraph(Paragraph::text(role, text))
}

pub(crate) fn body(content: &str) -> Block {
    text(Role::Body, content)
}

pub(crate) fn heading(level: u8, content: &str) -> Block {
    text(Role::Heading(HeadingLevel::new(level)), content)
}

pub(crate) fn paragraph(content: Vec<Inline>) -> Block {
    Block::Paragraph(Paragraph {
        content,
        ..Paragraph::default()
    })
}

pub(crate) fn item(list: ListIx, level: u8, content: &str) -> Block {
    Block::Paragraph(Paragraph {
        list: Some(ListRef {
            list,
            level: ListLevel::new(level),
        }),
        ..Paragraph::text(Role::ListItem, content)
    })
}

pub(crate) fn cell(content: &str) -> Cell {
    Cell::new(vec![text(Role::TableText, content)])
}

pub(crate) fn row(cells: Vec<Cell>) -> Row {
    Row {
        cells,
        ..Row::default()
    }
}

pub(crate) fn table(rows: Vec<Row>, columns: u16) -> Table {
    Table {
        grid: Grid::Equal(columns),
        rows,
        ..Table::default()
    }
}

pub(crate) const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89\0\0\0\rIDATx\x9cc\xf8\xcf\xc0\xf0\x1f\0\x05\0\x01\xff\x89\x99=\x1d\0\0\0\0IEND\xaeB`\x82";

/// A document that uses each feature of the model.
pub(crate) fn sample() -> SceneDoc {
    let mut scene = SceneDoc::default();
    let bullets = scene.add_list(ListDef::bullets());
    let numbers = scene.add_list(ListDef::numbered(NumberFormat::Decimal, "", "."));
    let image = scene.add_media(Media {
        format: ImageFormat::Png,
        bytes: PNG.to_vec(),
    });
    let picture = |placement| {
        Inline::Picture(Picture {
            media: image,
            width: Emu::new(914_400),
            height: Emu::new(457_200),
            description: "A \"small\" picture".to_owned(),
            placement,
        })
    };
    let props = RunProps {
        bold: Some(true),
        italic: Some(true),
        underline: Some(Underline::SINGLE),
        strike: Some(Strike::Double),
        color: Some(Color::Rgb(Rgb(0xC0, 0, 0))),
        highlight: Some(Highlight::Yellow),
        baseline: Some(Baseline::Subscript),
        letter_spacing: Some(SignedTwips::new(-10)),
        kerning: Some(HalfPoints::new(28)),
        language: Some("de-DE".to_owned()),
        ..RunProps::default()
            .with_font("Arial")
            .with_size(HalfPoints::new(21))
    };
    let formatted = Paragraph {
        props: ParaProps {
            keep_next: Some(true),
            keep_lines: Some(true),
            page_break_before: Some(false),
            widow_control: Some(false),
            borders: Some(ParaBorders {
                left: Some(Border::single(EighthPoints::new(24), Color::Auto)),
                ..ParaBorders::default()
            }),
            shading: Some(Color::Rgb(Rgb(0xEE, 0xEE, 0xEE))),
            tabs: Some(vec![TabStop {
                position: SignedTwips::new(2880),
                kind: TabKind::Decimal,
                leader: TabLeader::Dot,
            }]),
            right_to_left: Some(false),
            space_before: Some(Space::Lines(Twips::new(50))),
            space_after: Some(Space::Auto),
            line: Some(LineSpacing::Exact(Twips::new(300))),
            contextual_spacing: Some(true),
            indent_start: Some(SignedTwips::new(360)),
            indent_end: Some(SignedTwips::new(120)),
            indent_first: Some(SignedTwips::new(-180)),
            align: Some(Align::Justify),
            outline: Some(Outline::BodyText),
        },
        content: vec![
            Inline::formatted("Each\tproperty\nof a run", props),
            Inline::Break(BreakKind::Line),
            Inline::Field(Field {
                instruction: "PAGE".to_owned(),
                result: vec![Run {
                    text: "1".to_owned(),
                    ..Run::default()
                }],
            }),
        ],
        ..Paragraph::default()
    };
    let wide = Cell {
        columns: 2,
        rows: 2,
        props: CellProps {
            shading: Some(Color::Rgb(Rgb(0xDD, 0xEE, 0xFF))),
            vertical_align: Some(VerticalAlign::Center),
            margins: Some(Insets::default()),
            borders: TableBorders {
                bottom: Some(Border::None),
                ..TableBorders::default()
            },
        },
        blocks: vec![text(Role::TableText, "wide")],
    };
    let mut table = table(
        vec![
            Row {
                header: true,
                keep_whole: true,
                ..row(vec![cell("a"), cell("b"), cell("c")])
            },
            Row {
                height: RowHeight::AtLeast(Twips::new(400)),
                ..row(vec![wide, cell("d")])
            },
            row(vec![cell("e")]),
        ],
        3,
    );
    table.description = Some("Three columns".to_owned());
    table.props.align = Some(Align::Center);
    let link = |target, content| Inline::Link { target, content };
    scene.notes = vec![
        Note {
            kind: NoteKind::Footnote,
            blocks: vec![
                text(Role::Note, "A footnote."),
                text(Role::Note, "It goes on."),
            ],
        },
        Note {
            kind: NoteKind::Endnote,
            blocks: vec![text(Role::Note, "An endnote.")],
        },
    ];
    scene.comments = vec![Comment {
        author: "A. Reader".to_owned(),
        initials: Some("AR".to_owned()),
        date: Some("2026-12-25T10:00:00Z".to_owned()),
        blocks: vec![text(Role::Comment, "Is this right?")],
    }];
    let page = |text: &str| Some(vec![Block::Paragraph(Paragraph::text(Role::Header, text))]);
    let first = Section {
        blocks: vec![
            text(Role::Title, "Sample"),
            heading(1, "First"),
            paragraph(vec![
                Inline::text("See "),
                link(
                    LinkTarget::Url("https://example.org/?a=1&b=2".to_owned()),
                    vec![Inline::text("the page")],
                ),
                Inline::text(" and "),
                link(
                    LinkTarget::Bookmark("place".to_owned()),
                    vec![Inline::text("the place")],
                ),
                Inline::Note(0),
                Inline::Note(1),
                Inline::Commented {
                    comment: 0,
                    content: vec![Inline::text(" with a comment")],
                },
            ]),
            Block::Paragraph(formatted),
            item(bullets, 0, "one"),
            item(bullets, 1, "two"),
            item(numbers, 0, "three"),
        ],
        props: SectionProps {
            headers: HeaderSet {
                default: page("Header"),
                first: page("First header"),
                even: page("Even header"),
            },
            page_numbers: PageNumbers {
                start: Some(3),
                format: Some(NumberFormat::LowerRoman),
            },
            ..SectionProps::default()
        },
    };
    let last = Section {
        blocks: vec![
            Block::Table(table),
            paragraph(vec![
                Inline::Bookmark {
                    name: "place".to_owned(),
                    content: vec![picture(Placement::Inline)],
                },
                picture(Placement::Anchor(Box::default())),
            ]),
        ],
        props: SectionProps {
            page: PageSize::A4.turned(),
            columns: Columns {
                layout: ColumnLayout::Equal {
                    count: 2,
                    gap: Twips::new(360),
                },
                separator: true,
            },
            grid: Some(LineGrid {
                kind: GridKind::Lines,
                line_pitch: Twips::new(360),
                char_space: 0,
            }),
            ..SectionProps::default()
        },
    };
    scene.sections = vec![first, last];
    scene
}
