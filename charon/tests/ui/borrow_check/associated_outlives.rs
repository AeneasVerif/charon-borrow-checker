//@ charon-args=--charon-borrow-check --hide-marker-traits

trait Trait { type Item: 'static; }
fn require_static<T: 'static>(_: T) {}
fn good<T: Trait>(x: T::Item) { require_static(x); }

trait Any { type Item; }
#[charon::borrow_check(should_fail, does_fail)]
fn missing<T: Any>(x: T::Item) { require_static(x); }

trait Borrowed<'a> { type Item: 'a; }
fn require<'a, T: 'a>(_: T, _: &'a ()) {}
fn shorten<'a: 'b, 'b, T: Borrowed<'a>>(x: T::Item, witness: &'b ()) {
    require(x, witness);
}
#[charon::borrow_check(should_fail, does_fail)]
fn extend<'a, T: Borrowed<'a>>(x: T::Item) { require_static(x); }

trait Gat { type Item<'a>: 'a; }
fn gat<'a, T: Gat>(x: T::Item<'a>, witness: &'a ()) { require(x, witness); }
#[charon::borrow_check(should_fail, does_fail)]
fn gat_extend<'a, T: Gat>(x: T::Item<'a>) { require_static(x); }

trait TwoItems { type Static: 'static; type Other; }
#[charon::borrow_check(should_fail, does_fail)]
fn other_item<T: TwoItems>(x: T::Other) { require_static(x); }
