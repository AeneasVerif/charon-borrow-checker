//@ revisions=plain,boxed
//@[plain] rustc-args=--cfg=plain
//@[boxed] rustc-args=--cfg=boxed
//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// NLL and both Polonius modes accept both versions.
pub struct List<T> {
    value: T,
    next: Option<Box<List<T>>>,
}

#[cfg(plain)]
type Cursor<'a, T> = &'a mut List<T>;
#[cfg(boxed)]
type Cursor<'a, T> = Box<&'a mut List<T>>;

#[cfg_attr(boxed, charon::borrow_check(should_pass, does_fail))]
pub fn values<T>(mut list: Cursor<'_, T>) -> Vec<&mut T> {
    let mut result = Vec::new();
    loop {
        result.push(&mut list.value);
        if let Some(next) = list.next.as_mut() {
            #[cfg(plain)]
            {
                list = next;
            }
            #[cfg(boxed)]
            {
                *list = next;
            }
        } else {
            return result;
        }
    }
}
