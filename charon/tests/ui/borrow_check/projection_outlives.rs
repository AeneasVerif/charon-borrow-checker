//@ charon-args=--charon-borrow-check --hide-marker-traits

trait HasItem { type Item; }
fn require<'a, T: 'a>(_: T, witness: &'a ()) -> &'a () { witness }
fn require_for_all<T>(_: T) where for<'a> T: 'a {}

fn from_self<'a, T: HasItem + 'a>(x: T::Item, witness: &'a ()) -> &'a () {
    require(x, witness)
}

fn nested<'a, T: HasItem + 'a>(x: <T::Item as HasItem>::Item, witness: &'a ()) -> &'a ()
where T::Item: HasItem {
    require(x, witness)
}

// The scoped prover cannot yet use the outer projection bound for a locally bound lifetime.
#[charon::borrow_check(should_pass, does_fail)]
fn under_binder<T: HasItem + 'static>(x: T::Item) {
    require_for_all(x);
}

#[charon::borrow_check(should_fail, does_fail)]
fn under_binder_missing<T: HasItem>(x: T::Item) {
    require_for_all(x);
}

trait WithArg<T> { type Item; }
fn repeated<'a, T: WithArg<T> + 'a>(x: <T as WithArg<T>>::Item, witness: &'a ()) -> &'a () {
    require(x, witness)
}

fn static_arg<'a, T: WithArg<()> + 'a>(x: <T as WithArg<()>>::Item, witness: &'a ()) -> &'a () {
    require(x, witness)
}

#[charon::borrow_check(should_fail, does_fail)]
fn missing_self<'a, T: HasItem>(x: T::Item, witness: &'a ()) -> &'a () {
    require(x, witness)
}

#[charon::borrow_check(should_fail, does_fail)]
fn missing_arg<'a, T: WithArg<U> + 'a, U>(x: <T as WithArg<U>>::Item, witness: &'a ()) -> &'a () {
    require(x, witness)
}

// Even when both components outlive 'a, their intersection is not represented yet.
#[charon::borrow_check(should_pass, does_fail)]
fn intersection<'a, T: WithArg<U> + 'a, U: 'a>(x: <T as WithArg<U>>::Item, witness: &'a ()) -> &'a () {
    require(x, witness)
}

trait Gat { type Item<'a>; }
#[charon::borrow_check(should_fail, does_fail)]
fn missing_gat_arg<'a, 'b, T: Gat + 'a>(x: T::Item<'b>, witness: &'a ()) -> &'a () {
    require(x, witness)
}

trait LifetimeArg<'a> { type Item; }
#[charon::borrow_check(should_fail, does_fail)]
fn missing_trait_arg<'a, 'b, T: LifetimeArg<'b> + 'a>(x: T::Item, witness: &'a ()) -> &'a () {
    require(x, witness)
}

#[charon::borrow_check(should_fail, does_fail)]
fn not_reversed<'a, T: HasItem>(x: T, _: &'a T::Item, witness: &'a ()) -> &'a () {
    require(x, witness)
}
