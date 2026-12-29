//! Writes pictures.

use super::package::PartWriter;
use super::story::{Emitter, media_name};
use crate::model::{
    Anchor, AnchorBase, AnchorPlace, AnchorPosition, Inline, Picture, Placement, Wrap,
};
use crate::xml_write::{Attr, XmlWriter};

const PICTURE: &str = "http://schemas.openxmlformats.org/drawingml/2006/picture";

impl<'a> Emitter<'a> {
    /// Writes a picture. When the scene does not have the image, its description
    /// takes its place.
    pub(super) fn picture(&mut self, part: &mut PartWriter, picture: &'a Picture) {
        let index = picture.media.0 as usize;
        let Some(media) = self
            .scene
            .media
            .get(index)
            .filter(|media| crate::ImageFormat::detect(&media.bytes) == Some(media.format))
        else {
            if let Inline::Run(run) = Inline::text(&picture.description) {
                super::story::write_run(&mut part.xml, &run, None);
            }
            return;
        };
        if let Err(pos) = self.media.binary_search_by_key(&index, |(at, _)| *at) {
            self.media.insert(pos, (index, media));
        }
        let target = media_name(index, media.format.extension());
        let image = part.relationships.add("image", &target, false);
        self.pictures += 1;
        let id = self.pictures;
        let xml = &mut part.xml;
        xml.start("w:r", &[]);
        xml.start("w:drawing", &[]);
        match &picture.placement {
            Placement::Inline => {
                xml.start(
                    "wp:inline",
                    &[
                        ("distT", Attr::Uint(0)),
                        ("distB", Attr::Uint(0)),
                        ("distL", Attr::Uint(0)),
                        ("distR", Attr::Uint(0)),
                    ],
                );
                extent(xml, "wp:extent", picture);
            }
            Placement::Anchor(anchor) => anchor_start(xml, anchor, picture),
        }
        let name = format!("Picture {id}");
        let description = &picture.description;
        xml.empty(
            "wp:docPr",
            &[
                ("id", Attr::Uint(u64::from(id))),
                ("name", Attr::Str(&name)),
                ("descr", Attr::Str(description)),
            ],
        );
        xml.start("wp:cNvGraphicFramePr", &[]);
        xml.empty("a:graphicFrameLocks", &[("noChangeAspect", Attr::Uint(1))]);
        xml.end();
        xml.start("a:graphic", &[]);
        xml.start("a:graphicData", &[("uri", Attr::Str(PICTURE))]);
        xml.start("pic:pic", &[]);
        xml.start("pic:nvPicPr", &[]);
        xml.empty(
            "pic:cNvPr",
            &[
                ("id", Attr::Uint(u64::from(id))),
                ("name", Attr::Str(&name)),
                ("descr", Attr::Str(description)),
            ],
        );
        xml.empty("pic:cNvPicPr", &[]);
        xml.end();
        xml.start("pic:blipFill", &[]);
        xml.empty("a:blip", &[("r:embed", Attr::Str(&image))]);
        xml.start("a:stretch", &[]);
        xml.empty("a:fillRect", &[]);
        xml.end();
        xml.end();
        xml.start("pic:spPr", &[]);
        xml.start("a:xfrm", &[]);
        xml.empty("a:off", &[("x", Attr::Uint(0)), ("y", Attr::Uint(0))]);
        extent(xml, "a:ext", picture);
        xml.end();
        xml.start("a:prstGeom", &[("prst", Attr::Str("rect"))]);
        xml.empty("a:avLst", &[]);
        xml.end();
        for _ in 0..7 {
            xml.end();
        }
    }
}

fn extent(xml: &mut XmlWriter, name: &'static str, picture: &Picture) {
    let [width, height] = [picture.width, picture.height].map(|side| u64::from(side.get().max(1)));
    xml.empty(
        name,
        &[("cx", Attr::Uint(width)), ("cy", Attr::Uint(height))],
    );
}

fn anchor_start(xml: &mut XmlWriter, anchor: &Anchor, picture: &Picture) {
    let [above, below, left, right] = anchor.distance;
    xml.start(
        "wp:anchor",
        &[
            ("distT", Attr::Uint(u64::from(above.get()))),
            ("distB", Attr::Uint(u64::from(below.get()))),
            ("distL", Attr::Uint(u64::from(left.get()))),
            ("distR", Attr::Uint(u64::from(right.get()))),
            ("simplePos", Attr::Uint(0)),
            ("relativeHeight", Attr::Uint(u64::from(anchor.order))),
            ("behindDoc", Attr::Uint(u64::from(anchor.behind_text))),
            ("locked", Attr::Uint(0)),
            ("layoutInCell", Attr::Uint(1)),
            ("allowOverlap", Attr::Uint(1)),
        ],
    );
    xml.empty(
        "wp:simplePos",
        &[("x", Attr::Uint(0)), ("y", Attr::Uint(0))],
    );
    position(
        xml,
        "wp:positionH",
        anchor.horizontal,
        ["column", "left", "right"],
    );
    position(
        xml,
        "wp:positionV",
        anchor.vertical,
        ["paragraph", "top", "bottom"],
    );
    extent(xml, "wp:extent", picture);
    match anchor.wrap {
        Wrap::Square => xml.empty("wp:wrapSquare", &[("wrapText", Attr::Str("bothSides"))]),
        Wrap::TopAndBottom => xml.empty("wp:wrapTopAndBottom", &[]),
        Wrap::None => xml.empty("wp:wrapNone", &[]),
    }
}

/// `names` has the names of the text base, the start and the end on this axis.
fn position(
    xml: &mut XmlWriter,
    element: &'static str,
    position: AnchorPosition,
    names: [&'static str; 3],
) {
    let [text, start, end] = names;
    let from = match position.from {
        AnchorBase::Text => text,
        AnchorBase::Page => "page",
        AnchorBase::Margin => "margin",
    };
    xml.start(element, &[("relativeFrom", Attr::Str(from))]);
    let align = match position.place {
        AnchorPlace::Offset(offset) => {
            xml.start("wp:posOffset", &[]);
            xml.text(&offset.to_string());
            xml.end();
            xml.end();
            return;
        }
        AnchorPlace::Start => start,
        AnchorPlace::Center => "center",
        AnchorPlace::End => end,
    };
    xml.start("wp:align", &[]);
    xml.text(align);
    xml.end();
    xml.end();
}
