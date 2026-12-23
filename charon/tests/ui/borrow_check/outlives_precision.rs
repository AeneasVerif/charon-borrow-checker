//@ charon-args=--charon-borrow-check --hide-marker-traits

fn needs_static<T: 'static>(_: T) {}

mod function_items {
    use super::needs_static;

    fn capture<'a: 'a>() {}

    // From rustc's lifetimes/issue-70917-lifetimes-in-fn-def.rs.
    #[charon::borrow_check(should_pass, does_pass)]
    fn function_item<'a>() {
        needs_static(capture::<'a>);
    }

    fn function_pointer<'a>() {
        needs_static(capture::<'a> as fn());
    }

    #[charon::borrow_check(should_fail, does_fail)]
    fn function_pointer_with_free_region<'a>(f: fn() -> &'a ()) {
        needs_static(f);
    }
}

mod projections {
    use super::needs_static;

    trait Associated {
        type Output;
    }

    fn direct<T: Associated>(x: T::Output)
    where
        T::Output: 'static,
    {
        needs_static(x);
    }

    fn wrapped<T: Associated>(x: Option<T::Output>)
    where
        T::Output: 'static,
    {
        needs_static(x);
    }

    #[charon::borrow_check(should_fail, does_fail)]
    fn missing_bound<T: Associated>(x: Option<T::Output>) {
        needs_static(x);
    }

    #[charon::borrow_check(should_fail, does_fail)]
    fn does_not_imply_argument_bound<T: Associated>(x: T)
    where
        T::Output: 'static,
    {
        needs_static(x);
    }
}

mod constants {
    const UNIT: &() = &();
    fn separate_constant<'a, T: 'a>() -> &'a () {
        UNIT
    }

    // The promoted constant inherits `T: 'a`, but its value is a static reference.
    fn promoted_static<'a, T: 'a>() -> &'static () {
        &()
    }
}

mod gat_bounds {
    trait Gat {
        type Assoc<'a, 'b>
        where
            'b: 'a;
    }

    // From rustc's generic-associated-types/issue-87748.rs.
    fn implied<'a, 'b, T: Gat>(_: T::Assoc<'a, 'b>, x: &'b ()) -> &'a () {
        x
    }

    fn explicit<'a, 'b: 'a, T: Gat>(_: T::Assoc<'a, 'b>, x: &'b ()) -> &'a () {
        x
    }

    #[charon::borrow_check(should_fail, does_fail)]
    fn no_witness<'a, 'b, T: Gat>(x: &'b ()) -> &'a () {
        x
    }

    fn under_binder<'a, T: Gat>(f: for<'b> fn(T::Assoc<'a, 'b>)) {
        let _ = f;
    }

    trait GatWithProjection {
        type Output;
        type Assoc<'a>
        where
            Self::Output: 'a;

        fn check<'a>(_: Self::Assoc<'a>) {}
    }
}

mod impl_headers {
    trait Method<'a> {
        fn check<U>();
    }

    fn needs_outlives<'a, T: 'a, U>() {}

    // From rustc's borrowck/implied-bound-from-impl-header.rs. The method's own
    // parameter must stay distinct from the impl's type parameter.
    impl<'a, T> Method<'a> for &'a T {
        fn check<U>() {
            needs_outlives::<'a, T, U>();
        }
    }

    impl<'a, T> Method<'a> for Option<T> {
        #[charon::borrow_check(should_fail, does_fail)]
        fn check<U>() {
            needs_outlives::<'a, T, U>();
        }
    }
}
