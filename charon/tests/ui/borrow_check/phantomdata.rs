//@ charon-args=--charon-borrow-check --hide-marker-traits
use std::marker::PhantomData;

struct Invariant<'a>(PhantomData<*mut &'a u32>);

#[charon::borrow_check(should_fail, does_fail)]
fn unchanged<'a>(x: Invariant<'static>) -> Invariant<'a> {
    x
}

// Replacing the marker must still respect the enclosing type's annotation.
#[charon::borrow_check(should_fail, does_fail)]
fn replaced_marker<'a>(mut x: Invariant<'static>) -> Invariant<'a> {
    x.0 = PhantomData;
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn annotated_marker<'a>() -> PhantomData<*mut &'static u32> {
    let marker: PhantomData<*mut &'a u32> = PhantomData;
    marker
}
