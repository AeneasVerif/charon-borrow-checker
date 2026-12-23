//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// F-01: subtyping must preserve the lifetime of the value stored at an array index.
#[charon::borrow_check(should_fail, does_fail)]
pub fn leak_through_array<'a>(x: &'a u32) -> &'static u32 {
    let mut a = [&0];
    a[0] = x;
    a[0]
}

pub fn read_through_array<'a>(x: &'a u32) -> &'a u32 {
    let mut a = [&0];
    a[0] = x;
    a[0]
}

// F-02: reconstruct the Box dereference even when the MIR pointer's pointee
// lifetimes differ. Leaving a transmute here bypasses borrow-checking.
#[charon::borrow_check(should_fail, does_fail)]
pub fn leak_through_box<'a>(x: &'a u32) -> &'static u32 {
    let b = Box::new(x);
    *b
}

pub fn read_through_box<'a>(x: &'a u32) -> &'a u32 {
    let b = Box::new(x);
    *b
}

pub trait Get {
    fn get<'a, 'b>(_: &'a &'b (), x: &'b u32) -> &'a u32 {
        x
    }
}

impl Get for () {}

// F-06: a generic trait-method call must prove the implied 'b: 'a bound that
// the default method's body assumes.
#[charon::borrow_check(should_fail, does_fail)]
pub fn leak_through_trait_method<'a, T: Get>(x: &'a u32) -> &'static u32 {
    T::get(&&(), x)
}

pub fn read_through_trait_method<'a, T: Get>(x: &'a u32) -> &'a u32 {
    T::get(&&(), x)
}

// A call resolved to the concrete function already checks the implied bound.
#[charon::borrow_check(should_fail, does_fail)]
pub fn cannot_leak_through_resolved_method<'a>(x: &'a u32) -> &'static u32 {
    <() as Get>::get(&&(), x)
}

pub trait GetOuter<'a, 'b> {
    fn get(_: &'a &'b (), x: &'b u32) -> &'a u32 {
        x
    }
}

// The bound belongs to the method even though both lifetimes come from the trait.
// Implementing the trait itself does not require 'b: 'a.
impl<'a, 'b> GetOuter<'a, 'b> for () {}

#[charon::borrow_check(should_fail, does_fail)]
pub fn leak_through_outer_trait_bound<'a, T: GetOuter<'static, 'a>>(x: &'a u32) -> &'static u32 {
    T::get(&&(), x)
}

pub fn use_outer_trait_bound<'a>(x: &'a u32) {
    // No call to `get`: this bound does not impose an outlives relationship.
    fn accept_outer<'a, T: GetOuter<'static, 'a>>(_: &'a u32) {}
    accept_outer::<()>(x);
}
