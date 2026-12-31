use crate::error::Result;
use crate::gather::{Put as _, one};
use crate::map::{CosMap, CosSet};
use crate::object::{Dict, ObjRef, Object};
use crate::overlay::{Node, Overlay, collect_refs};
use crate::redact::packet;

/// The keys that name a stream of glyph programs or glyph numbers. These
/// are the embedded font programs of a font descriptor (ISO 32000-1,
/// Table 122) and the map of a CIDFont from CIDs to glyphs (Table 117).
const GLYPH_DATA_KEYS: &str = "FontFile FontFile2 FontFile3 CIDToGIDMap";

#[derive(Default)]
pub(crate) struct Uses {
    pub(crate) programs: CosSet<ObjRef>,
    /// The CMap streams (ISO 32000-1, 9.7.5.3 and 9.10.3).
    pub(crate) maps: CosSet<ObjRef>,
    /// The glyph descriptions of the Type 3 fonts, with the resources of
    /// the font (ISO 32000-1, 9.6.5).
    pub(crate) glyphs: CosMap<ObjRef, Dict>,
    /// The metadata streams (ISO 32000-1, 14.3.2).
    metadata: CosSet<ObjRef>,
    /// The attached files (ISO 32000-1, 7.11.4).
    pub(crate) files: CosSet<ObjRef>,
}

impl Uses {
    pub(crate) fn read(overlay: &Overlay<'_, '_>, reachable: &[ObjRef]) -> Result<Self> {
        let mut found = Uses::default();
        for &r in reachable {
            let node = overlay.get(r)?;
            let Some(top) = node.dict() else {
                continue;
            };
            if let Node::Stream(stream) = &node
                && stream.dict.has_name(b"Type", b"EmbeddedFile")
            {
                found.files.insert(r);
            }
            let mut dicts = one((top, matches!(node, Node::Object(_))));
            let mut values = Vec::new();
            while let Some((dict, names_programs)) = dicts.pop() {
                if names_programs {
                    let programs = GLYPH_DATA_KEYS.split(' ');
                    let programs = programs.filter_map(|key| dict.get_ref(key.as_bytes()));
                    found.programs.extend(programs);
                }
                found.dict(overlay, dict)?;
                values.extend(dict.iter().map(|(_, value)| value));
                while let Some(value) = values.pop() {
                    match value {
                        Object::Dict(inner) => dicts.put((inner, true)),
                        Object::Array(items) => values.put_all(items),
                        _ => {}
                    }
                }
            }
        }
        Ok(found)
    }

    pub(crate) fn is_packet(&self, r: ObjRef, dict: &Dict, data: &[u8]) -> bool {
        dict.has_name(b"Type", b"Metadata") || self.metadata.contains(&r) || packet::is_packet(data)
    }

    fn dict(&mut self, overlay: &Overlay<'_, '_>, dict: &Dict) -> Result<()> {
        if dict.has_name(b"Type", b"Font") {
            self.maps.extend(dict.get_ref(b"ToUnicode"));
            self.maps.extend(dict.get_ref(b"Encoding"));
        }
        if dict.has_name(b"Type", b"CMap") {
            self.maps.extend(dict.get_ref(b"UseCMap"));
        }
        self.metadata.extend(dict.get_ref(b"Metadata"));
        if let Some(files) = overlay.dict(dict.get(b"EF"))? {
            let mut refs = Vec::new();
            collect_refs(&Object::Dict(files), &mut refs);
            self.files.extend(refs);
        }
        if let Some(glyphs) = overlay.dict(dict.get(b"CharProcs"))? {
            let resources = overlay.dict(dict.get(b"Resources"))?.unwrap_or_default();
            for (_, glyph) in glyphs.iter() {
                if let Some(r) = glyph.as_reference() {
                    self.glyphs.insert(r, resources.clone());
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn is_content(dict: &Dict) -> bool {
    dict.get(b"Resources").is_some()
        || dict.has_name(b"Subtype", b"Form")
        || dict.get(b"PatternType").is_some()
}
