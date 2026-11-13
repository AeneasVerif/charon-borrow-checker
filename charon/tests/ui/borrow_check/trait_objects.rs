//@ charon-args=--charon-borrow-check --hide-marker-traits

use std::fmt::Debug;

pub fn identity(x: &dyn Debug) -> &dyn Debug { x }

pub fn shorten<'a: 'b, 'b>(x: &'a (dyn Debug + 'a)) -> &'b (dyn Debug + 'b) { x }

#[charon::borrow_check(should_fail, does_fail)]
pub fn extend<'a>(x: &'a (dyn Debug + 'a)) -> &'a (dyn Debug + 'static) { x }

pub fn mutable_identity(x: &mut dyn Debug) -> &mut dyn Debug { x }

pub fn choose<'a>(x: &'a dyn Debug, y: &'a dyn Debug, c: bool) -> &'a dyn Debug {
    let chosen = if c { x } else { y };
    chosen
}

pub fn iterator_identity<'a>(x: &'a dyn Iterator<Item = &'a u32>) -> &'a dyn Iterator<Item = &'a u32> { x }

#[charon::borrow_check(should_fail, does_fail)]
pub fn invariant_item<'a: 'b, 'b>(x: &'b dyn Iterator<Item = &'a u32>) -> &'b dyn Iterator<Item = &'b u32> { x }

trait Trait<'a> {}
#[charon::borrow_check(should_fail, does_fail)]
fn invariant_argument<'a: 'b, 'b>(x: &'b dyn Trait<'a>) -> &'b dyn Trait<'b> { x }

pub fn concrete(x: &u32) -> &dyn Debug { x }
pub fn concrete_mut(x: &mut u32) -> &mut dyn Debug { x }
#[charon::borrow_check(should_fail, does_fail)]
pub fn hide_borrow<'a, 'b>(x: &'a &'b u32) -> &'a (dyn Debug + 'static) { x }

pub fn repeat<'a>(mut x: &'a dyn Debug, y: &'a dyn Debug, mut n: u32) -> &'a dyn Debug {
    while n > 0 { x = y; n -= 1; }
    x
}

pub fn equivalent_item<'a: 'b, 'b: 'a>(x: &'b dyn Iterator<Item = &'a u32>) -> &'b dyn Iterator<Item = &'b u32> { x }

// Function pointer inputs reverse the comparison, including the nested dyn bounds.
pub fn lengthen_pointer_input<'a: 'b, 'b>(
    f: fn(Box<dyn Debug + 'b>),
) -> fn(Box<dyn Debug + 'a>) {
    f
}

pub fn shorten_pointer_output<'a: 'b, 'b>(
    f: fn() -> Box<dyn Debug + 'a>,
) -> fn() -> Box<dyn Debug + 'b> {
    f
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn cannot_shorten_pointer_input<'a>(
    f: fn(Box<dyn Debug + 'static>),
) -> fn(Box<dyn Debug + 'a>) {
    f
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn cannot_lengthen_pointer_output<'a>(
    f: fn() -> Box<dyn Debug + 'a>,
) -> fn() -> Box<dyn Debug + 'static> {
    f
}
