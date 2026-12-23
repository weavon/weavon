use weavon_ast::Attr;

use super::Render;
use super::out::Held;

impl Render<'_> {
    /// Writes the attributes of a block, and tells whether there are any.
    pub(super) fn block_attr(&mut self, attr: &Attr) -> bool {
        self.braces(&attr.id, attr, "", Some(1), None)
    }

    pub(super) fn attributes(&mut self, attr: &Attr, title: &str) {
        self.braces(&attr.id, attr, title, None, None);
    }

    /// Writes `attr` with another `id`, and without the key `hidden`. The
    /// lines after the first line have an indent of `nest` spaces.
    pub(super) fn braces(
        &mut self,
        id: &str,
        attr: &Attr,
        title: &str,
        nest: Option<usize>,
        hidden: Option<&str>,
    ) -> bool {
        let mut wrote = false;
        if !title.is_empty() {
            self.pair("title", title, nest, &mut wrote);
        }
        if !id.is_empty() {
            self.part(&["#", id], nest, &mut wrote);
        }
        for class in &attr.classes {
            self.part(&[".", class], nest, &mut wrote);
        }
        for (key, value) in &attr.attributes {
            if hidden != Some(key.as_str()) {
                self.pair(key, value, nest, &mut wrote);
            }
        }
        if wrote {
            self.out.text("}");
            if nest.is_some() {
                self.out.put(Held::Close);
            }
        }
        wrote
    }

    fn pair(&mut self, key: &str, value: &str, nest: Option<usize>, wrote: &mut bool) {
        let mut escaped = String::with_capacity(value.len());
        for c in value.chars() {
            if matches!(c, '\\' | '"' | ':') {
                escaped.push('\\');
            }
            escaped.push(c);
        }
        self.part(&[key, "=\"", &escaped, "\""], nest, wrote);
    }

    fn part(&mut self, texts: &[&str], nest: Option<usize>, wrote: &mut bool) {
        if std::mem::replace(wrote, true) {
            self.out.put(Held::Space);
        } else {
            self.out.text("{");
            if let Some(indent) = nest {
                self.out.put(Held::Nest(indent));
            }
        }
        self.out.text(&weavon_data::concat_slices(texts));
    }
}

pub(super) fn section_attr(section: &Attr, heading: &Attr) -> Attr {
    let mut merged = section.clone();
    if merged.id.is_empty() {
        merged.id = heading.id.clone();
    }
    merged.attributes.retain(|(key, _)| {
        key != "wrapper" && !heading.attributes.iter().any(|(other, _)| other == key)
    });
    merged.attributes.extend(heading.attributes.iter().cloned());
    merged.classes = heading.classes.clone();
    for class in &section.classes {
        if class != "section" && !merged.classes.contains(class) {
            merged.classes.push(class.clone());
        }
    }
    merged
}
