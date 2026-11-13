//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

#[derive(Clone)]
pub struct Value<'a>(&'a u32);

impl Copy for Value<'static> {}

#[charon::borrow_check(should_fail, does_fail)]
pub fn copy<'a>(value: Value<'a>) -> (Value<'a>, Value<'a>) {
    (value, value)
}

pub fn copy_static(value: Value<'static>) -> (Value<'static>, Value<'static>) {
    (value, value)
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn copy_field<'a>(pair: (Value<'a>,)) -> (Value<'a>, Value<'a>) {
    (pair.0, pair.0)
}
