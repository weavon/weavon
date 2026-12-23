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
