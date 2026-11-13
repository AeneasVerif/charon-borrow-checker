//@ known-failure
//@ charon-args=--charon-borrow-check

trait Trait {}

impl<T> Trait for T {}

fn erase<T>(value: &T) -> &dyn Trait {
    value
}
