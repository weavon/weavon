use std::collections::HashMap;

/// Values with a name. The last value with a name wins.
#[derive(Debug)]
pub(super) struct Cache<T> {
    names: HashMap<String, usize>,
    values: Vec<T>,
}

impl<T> Default for Cache<T> {
    fn default() -> Self {
        Self {
            names: HashMap::new(),
            values: Vec::new(),
        }
    }
}

impl<T> Cache<T> {
    pub(super) fn get(&self, name: &str) -> Option<&T> {
        self.values.get(*self.names.get(name)?)
    }

    pub(super) fn get_mut(&mut self, name: &str) -> Option<&mut T> {
        self.values.get_mut(*self.names.get(name)?)
    }

    pub(super) fn insert(&mut self, name: &str, value: T) {
        self.names.insert(name.to_owned(), self.values.len());
        self.values.push(value);
    }
}
