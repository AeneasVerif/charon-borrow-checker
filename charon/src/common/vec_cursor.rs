use std::mem;
use std::ops::{Deref, DerefMut};

/// Cursor into a `Vec<T>`. Points to a given location in the vec and allows inserting elements
/// there, as well as moving forward.
pub(crate) struct VecCursor<'a, T> {
    /// The target vector.
    vec: MutCow<'a, Vec<T>>,
    /// The remaining elements.
    tail: <Vec<T> as IntoIterator>::IntoIter,
}

enum MutCow<'a, T> {
    Borrowed(&'a mut T),
    Owned(T),
}

impl<'a, T> VecCursor<'a, T> {
    pub(crate) fn new(vec: &'a mut Vec<T>) -> Self {
        let tail = mem::take(vec).into_iter();
        Self {
            vec: MutCow::Borrowed(vec),
            tail,
        }
    }

    pub(crate) fn owned() -> Self {
        Self {
            vec: MutCow::Owned(Vec::new()),
            tail: Vec::new().into_iter(),
        }
    }

    pub(crate) fn next(&mut self) -> Option<T> {
        self.tail.next()
    }

    pub(crate) fn push(&mut self, value: T) {
        self.vec.push(value);
    }

    pub(crate) fn extend(&mut self, values: impl IntoIterator<Item = T>) {
        self.vec.extend(values);
    }

    pub(crate) fn take(mut self) -> Vec<T> {
        self.vec.extend(self.tail.by_ref());
        mem::take(&mut *self.vec)
    }
}

impl<T> Drop for VecCursor<'_, T> {
    fn drop(&mut self) {
        self.vec.extend(self.tail.by_ref());
    }
}

impl<T> Deref for MutCow<'_, T> {
    type Target = T;
    fn deref(&self) -> &T {
        match self {
            Self::Borrowed(value) => value,
            Self::Owned(value) => value,
        }
    }
}

impl<T> DerefMut for MutCow<'_, T> {
    fn deref_mut(&mut self) -> &mut T {
        match self {
            Self::Borrowed(value) => value,
            Self::Owned(value) => value,
        }
    }
}
