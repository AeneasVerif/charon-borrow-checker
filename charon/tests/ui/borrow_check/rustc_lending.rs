//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reduced from nll/polonius/lending-iterator-sanity-checks.rs.
pub trait Lending {
    type Item<'a>
    where
        Self: 'a;
    fn next(&mut self) -> Self::Item<'_>;
}

// Invalid: ending the first receiver loan must invalidate the associated-type
// value too, so it cannot be used after the second call.
#[charon::borrow_check(should_fail, does_fail)]
pub fn pair<T: Lending>(x: &mut T) -> (T::Item<'_>, T::Item<'_>) {
    let a = x.next();
    let b = x.next();
    (a, b)
}

// Valid: the first result is consumed before borrowing the receiver again.
pub fn sequential<T: Lending>(x: &mut T) -> T::Item<'_> {
    drop(x.next());
    x.next()
}

// Valid: ending an unrelated borrow must not invalidate the returned item.
pub fn unrelated<'a, T: Lending>(x: &'a mut T, y: &mut u32) -> T::Item<'a> {
    let item = x.next();
    let r = &mut *y;
    *r = 1;
    *y = 2;
    item
}

pub trait CopyLending {
    type Item<'a>: Copy
    where
        Self: 'a;
    fn next(&mut self) -> Self::Item<'_>;
}

// Invalid even when Item has no destructor: it may be a shared reference into x.
#[charon::borrow_check(should_fail, does_fail)]
pub fn copy_pair<T: CopyLending>(x: &mut T) -> (T::Item<'_>, T::Item<'_>) {
    let a = x.next();
    let b = x.next();
    (a, b)
}
