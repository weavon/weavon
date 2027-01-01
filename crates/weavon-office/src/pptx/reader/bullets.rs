//! Finds the bullet that a paragraph of a shape inherits.

use weavon_archive::xml::XmlElement;

use super::{P, placeholder};
use crate::gather::Gather as _;
use crate::package::{A, PartXml};

/// The layout of a slide and the master of that layout.
pub(super) struct Design {
    pub layout: PartXml,
    pub master: Option<PartXml>,
}

/// The bullets of the paragraphs of one text body that have no own bullet.
#[derive(Clone, Default)]
pub(super) struct Bullets<'a> {
    /// Each paragraph without its own bullet is an item of a bullet list.
    pub all: bool,
    /// The list styles to search, from the nearest to the most general.
    pub styles: Vec<&'a XmlElement>,
}

impl<'a> Bullets<'a> {
    pub(super) fn all(all: bool) -> Self {
        Self {
            all,
            styles: Vec::new(),
        }
    }

    /// Collects the list styles of the shape, of its placeholder on the layout
    /// and on the master, and of the text styles of the master.
    #[cold]
    #[inline(never)]
    pub(super) fn inherited(
        shape: &XmlElement,
        body: &'a XmlElement,
        design: Option<&'a Design>,
    ) -> Self {
        let mut styles: Vec<&XmlElement> = body.child(A, "lstStyle").into_iter().gather();
        let place = placeholder(shape);
        let kind = place.map(|place| match place.attr_unqualified("type") {
            None | Some("obj") => "body",
            Some(kind) => kind,
        });
        if let Some(design) = design {
            if let Some(place) = place {
                let index = place.attr_unqualified("idx");
                let name = place.attr_unqualified("type");
                let find = |attribute, value| {
                    placeholders(&design.layout)
                        .find(|(place, _)| place.attr_unqualified(attribute) == value)
                };
                let found = index.and_then(|_| find("idx", index));
                let found = found.or_else(|| find("type", name));
                styles.extend(found.and_then(|(_, style)| style));
            }
            if let Some(master) = &design.master {
                let found = kind.and_then(|kind| {
                    placeholders(master)
                        .find(|(place, _)| place.attr_unqualified("type") == Some(kind))
                });
                styles.extend(found.and_then(|(_, style)| style));
                let text_style = match kind {
                    Some("body" | "subTitle") => "bodyStyle",
                    _ => "otherStyle",
                };
                let style = master.root.child(P, "txStyles");
                styles.extend(style.and_then(|style| style.child(P, text_style)));
            }
        }
        Self { all: false, styles }
    }
}

/// Returns each placeholder of a layout or master with the list style of its shape.
fn placeholders(part: &PartXml) -> impl Iterator<Item = (&XmlElement, Option<&XmlElement>)> {
    let tree = (part.root.child(P, "cSld")).and_then(|slide| slide.child(P, "spTree"));
    tree.into_iter()
        .flat_map(|tree| tree.children_ns(P, "sp"))
        .filter_map(|shape| {
            let style = (shape.child(P, "txBody")).and_then(|body| body.child(A, "lstStyle"));
            Some((placeholder(shape)?, style))
        })
}
