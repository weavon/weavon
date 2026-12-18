//! Checked indexing with one panic location per method. String ranges also
//! share the code that checks UTF-8 boundaries.

use std::slice::SliceIndex;

pub trait SliceExt {
    fn at<I: SliceIndex<Self>>(&self, index: I) -> &I::Output;

    fn at_mut<I: SliceIndex<Self>>(&mut self, index: I) -> &mut I::Output;

    #[inline]
    fn copy_at<I: SliceIndex<Self>>(&self, index: I) -> I::Output
    where
        I::Output: Copy,
    {
        *self.at(index)
    }
}

impl SliceExt for str {
    #[inline(never)]
    fn at<I: SliceIndex<Self>>(&self, index: I) -> &I::Output {
        &self[index]
    }

    #[inline(never)]
    fn at_mut<I: SliceIndex<Self>>(&mut self, index: I) -> &mut I::Output {
        &mut self[index]
    }
}

impl<T> SliceExt for [T] {
    #[inline]
    fn at<I: SliceIndex<Self>>(&self, index: I) -> &I::Output {
        &self[index]
    }

    #[inline]
    fn at_mut<I: SliceIndex<Self>>(&mut self, index: I) -> &mut I::Output {
        &mut self[index]
    }
}

#[cfg(test)]
mod tests {
    use super::SliceExt as _;

    #[test]
    fn ranges_borrow_the_original_storage() {
        let mut text = String::from("aπb");
        assert_eq!(text.at(1..3), "π");
        text.at_mut(3..).make_ascii_uppercase();
        assert_eq!(text, "aπB");
        let mut values = [4, 5, 6];
        values.at_mut(..=1).reverse();
        assert_eq!(values.copy_at(0), 5);
        assert_eq!(values.at(1..), &[4, 6]);
    }

    #[test]
    #[should_panic(expected = "char boundary")]
    fn rejects_an_index_inside_a_character() {
        let _ = "π".at(..1);
    }

    #[test]
    #[should_panic(expected = "index out of bounds")]
    fn rejects_an_index_past_the_last_item() {
        let _ = [1].copy_at(1);
    }
}
