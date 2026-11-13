//@ charon-args=--charon-borrow-check --hide-marker-traits

use std::cell::Cell;
struct Foo<'a: 'b, 'b> { x: Cell<&'a u32>, y: Cell<&'b u32> }

#[charon::borrow_check(should_fail, does_fail)]
fn missing_bound<'a, 'b>(x: Cell<&'a u32>, y: Cell<&'b u32>) { let _ = Foo { x, y }; }
fn declared_bound<'a: 'b, 'b>(x: Cell<&'a u32>, y: Cell<&'b u32>) { let _ = Foo { x, y }; }

struct Static<T: 'static>(T);
#[charon::borrow_check(should_fail, does_fail)]
fn missing_type_bound<T>(x: T) { let _ = Static(x); }
fn declared_type_bound<T: 'static>(x: T) { let _ = Static(x); }
