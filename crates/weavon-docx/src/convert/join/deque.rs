/// Two-stack double-ended queue with O(1) amortized push/pop at both ends and
/// O(1) random access, backed only by `Vec<T>`.
#[derive(Debug)]
#[cfg_attr(test, derive(Clone))]
pub(super) struct Deque<T> {
    front: Vec<T>,
    back: Vec<T>,
}

impl<T> Default for Deque<T> {
    fn default() -> Self {
        Self {
            front: Vec::new(),
            back: Vec::new(),
        }
    }
}

impl<T> Deque<T> {
    pub(super) fn from_one(item: T) -> Self {
        Self {
            front: Vec::new(),
            back: vec![item],
        }
    }

    pub(super) fn len(&self) -> usize {
        self.front.len() + self.back.len()
    }

    pub(super) fn is_empty(&self) -> bool {
        self.front.is_empty() && self.back.is_empty()
    }

    pub(super) fn push_front(&mut self, value: T) {
        self.front.push(value);
    }

    pub(super) fn push_back(&mut self, value: T) {
        self.back.push(value);
    }

    pub(super) fn front(&self) -> Option<&T> {
        self.front.last().or_else(|| self.back.first())
    }

    pub(super) fn front_mut(&mut self) -> Option<&mut T> {
        if !self.front.is_empty() {
            self.front.last_mut()
        } else {
            self.back.first_mut()
        }
    }

    pub(super) fn back(&self) -> Option<&T> {
        self.back.last().or_else(|| self.front.first())
    }

    pub(super) fn back_mut(&mut self) -> Option<&mut T> {
        if !self.back.is_empty() {
            self.back.last_mut()
        } else {
            self.front.first_mut()
        }
    }

    pub(super) fn pop_front(&mut self) -> Option<T> {
        if let Some(item) = self.front.pop() {
            return Some(item);
        }
        if self.back.is_empty() {
            return None;
        }
        let mid = self.back.len().div_ceil(2);
        let tail = self.back.split_off(mid);
        self.back.reverse();
        self.front = std::mem::replace(&mut self.back, tail);
        self.front.pop()
    }

    pub(super) fn pop_back(&mut self) -> Option<T> {
        if let Some(item) = self.back.pop() {
            return Some(item);
        }
        if self.front.is_empty() {
            return None;
        }
        let mid = self.front.len().div_ceil(2);
        let tail = self.front.split_off(mid);
        self.front.reverse();
        self.back = std::mem::replace(&mut self.front, tail);
        self.back.pop()
    }

    pub(super) fn get(&self, index: usize) -> Option<&T> {
        let f = self.front.len();
        if index < f {
            self.front.get(f - 1 - index)
        } else {
            self.back.get(index - f)
        }
    }

    pub(super) fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        let f = self.front.len();
        if index < f {
            self.front.get_mut(f - 1 - index)
        } else {
            self.back.get_mut(index - f)
        }
    }

    pub(super) fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) {
        self.front.retain(&mut keep);
        self.back.retain(keep);
    }

    pub(super) fn append(&mut self, mut other: Self) {
        if other.front.is_empty() {
            self.back.append(&mut other.back);
            return;
        }
        other.front.reverse();
        self.back.append(&mut other.front);
        self.back.append(&mut other.back);
    }

    pub(super) fn prepend(&mut self, mut other: Self) {
        if other.back.is_empty() {
            self.front.append(&mut other.front);
            return;
        }
        other.back.reverse();
        self.front.append(&mut other.back);
        self.front.append(&mut other.front);
    }

    pub(super) fn into_vec(mut self) -> Vec<T> {
        if self.front.is_empty() {
            return self.back;
        }
        self.front.reverse();
        self.front.append(&mut self.back);
        self.front
    }

    pub(super) fn into_rev_vec(mut self) -> Vec<T> {
        if self.back.is_empty() {
            return self.front;
        }
        self.back.reverse();
        self.back.append(&mut self.front);
        self.back
    }

    pub(super) fn all(&self, mut pred: impl FnMut(&T) -> bool) -> bool {
        self.front.iter().rev().all(&mut pred) && self.back.iter().all(pred)
    }
}
