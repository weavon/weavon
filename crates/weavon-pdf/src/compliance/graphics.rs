use weavon_ast::join_text;

use super::xmp::metadata_defect;
use super::*;
use crate::messages::Message;
use crate::reader::parser::Stream;

mod jpx;
mod objects;

pub(super) use objects::image_file;

const BLEND_MODES: &str = "Normal Compatible Multiply Screen Overlay Darken Lighten ColorDodge \
    ColorBurn HardLight SoftLight Difference Exclusion Hue Saturation Color Luminosity";
const INTENTS: &str = "RelativeColorimetric AbsoluteColorimetric Perceptual Saturation";
/// The filters of an inline image, with their short names (ISO 32000-1, Table 94). PDF/A-2
/// does not permit LZW (ISO 19005-2, 6.1.10).
const INLINE_FILTERS: &str = "ASCIIHexDecode AHx ASCII85Decode A85 FlateDecode Fl \
    RunLengthDecode RL CCITTFaxDecode CCF DCTDecode DCT";
const PROCESS_COLORANTS: &str = "Cyan Magenta Yellow Black";

fn is_one_of(name: &str, names: &str) -> bool {
    names.split(' ').any(|known| known == name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Kind {
    Resources,
    State,
    XObject,
    Pattern,
    Font,
    Appearance,
}

struct Node {
    kind: Kind,
    object: Object,
    page: Option<usize>,
}

struct Walk<'w, 'd> {
    doc: &'w mut Document<'d>,
    page: Option<usize>,
    nodes: Vec<Node>,
    visited: HashSet<(Kind, u32)>,
    filters: usize,
    defects: Vec<String>,
}

pub(super) fn check_graphics(doc: &mut Document<'_>, _: &Dict, pages: &[Page]) -> Verdict {
    let mut walk = Walk {
        doc,
        page: None,
        nodes: Vec::new(),
        visited: HashSet::new(),
        filters: 0,
        defects: Vec::new(),
    };
    walk.catalog();
    walk.each_object();
    for (index, page) in pages.iter().enumerate() {
        walk.page = Some(index + 1);
        walk.page(page);
        while let Some(node) = walk.nodes.pop() {
            walk.page = node.page;
            walk.node(node);
        }
    }
    if walk.defects.is_empty() {
        let message = cold!("Each graphics state, image, form and object satisfies the rules.");
        return (true, message.to_owned());
    }
    let defects = shown(&walk.defects, "; ");
    let message = say!("PDF/A-2 does not permit the content: {}.", defects);
    (false, message)
}

impl Walk<'_, '_> {
    fn refuse(&mut self, defect: Message) {
        let defect = defect.text();
        self.add(match self.page {
            None => join_text!("the document ", defect),
            Some(page) => join_text!("page ", page, " ", defect),
        });
    }

    #[cold]
    #[inline(never)]
    fn add(&mut self, defect: String) {
        if !self.defects.contains(&defect) {
            list(&mut self.defects, defect);
        }
    }

    fn entry(&mut self, dict: &Dict, key: &str) -> Object {
        self.doc.lookup(dict, key).unwrap_or_else(|_| {
            self.refuse(note!("has an entry that cannot be read"));
            Object::Null
        })
    }

    fn forbid(&mut self, dict: &Dict, key: &str, defect: Message) {
        if !self.entry(dict, key).is_null() {
            self.refuse(defect);
        }
    }

    fn push(&mut self, kind: Kind, object: Option<&Object>) {
        let Some(object) = object else {
            return;
        };
        let is_new = object
            .ref_id()
            .is_none_or(|id| self.visited.insert((kind, id)));
        if is_new && self.doc.visit(1) {
            self.nodes.put(Node {
                kind,
                object: object.clone(),
                page: self.page,
            });
        }
    }

    fn push_values(&mut self, kind: Kind, dict: &Dict, key: &str) {
        if let Some(values) = self.entry(dict, key).as_dict() {
            for value in values.values() {
                self.push(kind, Some(value));
            }
        }
    }

    fn page(&mut self, page: &Page) {
        match page_content_bytes(self.doc, page) {
            Ok(content) => self.content(&content),
            Err(_) => self.refuse(note!("has content that cannot be read")),
        }
        self.forbid(&page.dict, "PresSteps", note!("has /PresSteps"));
        self.resources(&page.resources);
        let annots = self.entry(&page.dict, "Annots");
        for annot in annots.as_array().unwrap_or_default() {
            match self.doc.resolve(annot) {
                Ok(Object::Null) => {}
                Ok(Object::Dict(annot)) => self.push_values(Kind::Appearance, &annot, "AP"),
                // The check of the annotations refuses this object.
                _ => return,
            }
        }
    }

    fn node(&mut self, node: Node) {
        let Ok(object) = self.doc.resolve(&node.object) else {
            return self.refuse(note!("has an object that cannot be read"));
        };
        let Some(dict) = object.as_dict() else {
            return;
        };
        match node.kind {
            Kind::Resources => self.resources(dict),
            Kind::State => self.state(dict),
            Kind::XObject => self.x_object(&object, dict),
            Kind::Pattern => {
                self.push(Kind::State, dict.get("ExtGState"));
                self.stream_content(&object, dict);
            }
            Kind::Font => {
                self.push(Kind::Resources, dict.get("Resources"));
                self.type3_glyphs(dict);
            }
            Kind::Appearance if matches!(object, Object::Dict(_)) => {
                for state in dict.values() {
                    self.push(Kind::XObject, Some(state));
                }
            }
            Kind::Appearance => self.x_object(&object, dict),
        }
    }

    fn resources(&mut self, dict: &Dict) {
        for (kind, key) in [
            (Kind::State, "ExtGState"),
            (Kind::XObject, "XObject"),
            (Kind::Pattern, "Pattern"),
            (Kind::Font, "Font"),
        ] {
            self.push_values(kind, dict, key);
        }
    }

    fn state(&mut self, dict: &Dict) {
        self.forbid(dict, "TR", note!("has a graphics state with /TR"));
        let transfer = self.entry(dict, "TR2");
        if !transfer.is_null() && transfer.as_name() != Some("Default") {
            self.refuse(note!(
                "has a graphics state with a /TR2 that is not /Default"
            ));
        }
        self.forbid(dict, "HTP", note!("has a graphics state with /HTP"));
        let blend = self.entry(dict, "BM");
        let is_known = match blend.as_array() {
            Some(modes) => modes.iter().all(|mode| self.is_blend_mode(mode)),
            None => blend.is_null() || self.is_blend_mode(&blend),
        };
        if !is_known {
            self.refuse(note!(
                "has a graphics state with a /BM that PDF does not define"
            ));
        }
        self.intent(dict, "RI");
        match self.entry(dict, "HT") {
            Object::Null => {}
            Object::Name(name) if &*name == "Default" => {}
            halftone => match halftone.as_dict() {
                Some(halftone) => self.halftone(halftone, None),
                None => self.refuse(note!(
                    "has a graphics state with an /HT that is not /Default"
                )),
            },
        }
        if let Some(mask) = self.entry(dict, "SMask").as_dict() {
            self.push(Kind::XObject, mask.get("G"));
        }
    }

    fn is_blend_mode(&mut self, mode: &Object) -> bool {
        let mode = self.doc.resolve(mode).unwrap_or(Object::Null);
        mode.as_name()
            .is_some_and(|mode| is_one_of(mode, BLEND_MODES))
    }

    /// Checks a halftone, or the halftone of `colorant` in a halftone of type
    /// 5 (ISO 19005-2, 6.2.5).
    fn halftone(&mut self, dict: &Dict, colorant: Option<&str>) {
        self.forbid(
            dict,
            "HalftoneName",
            note!("has a halftone with /HalftoneName"),
        );
        let has_transfer = !self.entry(dict, "TransferFunction").is_null();
        let needs_transfer = match colorant {
            Some("Default") => has_transfer,
            Some(colorant) => !is_one_of(colorant, PROCESS_COLORANTS),
            None => false,
        };
        if has_transfer != needs_transfer {
            self.refuse(note!(
                "has a halftone with a /TransferFunction that is not permitted or missing"
            ));
        }
        match (self.entry(dict, "HalftoneType").as_f64(), colorant) {
            (Some(1.0), _) => {}
            (Some(5.0), None) => {
                for (key, part) in dict {
                    let part = self.doc.resolve(part).unwrap_or(Object::Null);
                    if let Some(part) = part.as_dict() {
                        self.halftone(part, Some(key));
                    }
                }
            }
            _ => self.refuse(note!("has a halftone whose type is not 1 or 5")),
        }
    }

    fn intent(&mut self, dict: &Dict, key: &str) {
        let intent = self.entry(dict, key);
        if !intent.is_null()
            && !intent
                .as_name()
                .is_some_and(|name| is_one_of(name, INTENTS))
        {
            self.refuse(note!("has a rendering intent that PDF does not define"));
        }
    }

    fn x_object(&mut self, object: &Object, dict: &Dict) {
        self.forbid(dict, "OPI", note!("has an image or a form with /OPI"));
        let subtype = self.entry(dict, "Subtype");
        match subtype.as_name() {
            Some("Image") => {
                self.forbid(dict, "Alternates", note!("has an image with /Alternates"));
                if matches!(self.entry(dict, "Interpolate"), Object::Bool(true)) {
                    self.refuse(note!("has an image with /Interpolate true"));
                }
                let depth = self.entry(dict, "BitsPerComponent");
                if !depth.is_null() && !matches!(depth.as_i64(), Some(1 | 2 | 4 | 8 | 16)) {
                    self.refuse(note!(
                        "has an image with a /BitsPerComponent that PDF does not define"
                    ));
                }
                if let Object::Stream(image) = object {
                    self.jpeg_2000(image);
                }
                self.intent(dict, "Intent");
                for key in ["SMask", "Mask"] {
                    self.push(Kind::XObject, dict.get(key));
                }
            }
            Some("PS") => self.refuse(note!("has a PostScript object")),
            _ => {
                if self.entry(dict, "Subtype2").as_name() == Some("PS") {
                    self.refuse(note!("has a form with PostScript"));
                }
                self.forbid(dict, "PS", note!("has a form with PostScript"));
                self.forbid(dict, "Ref", note!("has a form with /Ref"));
                self.stream_content(object, dict);
            }
        }
    }

    fn stream_content(&mut self, object: &Object, dict: &Dict) {
        self.push(Kind::Resources, dict.get("Resources"));
        if let Object::Stream(stream) = object {
            match self.doc.decode_stream(stream) {
                Ok(Ok(content)) => self.content(&content),
                _ => self.refuse(note!("has content that cannot be read")),
            }
        }
    }

    fn type3_glyphs(&mut self, font: &Dict) {
        let glyphs = self.entry(font, "CharProcs");
        for glyph in glyphs.as_dict().into_iter().flat_map(Dict::values) {
            let is_new = glyph
                .ref_id()
                .is_none_or(|id| self.visited.insert((Kind::Font, id)));
            if is_new && self.doc.visit(1) {
                let glyph = self.doc.resolve(glyph).unwrap_or(Object::Null);
                self.stream_content(&glyph, &Dict::new());
            }
        }
    }

    #[inline(never)]
    fn inline_image<'a>(
        &mut self,
        parser: &mut Counted<'a>,
    ) -> std::result::Result<(), ReadFault<'a>> {
        let mut key: Option<String> = None;
        while let Some(token) = parser.next_token()? {
            match (token, key.take()) {
                (Token::Keyword(b"ID"), _) => {
                    parser.skip_inline_image_data();
                    return Ok(());
                }
                (Token::Name(name), None) => key = Some(name.into_string_lossy()),
                (token, key) => {
                    let value = parser.value_as::<Object>(token, 0)?;
                    self.inline_entry(key.as_deref().unwrap_or_default(), &value);
                }
            }
        }
        Ok(())
    }

    fn inline_entry(&mut self, key: &str, value: &Object) {
        let is_one_of = |names| value.as_name().is_some_and(|name| is_one_of(name, names));
        match key {
            "Intent" if !is_one_of(INTENTS) => {
                self.refuse(note!("has a rendering intent that PDF does not define"));
            }
            "I" | "Interpolate" if matches!(value, Object::Bool(true)) => {
                self.refuse(note!("has an image with /Interpolate true"));
            }
            "F" | "Filter" => match value.as_array() {
                Some(filters) => filters
                    .iter()
                    .for_each(|filter| self.inline_entry(key, filter)),
                None if !is_one_of(INLINE_FILTERS) => {
                    self.refuse(note!(
                        "has an inline image with a filter that PDF/A-2 does not permit"
                    ));
                }
                None => {}
            },
            _ => {}
        }
    }

    fn content(&mut self, content: &[u8]) {
        let mut parser = Counted::new(content, 0, self.doc.max_depth(), MAX_CONTENT_TOKENS);
        let mut intent: Option<String> = None;
        loop {
            let read = match parser.next_token() {
                Ok(Some(Token::Keyword(b"BI"))) => self.inline_image(&mut parser),
                Ok(Some(Token::Name(name))) => {
                    intent = Some(name.into_string_lossy());
                    continue;
                }
                Ok(Some(Token::Keyword(b"ri"))) => {
                    if intent.is_some_and(|name| !is_one_of(&name, INTENTS)) {
                        self.refuse(note!("has a rendering intent that PDF does not define"));
                    }
                    Ok(())
                }
                Ok(Some(_)) => Ok(()),
                Ok(None) => return,
                Err(error) => Err(error),
            };
            intent = None;
            if read.is_err() {
                self.doc.limited |= parser.at_token_limit();
                return self.refuse(note!("has content that cannot be read"));
            }
        }
    }
}
