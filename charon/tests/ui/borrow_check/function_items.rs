//@ charon-args=--charon-borrow-check --hide-marker-traits

pub fn map_drop() { [42].iter().map(drop).count(); }

fn consume<'a>(_: &'a u32) where 'a: 'a {}
pub fn copy_item<'a>(x: &'a u32) {
    let f = consume::<'a>;
    let g = f;
    f(x);
    g(x);
}

fn require_static<T: 'static>(_: T) {}
#[charon::borrow_check(should_fail, does_fail)]
pub fn invalid_instantiation<'a>(x: &'a u32) {
    let f = require_static::<&'a u32>;
    f(x);
}
