use weavon_ast::slicing::SliceExt as _;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum Tag {
    Article,
    Aside,
    Blockquote,
    Div,
    Dl,
    Form,
    H1,
    H2,
    H3,
    H4,
    H5,
    H6,
    Header,
    Hr,
    Main,
    Nav,
    Ol,
    P,
    Pre,
    Section,
    Table,
    Ul,
    EndsParagraph,
    Body,
    Caption,
    Col,
    Colgroup,
    Dd,
    Dt,
    Figcaption,
    Figure,
    Head,
    Html,
    Li,
    Meta,
    Script,
    Style,
    Tbody,
    Td,
    Textarea,
    Tfoot,
    Th,
    Thead,
    Tr,
    Doctype,
    XmlDeclaration,
    OtherBlock,
    Title,
    DocBook,
    Del,
    Iframe,
    Ins,
    Map,
    Object,
    Svg,
    Declaration,
    OtherEither,
    A,
    Abbr,
    Annotation,
    B,
    Base,
    Bdo,
    Br,
    Code,
    Dfn,
    Em,
    I,
    Img,
    Input,
    Kbd,
    Label,
    Mark,
    Math,
    Option,
    Optgroup,
    Q,
    Rb,
    Rt,
    S,
    Samp,
    Select,
    Small,
    Span,
    Strike,
    Strong,
    Sub,
    Sup,
    Tt,
    U,
    Var,
    Other,
}

impl Tag {
    #[inline]
    pub(crate) fn of(name: &str) -> Self {
        let bytes = name.as_bytes();
        if bytes.len() < 8 {
            let key = match bytes {
                [a] => (KEY_OF_EMPTY_NAME << 8) | (*a as u64),
                [a, b] => (KEY_OF_EMPTY_NAME << 16) | ((*a as u64) << 8) | (*b as u64),
                [a, b, c] => {
                    (KEY_OF_EMPTY_NAME << 24)
                        | ((*a as u64) << 16)
                        | ((*b as u64) << 8)
                        | (*c as u64)
                }
                [a, b, c, d] => {
                    (KEY_OF_EMPTY_NAME << 32) | u64::from(u32::from_be_bytes([*a, *b, *c, *d]))
                }
                [a, b, c, d, e] => {
                    (KEY_OF_EMPTY_NAME << 40)
                        | (u64::from(u32::from_be_bytes([*a, *b, *c, *d])) << 8)
                        | (*e as u64)
                }
                [a, b, c, d, e, f] => {
                    (KEY_OF_EMPTY_NAME << 48)
                        | (u64::from(u32::from_be_bytes([*a, *b, *c, *d])) << 16)
                        | u64::from(u16::from_be_bytes([*e, *f]))
                }
                [a, b, c, d, e, f, g] => {
                    (KEY_OF_EMPTY_NAME << 56)
                        | (u64::from(u32::from_be_bytes([*a, *b, *c, *d])) << 24)
                        | (u64::from(u16::from_be_bytes([*e, *f])) << 8)
                        | (*g as u64)
                }
                _ => KEY_OF_EMPTY_NAME,
            };
            let mut slot = short_slot(key);
            loop {
                match SHORT_NAMES.keys.copy_at(slot) {
                    0 => return Self::of_unknown(name),
                    known if known == key => return SHORT_NAMES.tags.copy_at(slot),
                    _ => slot = (slot + 1) % SHORT_SLOTS,
                }
            }
        }
        Self::of_long(name)
    }

    #[cold]
    #[inline(never)]
    fn of_long(name: &str) -> Self {
        weavon_ast::match_name! { name,
            "blockquote" => Self::Blockquote,
            "fieldset" => Self::EndsParagraph,
            "colgroup" => Self::Colgroup,
            "figcaption" => Self::Figcaption,
            "textarea" => Self::Textarea,
            "frameset" | "noframes" => Self::OtherBlock,
            "bibliolist" | "calloutlist" | "classsynopsis" | "cmdsynopsis" | "epigraph" | "equation" | "formalpara" | "funcsynopsis" | "glosslist" | "important" | "informalequation" | "informalexample" | "informalfigure" | "informaltable" | "itemizedlist" | "literallayout" | "mediaobject" | "orderedlist" | "procedure" | "programlisting" | "programlistingco" | "qandaset" | "screenco" | "screenshot" | "segmentedlist" | "simplelist" | "synopsis" | "variablelist" => Self::DocBook,
            "noscript" | "progress" => Self::OtherEither,
            "annotation" => Self::Annotation,
            "optgroup" => Self::Optgroup,
            "!DOCTYPE" => Self::Doctype,
            _ => Self::of_unknown(name),
        }
    }

    fn of_unknown(name: &str) -> Self {
        if name.starts_with(['?', '!']) {
            Self::Declaration
        } else {
            Self::Other
        }
    }

    pub(crate) fn is_one_name(self) -> bool {
        !matches!(
            self,
            Self::EndsParagraph
                | Self::OtherBlock
                | Self::DocBook
                | Self::Declaration
                | Self::OtherEither
                | Self::Other
        )
    }

    pub(crate) fn ends_paragraph(self) -> bool {
        matches!(
            self,
            Self::Article
                | Self::Aside
                | Self::Blockquote
                | Self::Div
                | Self::Dl
                | Self::Form
                | Self::H1
                | Self::H2
                | Self::H3
                | Self::H4
                | Self::H5
                | Self::H6
                | Self::Header
                | Self::Hr
                | Self::Main
                | Self::Nav
                | Self::Ol
                | Self::P
                | Self::Pre
                | Self::Section
                | Self::Table
                | Self::Ul
                | Self::EndsParagraph
        )
    }

    pub(crate) fn is_html_block(self) -> bool {
        self.ends_paragraph()
            || matches!(
                self,
                Self::Body
                    | Self::Caption
                    | Self::Col
                    | Self::Colgroup
                    | Self::Dd
                    | Self::Dt
                    | Self::Figcaption
                    | Self::Figure
                    | Self::Head
                    | Self::Html
                    | Self::Li
                    | Self::Meta
                    | Self::Script
                    | Self::Style
                    | Self::Tbody
                    | Self::Td
                    | Self::Textarea
                    | Self::Tfoot
                    | Self::Th
                    | Self::Thead
                    | Self::Tr
                    | Self::Doctype
                    | Self::XmlDeclaration
                    | Self::OtherBlock
            )
    }

    pub(crate) fn is_block(self) -> bool {
        self.is_html_block() || matches!(self, Self::Title | Self::DocBook)
    }

    pub(crate) fn is_either(self) -> bool {
        matches!(
            self,
            Self::Doctype
                | Self::XmlDeclaration
                | Self::Del
                | Self::Iframe
                | Self::Ins
                | Self::Map
                | Self::Object
                | Self::Svg
                | Self::Declaration
                | Self::OtherEither
        )
    }

    pub(crate) fn is_heading(self) -> bool {
        matches!(
            self,
            Self::H1 | Self::H2 | Self::H3 | Self::H4 | Self::H5 | Self::H6
        )
    }

    pub(crate) fn is_cell(self) -> bool {
        matches!(self, Self::Td | Self::Th)
    }
}

const SHORT_SLOTS: usize = 256;

struct ShortNames {
    keys: [u64; SHORT_SLOTS],
    tags: [Tag; SHORT_SLOTS],
}

const KEY_OF_EMPTY_NAME: u64 = 1;

const fn short_key(name: &[u8]) -> u64 {
    let mut key = KEY_OF_EMPTY_NAME;
    let mut index = 0;
    while index < name.len() {
        key = key << 8 | name[index] as u64;
        index += 1;
    }
    key
}

const fn short_slot(key: u64) -> usize {
    (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 56) as usize
}

static SHORT_NAMES: ShortNames = {
    let mut table = ShortNames {
        keys: [0; SHORT_SLOTS],
        tags: [Tag::Other; SHORT_SLOTS],
    };
    let mut group = 0;
    while group < SHORT_TAGS.len() {
        let (tag, names) = SHORT_TAGS[group];
        let mut index = 0;
        while index < names.len() {
            let key = short_key(names[index].as_bytes());
            let mut slot = short_slot(key);
            while table.keys[slot] != 0 {
                slot = (slot + 1) % SHORT_SLOTS;
            }
            table.keys[slot] = key;
            table.tags[slot] = tag;
            index += 1;
        }
        group += 1;
    }
    table
};

const SHORT_TAGS: &[(Tag, &[&str])] = &[
    (Tag::Article, &["article"]),
    (Tag::Aside, &["aside"]),
    (Tag::Div, &["div"]),
    (Tag::Dl, &["dl"]),
    (Tag::Form, &["form"]),
    (Tag::H1, &["h1"]),
    (Tag::H2, &["h2"]),
    (Tag::H3, &["h3"]),
    (Tag::H4, &["h4"]),
    (Tag::H5, &["h5"]),
    (Tag::H6, &["h6"]),
    (Tag::Header, &["header"]),
    (Tag::Hr, &["hr"]),
    (Tag::Main, &["main"]),
    (Tag::Nav, &["nav"]),
    (Tag::Ol, &["ol"]),
    (Tag::P, &["p"]),
    (Tag::Pre, &["pre"]),
    (Tag::Section, &["section"]),
    (Tag::Table, &["table"]),
    (Tag::Ul, &["ul"]),
    (Tag::EndsParagraph, &["address", "dir", "footer", "menu"]),
    (Tag::Body, &["body"]),
    (Tag::Caption, &["caption"]),
    (Tag::Col, &["col"]),
    (Tag::Dd, &["dd"]),
    (Tag::Dt, &["dt"]),
    (Tag::Figure, &["figure"]),
    (Tag::Head, &["head"]),
    (Tag::Html, &["html"]),
    (Tag::Li, &["li"]),
    (Tag::Meta, &["meta"]),
    (Tag::Script, &["script"]),
    (Tag::Style, &["style"]),
    (Tag::Tbody, &["tbody"]),
    (Tag::Td, &["td"]),
    (Tag::Tfoot, &["tfoot"]),
    (Tag::Th, &["th"]),
    (Tag::Thead, &["thead"]),
    (Tag::Tr, &["tr"]),
    (
        Tag::OtherBlock,
        &[
            "canvas", "center", "details", "hgroup", "isindex", "output", "summary",
        ],
    ),
    (Tag::XmlDeclaration, &["?xml"]),
    (Tag::Title, &["title"]),
    (
        Tag::DocBook,
        &[
            "case", "caution", "default", "example", "msgset", "note", "para", "screen", "sidebar",
            "simpara", "switch", "task", "tip", "warning",
        ],
    ),
    (Tag::Del, &["del"]),
    (Tag::Iframe, &["iframe"]),
    (Tag::Ins, &["ins"]),
    (Tag::Map, &["map"]),
    (Tag::Object, &["object"]),
    (Tag::Svg, &["svg"]),
    (
        Tag::OtherEither,
        &[
            "applet", "area", "audio", "button", "embed", "source", "track", "video",
        ],
    ),
    (Tag::A, &["a"]),
    (Tag::Abbr, &["abbr"]),
    (Tag::B, &["b"]),
    (Tag::Base, &["base"]),
    (Tag::Bdo, &["bdo"]),
    (Tag::Br, &["br"]),
    (Tag::Code, &["code"]),
    (Tag::Dfn, &["dfn"]),
    (Tag::Em, &["em"]),
    (Tag::I, &["i"]),
    (Tag::Img, &["img"]),
    (Tag::Input, &["input"]),
    (Tag::Kbd, &["kbd"]),
    (Tag::Label, &["label"]),
    (Tag::Mark, &["mark"]),
    (Tag::Math, &["math"]),
    (Tag::Option, &["option"]),
    (Tag::Q, &["q"]),
    (Tag::Rb, &["rb"]),
    (Tag::Rt, &["rt"]),
    (Tag::S, &["s"]),
    (Tag::Samp, &["samp"]),
    (Tag::Select, &["select"]),
    (Tag::Small, &["small"]),
    (Tag::Span, &["span"]),
    (Tag::Strike, &["strike"]),
    (Tag::Strong, &["strong"]),
    (Tag::Sub, &["sub"]),
    (Tag::Sup, &["sup"]),
    (Tag::Tt, &["tt"]),
    (Tag::U, &["u"]),
    (Tag::Var, &["var"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_gives_the_tag_of_its_whole_text() {
        for &(tag, names) in SHORT_TAGS {
            for name in names {
                assert_eq!(Tag::of(name), tag, "{name}");
                let longer = Tag::of(&format!("{name}\0"));
                assert!(matches!(longer, Tag::Other | Tag::Declaration), "{name}");
            }
        }
        for name in ["", "\0p", "P", "h7", "blockquotes", "custom-element"] {
            assert_eq!(Tag::of(name), Tag::Other, "{name}");
        }
        assert_eq!(Tag::of("?php"), Tag::Declaration);
        assert_eq!(Tag::of("!DOCTYPE"), Tag::Doctype);
    }

    #[test]
    fn the_groups_have_the_names_at_their_borders() {
        let tags =
            |names: &[&str]| -> Vec<Tag> { names.iter().map(|name| Tag::of(name)).collect() };
        for tag in tags(&["article", "blockquote", "h1", "ul", "fieldset", "footer"]) {
            assert!(tag.ends_paragraph() && tag.is_html_block() && tag.is_block());
        }
        for tag in tags(&["body", "li", "td", "tr", "!DOCTYPE", "?xml", "center"]) {
            assert!(!tag.ends_paragraph() && tag.is_html_block() && tag.is_block());
        }
        for tag in tags(&["title", "para", "itemizedlist"]) {
            assert!(!tag.is_html_block() && tag.is_block() && !tag.is_either());
        }
        for tag in tags(&["del", "iframe", "ins", "svg", "?php", "video", "noscript"]) {
            assert!(!tag.is_block() && tag.is_either());
        }
        for tag in tags(&["a", "span", "math", "var", "custom-element"]) {
            assert!(!tag.is_block() && !tag.is_either());
        }
    }
}
