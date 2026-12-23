//@ charon-args=--charon-borrow-check --hide-marker-traits

#![feature(impl_trait_in_bindings)]

fn contravariant_ascription<'a>(f: fn(&'a u32), x: &'a u32) {
    let _: fn(&'static u32) = f;
    f(x);
    let h: fn(&'static u32) = f;
    h(&0);
    f(x);
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_widen_unnamed_function_domain<'a>(f: fn(&'static u32)) {
    let _: fn(&'a u32) = f;
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_extend_reference<'a>(x: &'a u32) -> &'static u32 {
    let x: &'static u32 = x;
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_widen_function_domain<'a>(f: fn(&'static u32)) -> fn(&'a u32) {
    let f: fn(&'a u32) = f;
    f
}

struct Pointer<'a>(*const &'a u8);

fn compare_addresses<'a>(x: &Pointer<'a>, y: &Pointer<'a>) -> bool {
    (x as *const _) == (y as *const _)
}

// An ascription must constrain the value even when it never escapes the function.
#[charon::borrow_check(should_fail, does_fail)]
fn unused_static_annotation() {
    let local = 0;
    let _reference: &'static u32 = &local;
}

#[charon::borrow_check(should_fail, does_fail)]
fn named_lifetime_annotation<'a>(_: &'a u32) {
    let local = 0;
    let _reference: &'a u32 = &local;
}

// The binding's declared type need not be a subtype of the value's refinement.
#[charon::borrow_check(should_pass, does_pass)]
fn known_variant_annotation() {
    let _none: Option<&u32> = None;
}

fn annotated_partial_move() {
    let mut pair: (Box<u32>, Box<u32>) = (Box::new(1), Box::new(2));
    let first = pair.0;
    pair.1 = Box::new(3);
    let second = pair.1;
    drop((first, second));
}

fn annotated_conditional_move(take: bool) {
    let value: Box<u32> = Box::new(1);
    if take {
        drop(value);
    }
}

fn annotated_field_loan() {
    let mut pair: (u32, u32) = (1, 2);
    let first = &mut pair.0;
    pair.1 = 3;
    *first += 1;
}

fn annotated_variant() {
    let mut value: Option<u32> = Some(0);
    if let Some(ref mut field) = value {
        *field = 1;
    }
}

// Because we allow the current type of mutable references to differ from their promised type, we
// allow this temporarily wrong assignment. Sound in our model.
#[charon::borrow_check(should_fail, does_pass)]
fn assignment_through_alias() {
    let mut reference: &'static u32 = &0;
    let local = 1;
    let alias = &mut reference;
    *alias = &local;
    *alias = &0;
}

#[charon::borrow_check(should_fail, does_fail)]
fn opaque_outlives_annotation() {
    let local = 0;
    let _reference: impl Copy + 'static = &local;
}

trait StaticOnly {}
impl StaticOnly for &'static u32 {}

#[charon::borrow_check(should_fail, does_fail)]
fn opaque_trait_assignment() {
    let mut reference: impl StaticOnly = &0;
    let local = 1;
    reference = &local;
    let _ = reference;
}

// Infer a common declared lifetime, rather than keeping the first value's 'static lifetime.
fn inferred_common_lifetime<'a>(long: &'static u32, short: &'a u32) -> &'a u32 {
    let mut reference = long;
    std::hint::black_box(reference);
    reference = short;
    reference
}

// Reusing a declared lifetime must not keep a previous loan alive.
fn successive_borrows_in_loop(mut count: u32) -> u32 {
    let mut value = 0;
    let mut reference = &value;
    while count != 0 {
        std::hint::black_box(reference);
        value += 1;
        reference = &value;
        count -= 1;
    }
    *reference
}
