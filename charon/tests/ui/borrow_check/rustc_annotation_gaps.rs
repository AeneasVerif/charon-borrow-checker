//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

#![feature(type_ascription)]

// Remaining annotation disagreements from the rustc evaluation. Record the current
// acceptances while keeping rustc's rejection as the desired outcome.

mod uninitialized {
    trait Family {
        type Item<'a>;
    }

    // borrowck/alias-liveness/name-region.rs: the wildcard has its own inferred
    // lifetime, so the argument's implied bound does not prove it well-formed.
    #[charon::borrow_check(should_fail, does_fail)]
    fn wildcard<T: Family>(_: &'static T::Item<'_>) {
        let _: &'static T::Item<'_>;
    }
}

mod diverging_initializer {
    trait Trait {
        type Associated;
    }

    struct Contravariant<'a>([fn(&'a ()); 0]);
    impl<'a> Trait for Contravariant<'a> {
        type Associated = &'a ();
    }

    struct Container<T: Trait>([T; 0]);

    // regions/regions-outlives-projection-container-wc.rs: rustc checks the
    // annotated type's outlives requirements even though the initializer diverges.
    #[charon::borrow_check(should_fail, does_fail)]
    fn wildcard<'a, 'b>() {
        let _: &'a Container<Contravariant<'b>> = loop {};
    }
}

// nll/user-annotations/issue-54124.rs: we fail to translate the annotation on the closure which is
// why we accept this code but shouldn't.
#[charon::borrow_check(should_fail, does_pass)]
fn closure_parameter<'a>() {
    let _: fn(&()) = |_: &'a ()| {};
}

struct StaticField {
    reference: &'static u32,
}

// nll/issue-46036.rs: rustc treats infinite loops specially by adding something like a `if false
// { unwind }` edge, which gets lost before MIR elaborated. It's sound to accept this since nothing
// can observe this incorrectly constructed value.
#[charon::borrow_check(should_fail, does_pass)]
fn static_borrow_before_loop() {
    let local = 3;
    let _value = StaticField { reference: &local };
    loop {}
}

type Coupled<T> = (T, T);

// nll/user-annotations/issue-57731-ascibed-coupled-types.rs: we misinterpret type annotations and
// don't take into account the coupling between the locals here.
#[charon::borrow_check(should_fail, does_pass)]
fn coupled_ascription<'a>(short: &'a u32, long: &'static u32) -> &'static u32 {
    let (first, _second) = type_ascribe!((long, short), Coupled<_>);
    first
}

// Same as above
#[charon::borrow_check(should_fail, does_pass)]
fn coupled_cast<'a>(short: &'a u32, long: &'static u32) -> &'static u32 {
    let (first, _second) = (long, short) as Coupled<_>;
    first
}
