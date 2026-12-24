//! Lists from iterators, with little code at each call.

pub(crate) trait CollectVec: Iterator + Sized {
    /// As `collect`, with one copy of the iterator step in the program.
    /// `collect` into a `Vec` holds the step two times, and an allocation for
    /// the first items.
    fn collect_vec(self) -> Vec<Self::Item> {
        let mut items = Vec::new();
        for item in self {
            items.push(item);
        }
        items
    }

    /// As `collect_vec`, and stops at the first error.
    fn try_collect_vec<T, E>(self) -> Result<Vec<T>, E>
    where
        Self: Iterator<Item = Result<T, E>>,
    {
        let mut items = Vec::new();
        for item in self {
            items.push(item?);
        }
        Ok(items)
    }
}

pub(crate) trait PushAll<T> {
    /// As `extend`, with a smaller loop. Use it for lists that stay short.
    fn push_all(&mut self, items: impl IntoIterator<Item = T>);
}

impl<T> PushAll<T> for Vec<T> {
    fn push_all(&mut self, items: impl IntoIterator<Item = T>) {
        for item in items {
            self.push(item);
        }
    }
}

impl<I: Iterator> CollectVec for I {}
