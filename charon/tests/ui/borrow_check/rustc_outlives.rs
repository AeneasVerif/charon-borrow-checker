//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from rustc's UI tests and the follow-up audit.

mod generic_outlives {
    pub(super) fn demand_static<T: 'static>(_: T) {}
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad<T>(x: T) {
        demand_static(x);
    }
}

mod generic_outlives_control {
    pub(super) fn demand_static<T: 'static>(_: T) {}
    pub fn good<T: 'static>(x: T) {
        demand_static(x);
    }
}

mod concrete_outlives_control {
    pub(super) fn demand_static<T: 'static>(_: T) {}
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad(x: &u32) {
        demand_static(x);
    }
    pub fn declared_region_bound<'a: 'static>(x: &'a u32) {
        demand_static(x);
    }
}

fn require<'a, T: 'a>(_: T, _: &'a ()) {}
fn transitive<'a: 'b, 'b, T: 'a>(x: T, witness: &'b ()) {
    require(x, witness);
}
fn implied<'a, T: Copy>(x: &'a T, witness: &'a ()) {
    require(*x, witness);
}
#[charon::borrow_check(should_fail, does_fail)]
fn tuple_missing_bound<T>(x: T) {
    generic_outlives_control::demand_static((x,));
}
fn tuple_declared_bound<T: 'static>(x: T) {
    generic_outlives_control::demand_static((x,));
}

fn local_generic<T>(x: T) {
    let witness = ();
    require(x, &witness);
}

fn constrained_return<'a, T: 'a>(_: T, witness: &'a u32) -> &'a u32 {
    witness
}

#[charon::borrow_check(should_fail, does_fail)]
fn escaping_implicit_bound<'a, T>(x: T, witness: &'a u32) -> &'a u32 {
    constrained_return(x, witness)
}

fn declared_bound_return<'a, T: 'a>(x: T, witness: &'a u32) -> &'a u32 {
    constrained_return(x, witness)
}

struct RequiresOutlives<'a: 'b, 'b>(&'a (), &'b ());
struct Holds<'a, T: 'a>(&'a T);
fn consume_holds<'b>(
    _: Holds<'b, for<'a> fn(&'a ()) -> RequiresOutlives<'a, 'b>>,
) {
}
fn consume_holds_with_outer<'b, 'c>(
    _: Holds<'b, for<'a> fn(&'a ()) -> RequiresOutlives<'a, 'c>>,
) {
}

fn higher_ranked_adt<'b>(
    x: Holds<'b, for<'a> fn(&'a ()) -> RequiresOutlives<'a, 'b>>,
) {
    consume_holds(x);
}

// The callee takes the same type: forwarding it needs no additional outer bound.
#[charon::borrow_check(should_pass, does_pass)]
fn higher_ranked_adt_missing_outer_bound<'b, 'c>(
    x: Holds<'b, for<'a> fn(&'a ()) -> RequiresOutlives<'a, 'c>>,
) {
    consume_holds_with_outer(x);
}

fn higher_ranked_adt_declared_outer_bound<'b, 'c: 'b>(
    x: Holds<'b, for<'a> fn(&'a ()) -> RequiresOutlives<'a, 'c>>,
) {
    consume_holds_with_outer(x);
}

mod projection_normalization {
    trait HasValue {
        type Value;
    }

    fn require_value<'a, T: HasValue>(_: T::Value, _: &'a ())
    where
        T::Value: 'a,
    {
    }

    // The associated type equality proves this once we can normalize the projection.
    fn requires_normalization<'a, T: HasValue<Value = &'a u32>>(
        value: T::Value,
        witness: &'a (),
    ) {
        require_value::<T>(value, witness);
    }
}
