use std::fmt::Write as _;
use std::io;

const SEPARATOR: char = '\u{1}';

#[derive(Default)]
pub(super) struct Texts {
    pub(super) blob: Vec<u8>,
    index: String,
    groups: String,
    group_count: usize,
    count: usize,
}

impl Texts {
    pub(super) fn add<T: AsRef<str>>(&mut self, texts: &[T]) -> io::Result<usize> {
        let first = self.count;
        let mut raw = String::new();
        for (index, text) in texts.iter().enumerate() {
            let text = text.as_ref();
            if text.contains(SEPARATOR) {
                return Err(io::Error::other("a text contains the separator"));
            }
            if index > 0 {
                raw.push(SEPARATOR);
            }
            raw.push_str(text);
        }
        self.count += texts.len();
        self.group_count += 1;
        let (start, text_len, end_slot) = (self.blob.len(), raw.len(), self.count);
        self.groups +=
            &format!("Group {{ start: {start}, text_len: {text_len}, end_slot: {end_slot} }},\n");
        self.blob.extend(weavon_buildutil::zlib(raw.as_bytes())?);
        Ok(first)
    }

    pub(super) fn number(&mut self, name: &str, value: usize) {
        self.index += &format!("pub(crate) const {name}: usize = {value};\n");
    }

    pub(super) fn list<T: AsRef<str>>(&mut self, name: &str, items: &[T]) {
        let items: Vec<&str> = items.iter().map(AsRef::as_ref).collect();
        self.index += &format!("pub(crate) const {name}: &str = {:?};\n", items.join("\n"));
    }

    pub(super) fn index(&self) -> String {
        let mut out = self.index.clone();
        let (count, groups) = (self.group_count, &self.groups);
        let _ = write!(
            out,
            "const SEPARATOR: char = {SEPARATOR:?};\n\
             static GROUPS: [Group; {count}] = [\n{groups}];\n"
        );
        out
    }
}
