//! The graphics states, the images and the forms that PDF/A-2 does not permit
//! (ISO 19005-2, 6.2.5 to 6.2.10).

use super::xmp::metadata_defect;
use super::*;

const BLEND_MODES: &str = "Normal Compatible Multiply Screen Overlay Darken Lighten ColorDodge \
    ColorBurn HardLight SoftLight Difference Exclusion Hue Saturation Color Luminosity";
const INTENTS: &str = "RelativeColorimetric AbsoluteColorimetric Perceptual Saturation";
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
    page: usize,
}

struct Walk<'w, 'd> {
    doc: &'w mut Document<'d>,
    page: usize,
    nodes: Vec<Node>,
    visited: HashSet<(Kind, u32)>,
    defects: Vec<String>,
}

/// Checks each graphics state, image, form, pattern and content stream that a
/// page can use.
pub(super) fn check_graphics(doc: &mut Document<'_>, pages: &[Page]) -> (bool, String) {
    let mut walk = Walk {
        doc,
        page: 0,
        nodes: Vec::new(),
        visited: HashSet::new(),
        defects: Vec::new(),
    };
    for (index, page) in pages.iter().enumerate() {
        walk.page = index + 1;
        walk.page(page);
        while let Some(node) = walk.nodes.pop() {
            walk.page = node.page;
            walk.node(node);
        }
    }
    if walk.defects.is_empty() {
        let message = "Each graphics state, image and form satisfies the rules.";
        return (true, message.to_owned());
    }
    let defects = shown(&walk.defects, "; ");
    let message = weavon_ast::join_text!("Graphics not permitted: ", defects, ".");
    (false, message)
}

impl Walk<'_, '_> {
    #[cold]
    #[inline(never)]
    fn refuse(&mut self, defect: &str) {
        let defect = weavon_ast::join_text!("page ", self.page, " ", defect);
        if !self.defects.contains(&defect) {
            list(&mut self.defects, defect);
        }
    }

    fn entry(&mut self, dict: &Dict, key: &str) -> Object {
        self.doc.lookup(dict, key).unwrap_or_else(|_| {
            self.refuse("has an entry that cannot be read");
            Object::Null
        })
    }

    fn push(&mut self, kind: Kind, object: Option<&Object>) {
        let Some(object) = object else {
            return;
        };
        let is_new = object
            .ref_id()
            .is_none_or(|id| self.visited.insert((kind, id)));
        if is_new && self.doc.visit(1) {
            self.nodes.push(Node {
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
            Err(_) => self.refuse("has content that cannot be read"),
        }
        self.metadata(&page.dict);
        self.resources(&page.resources);
        let annots = self.entry(&page.dict, "Annots");
        for annot in annots.as_array().unwrap_or_default() {
            let annot = self.doc.resolve(annot).unwrap_or(Object::Null);
            if let Some(annot) = annot.as_dict() {
                self.push_values(Kind::Appearance, annot, "AP");
            }
        }
    }

    fn node(&mut self, node: Node) {
        let Ok(object) = self.doc.resolve(&node.object) else {
            return self.refuse("has an object that cannot be read");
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
                self.glyphs(dict);
            }
            // The states of an appearance are in a dictionary.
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
        if !self.entry(dict, "TR").is_null() {
            self.refuse("has a graphics state with /TR");
        }
        let transfer = self.entry(dict, "TR2");
        if !transfer.is_null() && transfer.as_name() != Some("Default") {
            self.refuse("has a graphics state with a /TR2 that is not /Default");
        }
        if !self.entry(dict, "HTP").is_null() {
            self.refuse("has a graphics state with /HTP");
        }
        let blend = self.entry(dict, "BM");
        let is_known = match blend.as_array() {
            Some(modes) => modes.iter().all(|mode| self.is_blend_mode(mode)),
            None => blend.is_null() || self.is_blend_mode(&blend),
        };
        if !is_known {
            self.refuse("has a graphics state with a /BM that PDF does not define");
        }
        self.intent(dict, "RI");
        match self.entry(dict, "HT") {
            Object::Null => {}
            Object::Name(name) if &*name == "Default" => {}
            halftone => match halftone.as_dict() {
                Some(halftone) => self.halftone(halftone, None),
                None => self.refuse("has a graphics state with an /HT that is not /Default"),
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
        if !self.entry(dict, "HalftoneName").is_null() {
            self.refuse("has a halftone with /HalftoneName");
        }
        let has_transfer = !self.entry(dict, "TransferFunction").is_null();
        let needs_transfer = match colorant {
            Some("Default") => has_transfer,
            Some(colorant) => !is_one_of(colorant, PROCESS_COLORANTS),
            None => false,
        };
        if has_transfer != needs_transfer {
            self.refuse("has a halftone with a /TransferFunction that is not permitted or missing");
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
            _ => self.refuse("has a halftone whose type is not 1 or 5"),
        }
    }

    fn intent(&mut self, dict: &Dict, key: &str) {
        let intent = self.entry(dict, key);
        if !intent.is_null()
            && !intent
                .as_name()
                .is_some_and(|name| is_one_of(name, INTENTS))
        {
            self.refuse("has a rendering intent that PDF does not define");
        }
    }

    fn x_object(&mut self, object: &Object, dict: &Dict) {
        self.metadata(dict);
        if !self.entry(dict, "OPI").is_null() {
            self.refuse("has an image or a form with /OPI");
        }
        let subtype = self.entry(dict, "Subtype");
        match subtype.as_name() {
            Some("Image") => {
                if !self.entry(dict, "Alternates").is_null() {
                    self.refuse("has an image with /Alternates");
                }
                if matches!(self.entry(dict, "Interpolate"), Object::Bool(true)) {
                    self.refuse("has an image with /Interpolate true");
                }
                self.intent(dict, "Intent");
                for key in ["SMask", "Mask"] {
                    self.push(Kind::XObject, dict.get(key));
                }
            }
            Some("PS") => self.refuse("has a PostScript object"),
            _ => {
                let is_postscript = self.entry(dict, "Subtype2").as_name() == Some("PS");
                if is_postscript || !self.entry(dict, "PS").is_null() {
                    self.refuse("has a form with PostScript");
                }
                if !self.entry(dict, "Ref").is_null() {
                    self.refuse("has a form with /Ref");
                }
                self.stream_content(object, dict);
            }
        }
    }

    fn stream_content(&mut self, object: &Object, dict: &Dict) {
        self.push(Kind::Resources, dict.get("Resources"));
        if let Object::Stream(stream) = object {
            match self.doc.decode_stream(stream) {
                Ok(Ok(content)) => self.content(&content),
                _ => self.refuse("has content that cannot be read"),
            }
        }
    }

    /// Reads the glyph streams of a Type 3 font.
    fn glyphs(&mut self, font: &Dict) {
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

    fn metadata(&mut self, dict: &Dict) {
        if let Some(defect) = metadata_defect(self.doc, dict) {
            self.refuse(&weavon_ast::join_text!(
                "has XMP metadata with a defect, ",
                defect
            ));
        }
    }

    /// Checks the rendering intents and the inline images of a content stream.
    fn content(&mut self, content: &[u8]) {
        let mut lexer = Lexer::new(content, 0);
        lexer.max_tokens = 2_000_000;
        let mut is_image = false;
        let mut previous: Option<String> = None;
        loop {
            let token = match lexer.next() {
                Ok(Some(token)) => token,
                Ok(None) => return,
                Err(_) => {
                    self.doc.limited |= lexer.at_token_limit();
                    return self.refuse("has content that cannot be read");
                }
            };
            let last = previous.take();
            let last = last.as_deref();
            match token {
                Token::Name(name) => {
                    if is_image && last == Some("Intent") && !is_one_of(&name, INTENTS) {
                        self.refuse("has a rendering intent that PDF does not define");
                    }
                    previous = Some(name);
                }
                Token::Keyword(b"true") if is_image => {
                    if matches!(last, Some("I" | "Interpolate")) {
                        self.refuse("has an image with /Interpolate true");
                    }
                }
                Token::Keyword(b"ID") if is_image => {
                    is_image = false;
                    skip_inline_image_data(&mut lexer);
                }
                Token::Keyword(b"BI") => is_image = true,
                Token::Keyword(b"ri") => {
                    if last.is_some_and(|name| !is_one_of(name, INTENTS)) {
                        self.refuse("has a rendering intent that PDF does not define");
                    }
                }
                _ => {}
            }
        }
    }
}
