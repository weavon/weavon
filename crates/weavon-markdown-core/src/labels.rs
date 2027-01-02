use weavon_ast::Text;

use crate::inline::FastHashMap;

type Numbers = FastHashMap<Text, usize>;

#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
fn number(numbers: &Numbers, label: &str) -> Option<usize> {
    numbers.get(label).copied()
}

#[inline(never)]
#[cfg_attr(weavon_dist, optimize(speed))]
fn number_or_new(numbers: &mut Numbers, label: Text) -> usize {
    let next = numbers.len();
    *numbers.entry(label).or_insert(next)
}

/// Values by label. The hash table holds only numbers, so all types of
/// values use one copy of its code.
pub struct Labels<T> {
    numbers: Numbers,
    /// Indexed by the number of the label.
    values: Vec<T>,
}

impl<T> Default for Labels<T> {
    fn default() -> Self {
        Labels {
            numbers: Numbers::default(),
            values: Vec::new(),
        }
    }
}

impl<T> Labels<T> {
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn contains(&self, label: &str) -> bool {
        number(&self.numbers, label).is_some()
    }

    pub fn get(&self, label: &str) -> Option<&T> {
        self.values.get(number(&self.numbers, label)?)
    }

    pub fn get_mut(&mut self, label: &str) -> Option<&mut T> {
        self.values.get_mut(number(&self.numbers, label)?)
    }

    pub fn insert(&mut self, label: Text, value: T) {
        let number = number_or_new(&mut self.numbers, label);
        match self.values.get_mut(number) {
            Some(old) => *old = value,
            None => self.values.push(value),
        }
    }

    pub fn reserve(&mut self, additional: usize) {
        self.numbers.reserve(additional);
        self.values.reserve(additional);
    }

    pub fn clear(&mut self) {
        self.numbers.clear();
        self.values.clear();
    }
}
