//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// Representatives of the benign families in docs/borrow-check-evaluation-results.tsv.
// rustc_benign.rs covers binding mutability and simple local lifetime annotations.

// nll/issue-61424.rs: only the unused_mut lint rejects this body.
#[deny(unused_mut)]
#[charon::borrow_check(should_pass, does_pass)]
pub fn lint_only() {
    let mut x;
    x = String::new();
    drop(x);
}

// match/issue-74050-end-span.rs: the reference is discarded before its referent dies.
#[charon::borrow_check(should_pass, does_fail)]
pub fn discarded_reference() {
    let _arg = {
        let arg = String::from("hello");
        arg.as_str()
    };
}

// regions/regions-free-region-ordering-caller.rs: None carries no borrowed payload.
#[charon::borrow_check(should_fail, does_fail)]
pub fn absent_payload<'a, 'b>(_: &'a usize, _: &'b usize) {
    let _: Option<&'b &'a usize> = None;
}

// nll/ty-outlives/wf-unreachable.rs: the annotated value is never constructed.
#[charon::borrow_check(should_fail, does_fail)]
pub fn unreachable_annotation<'a>() {
    return;
    let _: &'static &'a () = &&();
}

mod normalized_annotation {
    trait Output {
        type Out;
    }
    impl Output for () {
        type Out = &'static u32;
    }

    // nll/user-annotations/normalization.rs: normalization exposes an unused 'static annotation.
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn local() {
        let value = 22;
        let _: <() as Output>::Out = &value;
    }
}

struct Wrapped<T>(T);

// regions/regions-variance-invariant-use-covariant.rs: the owned value is only
// discarded; its actual references are never used at the annotated static type.
#[charon::borrow_check(should_fail, does_fail)]
fn unused_invariant_coercion<'a>(value: Wrapped<&'a mut &'a u32>) {
    let _: Wrapped<&'static mut &'static u32> = value;
}

// nll/user-annotations/adt-tuple-struct-calls.rs: the constructor's annotated
// lifetime is unnecessary for constructing and discarding this owned value.
#[charon::borrow_check(should_fail, does_fail)]
pub fn constructor_annotation() {
    let value = 66;
    let constructor = Wrapped::<&'static u32>;
    constructor(&value);
}

// nll/user-annotations/promoted-annotation.rs: a promoted function item has the
// same unnecessary lifetime annotation; its argument does not escape.
#[charon::borrow_check(should_fail, does_fail)]
pub fn promoted_function_annotation<'a>() {
    let value = 0;
    let function = &drop::<&'a i32>;
    function(&value);
}

mod generic_annotation {
    fn require_static<T: 'static>() {}

    // regions/regions-bounded-by-trait-requiring-static.rs: the explicit lifetime
    // occurs only in a type argument. No value ties the instantiation to 'a, so
    // the checker can instantiate T with &'static u32 and satisfy the bound.
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn unused_type_argument<'a>() {
        require_static::<&'a u32>();
    }
}

type Coupled<T> = (T, T);

// nll/user-annotations/issue-55748-pat-types-constrain-bindings.rs:
// Another case of mishandling coupled annotations in our checker.
#[charon::borrow_check(should_fail, does_pass)]
pub fn coupled_annotation<'a>(short: &'a u32, long: &'static u32) -> &'static u32 {
    let (first, _second): Coupled<&u32> = (long, short);
    first
}

// nll/relate_tys/var-appears-twice.rs: an unused annotation need not equate the
// lifetimes of the two actual references stored inside this Cell.
#[charon::borrow_check(should_fail, does_fail)]
pub fn unused_invariant_annotation<'a>(short: &'a u32, long: &'static u32) {
    let value: std::cell::Cell<(&'static u32, &'a u32)> = std::cell::Cell::new((long, short));
    let _: std::cell::Cell<Coupled<_>> = value;
}

mod bounded_copy {
    #[derive(Clone)]
    struct Value<'a>(&'a u32);
    impl Copy for Value<'static> {}

    // nll/do-not-ignore-lifetime-bounds-in-copy{,-proj}.rs: the payload is a shared
    // reference, so duplicating it locally is safe despite the restrictive Copy impl.
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn copy_payload() {
        let value = 2;
        let pair = (Value(&value),);
        drop(pair.0);
        drop(pair.0);
    }
}

mod constants {
    trait Mirror {
        type Me;
    }
    impl<T> Mirror for T {
        type Me = T;
    }
    trait Constant<'a> {
        const VALUE: <&'a u32 as Mirror>::Me;
    }
    impl<'a> Constant<'a> for () {
        const VALUE: &'a u32 = &22;
    }

    // nll/issue-55401.rs: another case of mishandling annotations in our checker.
    #[charon::borrow_check(should_fail, does_pass)]
    pub fn promoted<'a>(_: &'a u32) -> &'static u32 {
        let (ref value, _): (&'a u32, u32) = (&22, 44);
        *value
    }

    // nll/user-annotations/constant-in-expr-normalize.rs: the associated constant
    // also has actual static provenance, including through a normalized projection.
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn associated<'a>(_: &'a u32) -> &'static u32 {
        <() as Constant<'a>>::VALUE
    }

    // nll/issue-57280-1-flipped.rs: the pattern must match the parameter's annotated type.
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn pattern<'a>(value: &'static u32) {
        match value {
            <() as Constant<'a>>::VALUE => {}
            &_ => {}
        }
    }

    struct Marker<'a>(&'a ());
    trait Number {
        const VALUE: i32;
    }
    impl Number for Marker<'static> {
        const VALUE: i32 = 10;
    }

    // nll/issue-58299.rs: the lifetime disappears when the constant normalizes to 10.
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn normalized_pattern<'a>(value: i32) {
        match value {
            Marker::<'a>::VALUE..=Marker::<'static>::VALUE => (),
            _ => (),
        }
    }
}

mod trait_signature {
    trait Context {}
    trait Use<C: ?Sized> {
        fn use_context(&self, context: &C);
    }
    struct User;
    fn require_static(_: &(dyn Context + 'static)) {}

    impl Use<dyn Context> for User {
        // nll/issue-54779-anon-static-lifetime.rs: Charon translates the impl method using the
        // method of the trait decl, which gives it a more precise signature than written, and this
        // borrow-checks. The difference is between `&'a dyn Context + 'static` (the decl
        // signature) and `&'a dyn Context + 'a` (the impl signature).
        #[charon::borrow_check(should_fail, does_pass)]
        fn use_context(&self, context: &dyn Context) {
            require_static(context);
        }
    }

    #[charon::borrow_check(should_fail, does_fail)]
    fn nonstatic_caller<'a>(context: &(dyn Context + 'a)) {
        User.use_context(context);
    }
}
