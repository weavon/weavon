use std::collections::HashMap;

use weavon_ast::slicing::SliceExt as _;

const NONE: u32 = u32::MAX;

pub(crate) struct Positions {
    first: HashMap<u64, u32>,
    next: Vec<u32>,
}

impl Positions {
    #[inline(never)]
    pub(crate) fn new(keys: &[u64]) -> Self {
        let mut first = HashMap::new();
        let mut next = vec![NONE; keys.len()];
        for (at, &key) in keys.iter().enumerate().rev() {
            if let Some(later) = first.insert(key, at as u32) {
                *next.at_mut(at) = later;
            }
        }
        Self { first, next }
    }

    #[inline(never)]
    pub(crate) fn take(&mut self, key: u64) -> Option<u32> {
        let first = self.first.get_mut(&key)?;
        let at = *first;
        *first = *self.next.get(at as usize)?;
        Some(at)
    }

    pub(crate) fn of(&self, key: u64) -> impl Iterator<Item = u32> {
        let first = self.first.get(&key).copied();
        std::iter::successors(first, |&at| self.next.get(at as usize).copied())
            .take_while(|&at| at != NONE)
    }

    pub(crate) fn only(&self, key: u64) -> Option<u32> {
        let mut of = self.of(key);
        of.next().filter(|_| of.next().is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn equal_keys_come_in_rising_order_and_one_time_each() {
        let mut positions = Positions::new(&[7, 5, 7, 7]);
        assert_eq!(positions.of(7).collect::<Vec<_>>(), [0, 2, 3]);
        assert_eq!(positions.of(6).count(), 0);
        assert_eq!((positions.only(5), positions.only(7)), (Some(1), None));
        let taken: Vec<_> = (0..5).map(|_| positions.take(7)).collect();
        assert_eq!(taken, [Some(0), Some(2), Some(3), None, None]);
    }
}
