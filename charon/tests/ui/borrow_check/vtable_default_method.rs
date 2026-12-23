//@ known-failure
//@ charon-args=--charon-borrow-check

trait Trait<'a> {
    fn default_method(&self) {}

    fn return_argument(&self, value: &'a ()) -> &'a () {
        value
    }
}

impl<'a, T> Trait<'a> for T {}

fn erase<'a, T>(value: &T) -> &dyn Trait<'a> {
    value
}
