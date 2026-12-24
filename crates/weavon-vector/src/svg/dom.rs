//! The elements of an SVG document, which borrow their text from its tokens.

use weavon_tagsoup::{BorrowedAttr, BorrowedTokenKind, BorrowedTokens};

use crate::scene::Transform;
use crate::svg_path::parse_transform;
use crate::{SvgLimits, VecResult};

use super::limit_err;
use super::style::parse_view_box;

/// Declares an enum whose values have fixed names in lower case.
macro_rules! named {
    ($(#[$meta:meta])* enum $type:ident { $($variant:ident = $name:literal,)+ }) => {
        $(#[$meta])*
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(super) enum $type {
            $($variant,)+
        }

        impl $type {
            /// Compares ASCII letters without case.
            pub(super) fn from_name(name: &str) -> Option<Self> {
                weavon_ast::match_name! { name.to_ascii_lowercase().as_str(),
                    $($name => Some(Self::$variant),)+
                    _ => None,
                }
            }
        }
    };
}
pub(super) use named;

named! {
    /// The elements that change how the parser reads or draws a document.
    enum Tag {
        Svg = "svg",
        Use = "use",
        Rect = "rect",
        Circle = "circle",
        Ellipse = "ellipse",
        Line = "line",
        Polyline = "polyline",
        Polygon = "polygon",
        Path = "path",
        Text = "text",
        Image = "image",
        Defs = "defs",
        Style = "style",
        Title = "title",
        Desc = "desc",
        Metadata = "metadata",
        ClipPath = "clippath",
        LinearGradient = "lineargradient",
        RadialGradient = "radialgradient",
        Marker = "marker",
        Pattern = "pattern",
        Symbol = "symbol",
        Filter = "filter",
        Mask = "mask",
        ForeignObject = "foreignobject",
        Stop = "stop",
        Tspan = "tspan",
        A = "a",
        Blur = "fegaussianblur",
        Offset = "feoffset",
        ColorMatrix = "fecolormatrix",
        Flood = "feflood",
        Composite = "fecomposite",
        Blend = "feblend",
        Merge = "femerge",
        DropShadow = "fedropshadow",
    }
}

impl Tag {
    pub(super) fn is_shape(self) -> bool {
        matches!(
            self,
            Tag::Rect
                | Tag::Circle
                | Tag::Ellipse
                | Tag::Line
                | Tag::Polyline
                | Tag::Polygon
                | Tag::Path
        )
    }
}

pub(super) struct Node<'a> {
    /// The index of the element, which is its position in document order.
    pub(super) id: usize,
    pub(super) depth: usize,
    /// `None` for an element that the parser does not know.
    pub(super) tag: Option<Tag>,
    /// The local name as the document writes it.
    pub(super) name: &'a str,
    pub(super) attrs: &'a [BorrowedAttr<'a>],
    pub(super) children: Vec<Child<'a>>,
}

#[derive(Clone, Copy)]
pub(super) enum Child<'a> {
    Element(usize),
    Text(&'a str),
}

impl<'a> Node<'a> {
    pub(super) fn attr(&self, name: &str) -> Option<&'a str> {
        let mut attrs = self.attrs.iter().rev();
        let (_, value) = attrs.find(|(k, _)| k.eq_ignore_ascii_case(name))?;
        Some(value)
    }

    pub(super) fn href(&self) -> Option<&'a str> {
        self.attr("href").or_else(|| self.attr("xlink:href"))
    }

    /// Returns the `id` that `href` names in this document.
    pub(super) fn href_id(&self) -> Option<&'a str> {
        self.href()?.trim().strip_prefix('#')
    }

    pub(super) fn transform(&self, name: &str) -> Transform {
        self.attr(name).map(parse_transform).unwrap_or_default()
    }

    pub(super) fn view_box(&self) -> Option<[f64; 4]> {
        parse_view_box(self.attr("viewBox")?)
    }

    pub(super) fn is(&self, tag: Tag) -> bool {
        self.tag == Some(tag)
    }
}

fn local_tag_name(raw: &str) -> &str {
    raw.rsplit_once(':').map_or(raw, |(_, local)| local)
}

/// Returns the elements in document order, so the descendants of an element
/// are the elements after it with a larger depth.
pub(super) fn build_dom<'a>(
    tokens: &'a BorrowedTokens<'a>,
    limits: &SvgLimits,
) -> VecResult<Vec<Node<'a>>> {
    let mut nodes: Vec<Node<'a>> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for token in &tokens.tokens {
        let child = match &token.kind {
            // Skip XML processing instructions (`?xml`) and declarations (`!DOCTYPE`).
            BorrowedTokenKind::Open(name, _) | BorrowedTokenKind::Close(name)
                if name.starts_with(['?', '!']) =>
            {
                continue;
            }
            BorrowedTokenKind::Open(name, attrs) => {
                let id = nodes.len();
                if id >= limits.max_elements {
                    return Err(limit_err("max_elements"));
                }
                let depth = open.len() + 1;
                if depth > limits.max_depth {
                    return Err(limit_err("max_depth"));
                }
                let name = local_tag_name(name);
                nodes.push(Node {
                    id,
                    depth,
                    tag: Tag::from_name(name),
                    name,
                    attrs: tokens.attrs(*attrs),
                    children: Vec::new(),
                });
                Child::Element(id)
            }
            BorrowedTokenKind::Close(name) => {
                let name = local_tag_name(name);
                let closed = open.iter().rposition(|&id| {
                    nodes
                        .get(id)
                        .is_some_and(|n| n.name.eq_ignore_ascii_case(name))
                });
                if let Some(closed) = closed {
                    open.truncate(closed);
                }
                continue;
            }
            BorrowedTokenKind::Text(text) => Child::Text(text),
            BorrowedTokenKind::Comment(_) => continue,
        };
        if let Some(parent) = open.last().and_then(|&id| nodes.get_mut(id)) {
            parent.children.push(child);
        }
        if let Child::Element(id) = child {
            open.push(id);
        }
    }
    Ok(nodes)
}
