use super::*;

/// PDF/A-2 does not permit LZW (ISO 19005-2, 6.1.7.2).
const STREAM_FILTERS: &str = "ASCIIHexDecode ASCII85Decode FlateDecode RunLengthDecode \
    CCITTFaxDecode JBIG2Decode DCTDecode JPXDecode";
const MAX_OBJECTS: u32 = 1 << 20;
const MAX_FILTERS_IN_FILE: usize = 1 << 22;
/// macOS keeps the freed memory of a larger object in the process.
const LARGE_OBJECT_TOKENS: usize = 1 << 17;
const MAX_TOKENS_IN_LARGE_OBJECTS: usize = 1 << 21;

impl Walk<'_, '_> {
    pub(super) fn catalog(&mut self) {
        let Ok(catalog) = self.doc.catalog() else {
            return self.refuse("has no catalog");
        };
        self.forbid(&catalog, "Requirements", "has /Requirements");
        if matches!(self.entry(&catalog, "NeedsRendering"), Object::Bool(true)) {
            self.refuse("has /NeedsRendering true");
        }
        if let Some(form) = self.entry(&catalog, "AcroForm").as_dict() {
            self.forbid(form, "XFA", "has an XFA form");
        }
        if let Some(names) = self.entry(&catalog, "Names").as_dict() {
            let defect = "has /AlternatePresentations";
            self.forbid(names, "AlternatePresentations", defect);
        }
        if let Some(permissions) = self.entry(&catalog, "Perms").as_dict()
            && !permissions
                .iter()
                .all(|(key, _)| is_one_of(key, "UR3 DocMDP"))
        {
            self.refuse("has a permission that is not /UR3 or /DocMDP");
        }
    }

    pub(super) fn each_object(&mut self) {
        let trailer = self.doc.trailer.clone();
        let size = self.entry(&trailer, "Size").as_i64().unwrap_or_default();
        let size = u32::try_from(size).unwrap_or(u32::MAX);
        if size > MAX_OBJECTS {
            return self.refuse("has too many objects");
        }
        let mut waiting: Vec<u32> = (1..size).collect();
        let mut beyond_size = HashSet::new();
        let mut values = vec![Object::Dict(Rc::new(trailer))];
        let mut current = 0;
        let mut tokens_in_large_objects = 0;
        while !self.doc.limited {
            while let Some(value) = values.pop() {
                let dict = match &value {
                    Object::Ref(id, _) => {
                        if *id >= size && beyond_size.insert(*id) {
                            waiting.push(*id);
                        }
                        continue;
                    }
                    Object::Array(items) => {
                        values.extend(items.iter().cloned());
                        continue;
                    }
                    Object::Dict(dict) => dict,
                    Object::Stream(stream) => {
                        if !self.is_permitted_stream(&stream.dict) {
                            self.refuse_object(
                                current,
                                "has a filter or an external file that PDF/A-2 does not permit",
                            );
                        }
                        &stream.dict
                    }
                    _ => continue,
                };
                values.extend(dict.values().cloned());
                if let Some(defect) = metadata_defect(self.doc, dict) {
                    let defect = join_text!("has XMP metadata with a defect, ", defect);
                    self.refuse_object(current, &defect);
                }
            }
            let Some(next) = waiting.pop() else {
                return;
            };
            current = next;
            self.doc.start_part();
            let object = self.doc.check_deadline();
            let tokens_left = self.doc.tokens_left;
            match object.and_then(|()| self.doc.get(current)) {
                Ok(object) => values.push(object),
                Err(_) => self.refuse_object(current, "cannot be read"),
            }
            let tokens = tokens_left - self.doc.tokens_left;
            if tokens > LARGE_OBJECT_TOKENS {
                tokens_in_large_objects += tokens;
                self.doc.limited |= tokens_in_large_objects > MAX_TOKENS_IN_LARGE_OBJECTS;
            }
        }
    }

    fn refuse_object(&mut self, number: u32, defect: &str) {
        self.add(join_text!("object ", number, " ", defect));
    }

    fn is_permitted_stream(&mut self, dict: &Dict) -> bool {
        let is_external = ["F", "FFilter", "FDecodeParms"]
            .iter()
            .any(|key| !matches!(self.doc.lookup(dict, key), Ok(Object::Null)));
        !is_external && self.has_permitted_filters(dict)
    }

    fn has_permitted_filters(&mut self, dict: &Dict) -> bool {
        let filters: Rc<[Object]> = match self.doc.lookup(dict, "Filter") {
            Ok(Object::Null) => return true,
            Ok(Object::Array(filters)) => filters,
            Ok(filter) => Rc::new([filter]),
            Err(_) => return false,
        };
        self.filters = self.filters.saturating_add(filters.len());
        if self.filters > MAX_FILTERS_IN_FILE {
            self.doc.limited = true;
            return false;
        }
        filters.iter().enumerate().all(|(index, filter)| {
            let Ok(Object::Name(name)) = self.doc.resolve(filter) else {
                return false;
            };
            match &*name {
                "Crypt" => index == 0 && self.is_identity_crypt(dict),
                name => is_one_of(name, STREAM_FILTERS),
            }
        })
    }

    /// Checks the parameters of a first `/Crypt` filter (ISO 19005-2, 6.1.7.2).
    fn is_identity_crypt(&mut self, dict: &Dict) -> bool {
        let parms = match self.doc.lookup(dict, "DecodeParms") {
            Ok(Object::Array(parms)) => {
                let first = parms.first().unwrap_or(&Object::Null);
                self.doc.resolve(first)
            }
            parms => parms,
        };
        match parms {
            Ok(Object::Dict(parms)) => {
                let name = self.doc.lookup(&parms, "Name");
                name.is_ok_and(|name| name.as_name() == Some("Identity"))
            }
            parms => parms.is_ok(),
        }
    }

    pub(super) fn jpeg_2000(&mut self, image: &Stream) {
        let has_color_space = !self.entry(&image.dict, "ColorSpace").is_null();
        let filters = self.doc.stream_filters(&image.dict);
        let has_one_filter = filters.is_ok_and(|filters| filters.names.len() == 1);
        let defect = match image_file(self.doc, image, "JPXDecode") {
            Some(Ok(data)) if has_one_filter => jpx::defect(&data, has_color_space),
            // veraPDF 1.30.4 fails a JPXDecode image with another filter.
            Some(_) => Some("has a JPEG 2000 image with another filter or with wrong data"),
            None => None,
        };
        if let Some(defect) = defect {
            self.refuse(defect);
        }
    }
}

pub(in crate::compliance) fn image_file(
    doc: &mut Document<'_>,
    image: &Stream,
    codec: &str,
) -> Option<std::result::Result<Vec<u8>, String>> {
    let mut filters = match doc.lookup(&image.dict, "Filter") {
        Ok(Object::Array(filters)) => filters.to_vec(),
        Ok(filter) => vec![filter],
        Err(error) => return Some(Err(error.to_string())),
    };
    let last = match doc.resolve(&filters.pop()?) {
        Ok(last) => last,
        Err(error) => return Some(Err(error.to_string())),
    };
    if last.as_name() != Some(codec) {
        return None;
    }
    let mut dict = (*image.dict).clone();
    dict.insert("Filter".to_owned(), Object::Array(filters.into()));
    let file = Stream {
        dict: Rc::new(dict),
        ..image.clone()
    };
    Some(match doc.decode_stream(&file) {
        Ok(data) => data,
        Err(error) => Err(error.to_string()),
    })
}
