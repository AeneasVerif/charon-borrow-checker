//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

#![feature(allocator_api)]
use std::alloc::Global;
#[charon::borrow_check(should_fail, does_fail)]
fn extend(a: &Global) -> &'static Global {
    let mut b = Box::new_in(1, a);
    *b = 2;
    *Box::allocator(&b)
}
fn keep<'a>(a: &'a Global) -> &'a Global {
    let mut b = Box::new_in(1, a);
    *b = 2;
    *Box::allocator(&b)
}
