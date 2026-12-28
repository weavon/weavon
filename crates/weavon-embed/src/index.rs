use std::collections::HashMap;
use weavon_core::Text;

#[derive(Default)]
pub(crate) struct Index(HashMap<Text, usize>);

impl Index {
    pub(crate) fn position_or_insert(&mut self, key: Text) -> Option<usize> {
        let next = self.0.len();
        let found = *self.0.entry(key).or_insert(next);
        (found < next).then_some(found)
    }
}
