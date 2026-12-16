use std::io::Write;

use weavon_ast::json::value_to_json;
use weavon_ast::{API_VERSION, Block, Inline, Meta, MetaValue};
use weavon_plugin_sdk::Failure;

pub(crate) struct DocumentWriter<'a> {
    out: &'a mut dyn Write,
    needs_comma: bool,
}

impl<'a> DocumentWriter<'a> {
    pub(crate) fn start(out: &'a mut dyn Write, meta: &Meta) -> Result<Self, Failure> {
        let [major, minor, patch, build] = API_VERSION;
        let head = format!(
            "{{\"pandoc-api-version\":[{major},{minor},{patch},{build}],\"meta\":{},\"blocks\":[",
            value_to_json(meta)
        );
        let mut doc = DocumentWriter {
            out,
            needs_comma: false,
        };
        doc.write(head.as_bytes())?;
        Ok(doc)
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), Failure> {
        self.out.write_all(bytes).map_err(|_| Failure::Output)
    }

    pub(crate) fn block(&mut self, block: &Block) -> Result<(), Failure> {
        if self.needs_comma {
            self.write(b",")?;
        }
        self.needs_comma = true;
        self.write(value_to_json(block).as_bytes())
    }

    pub(crate) fn finish(mut self) -> Result<(), Failure> {
        self.write(b"]}")
    }
}

pub(crate) fn is_space(c: char) -> bool {
    u8::try_from(c).is_ok_and(is_space_byte)
}

pub(crate) fn is_space_byte(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0C)
}

pub(crate) fn first_space(text: &str) -> usize {
    text.bytes().position(is_space_byte).unwrap_or(text.len())
}

pub(crate) fn first_non_space(text: &str) -> usize {
    text.bytes()
        .position(|byte| !is_space_byte(byte))
        .unwrap_or(text.len())
}

pub(crate) fn push_words(inlines: &mut Vec<Inline>, text: &str) {
    let mut rest = text;
    while !rest.is_empty() {
        let word_end = first_space(rest);
        let (word, tail) = rest.split_at(word_end);
        if !word.is_empty() {
            match inlines.last_mut() {
                Some(Inline::Str(last)) => last.push_str(word),
                _ => inlines.push(Inline::Str(word.into())),
            }
        }
        let space_end = first_non_space(tail);
        if space_end > 0 && !matches!(inlines.last(), None | Some(Inline::Space)) {
            inlines.push(Inline::Space);
        }
        rest = tail.get(space_end..).unwrap_or_default();
    }
}

pub(crate) fn words(text: &str) -> Vec<Inline> {
    let mut inlines = Vec::new();
    push_words(&mut inlines, text);
    trim_end(&mut inlines);
    inlines
}

pub(crate) fn trim_end(inlines: &mut Vec<Inline>) {
    while matches!(
        inlines.last(),
        Some(Inline::Space | Inline::SoftBreak | Inline::LineBreak)
    ) {
        inlines.pop();
    }
}

pub(crate) fn meta_text(text: &str) -> Option<MetaValue> {
    let inlines = words(text);
    (!inlines.is_empty()).then_some(MetaValue::MetaInlines(inlines))
}

pub(crate) fn insert_values(meta: &mut Meta, key: &str, mut values: Vec<MetaValue>) {
    match values.len() {
        0 => {}
        1 => {
            if let Some(value) = values.pop() {
                meta.insert(key, value);
            }
        }
        _ => {
            meta.insert(key, MetaValue::MetaList(values));
        }
    }
}
