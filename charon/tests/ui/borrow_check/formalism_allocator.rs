//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

#![feature(allocator_api)]

use std::alloc::Allocator;

// BC-14: with a pointee override, Box subtyping forgets the allocator argument.
// The returned Box still stores &A, and can use it after the allocator has died.
// Currently rejected earlier because the signature's trait proofs contain erased lifetimes.
#[charon::borrow_check(should_fail, does_fail)]
pub fn extend_allocator<A: Allocator + 'static>(a: &A) -> Box<u32, &'static A> {
    let mut b = Box::new_in(1, a);
    *b = 2;
    b
}

// Control: without a pointee override the allocator lifetimes are related.
// This also currently fails earlier on erased lifetimes in the signature's trait proofs.
#[charon::borrow_check(should_fail, does_fail)]
pub fn without_override<A: Allocator + 'static>(a: &A) -> Box<u32, &'static A> {
    Box::new_in(1, a)
}
