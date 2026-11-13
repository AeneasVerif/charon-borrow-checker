//@ charon-args=--charon-borrow-check --hide-marker-traits

use std::marker::PhantomData;

struct Marker<'a>(PhantomData<fn(&'a u32) -> &'a u32>);

#[charon::borrow_check(should_fail, does_fail)]
fn marker_field<'a>(mut x: Marker<'static>) -> Marker<'a> {
    x.0 = PhantomData;
    x
}

struct Fields<'a> {
    consume: fn(&'a u32),
    value: &'a u32,
}

fn consume<'a>(_: &'a u32) where 'a: 'a {}

// Updating a field does not change the enclosing type's nominal lifetime.
#[charon::borrow_check(should_fail, does_fail)]
fn ordinary_fields<'a>(mut x: Fields<'static>) -> Fields<'a> {
    x.consume = consume;
    x
}

// A fresh construction at the target type is valid.
fn rebuilt_fields<'a>(x: Fields<'static>) -> Fields<'a> {
    Fields { consume, value: x.value }
}

enum Invariant<'a> {
    Empty,
    Value(*mut &'a u32),
}

#[charon::borrow_check(should_fail, does_fail)]
fn matched_empty<'a>(x: Invariant<'static>) -> Invariant<'a> {
    match x {
        Invariant::Empty => x,
        Invariant::Value(_) => panic!(),
    }
}

fn rebuilt_empty<'a>(x: Invariant<'static>) -> Invariant<'a> {
    match x {
        Invariant::Empty => Invariant::Empty,
        Invariant::Value(_) => panic!(),
    }
}

union Union<'a> {
    consume: fn(&'a u32),
    value: &'a u32,
}

#[charon::borrow_check(should_fail, does_fail)]
fn constructed_union<'a>() -> Union<'static> {
    let x: Union<'a> = Union { value: &42 };
    x
}
