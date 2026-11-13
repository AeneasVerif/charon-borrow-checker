//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

fn id(x: &u32) -> &u32 {
    x
}

// BC-08: the reified pointer must preserve the relationship between input and output.
// Charon, NLL and both Polonius modes reject the escaping reference.
#[charon::borrow_check(should_fail, does_fail)]
pub fn return_local_via_pointer() -> &'static u32 {
    let local = 5u32;
    let f = id as fn(_) -> _;
    f(&local)
}

// BC-09: preserve the pointer's implied `'b: 'a` bound when copied into a local.
// A valid implementation of `f` can return its second argument. This caller must
// check that argument outlives the result, even if we cannot yet check coercions
// that construct such a higher-ranked pointer in the same crate.
#[charon::borrow_check(should_fail, does_fail)]
pub fn call_pointer_with_implied_bound(f: for<'a, 'b> fn(&'a &'b (), &'b u32) -> &'a u32) -> u32 {
    let r;
    {
        let x = 5;
        r = f(&&(), &x);
    }
    *r
}

// Subtype-FnPtr must prove the source binder's constraints under the target's.
// Merely comparing the input/output types loses the implied `'a: 'x` bound.
// Rustc also accepts this example; it is a discrepancy with the formalism.
#[charon::borrow_check(should_fail, does_fail)]
pub fn coerce_away_implied_bound<'a, 'b>(
    x: &'a u32,
    f: for<'x> fn(&'x &'a (), &'a u32) -> &'x u32,
) -> &'b u32 {
    let g: for<'x> fn(&'x &'static (), &'a u32) -> &'x u32 = f;
    g(&&(), x)
}

// Keeping the binder and its constraints unchanged must remain supported.
pub fn preserve_pointer_binder<'a>(
    f: for<'x> fn(&'x &'a (), &'a u32) -> &'x u32,
) -> for<'x> fn(&'x &'a (), &'a u32) -> &'x u32 {
    f
}

// Exercise input contravariance and output covariance together.
pub fn pointer_variance<'short, 'long: 'short>(
    f: fn(&'short u32) -> &'long u32,
) -> fn(&'long u32) -> &'short u32 {
    f
}

pub struct Callback<T>(T);

pub fn callback_variance<'short, 'long: 'short>(
    f: Callback<fn(&'short u32) -> &'long u32>,
) -> Callback<fn(&'long u32) -> &'short u32> {
    f
}

pub struct Consumer<T>(fn(T));

pub fn consumer_variance<'short, 'long: 'short>(
    f: Consumer<&'short u32>,
) -> Consumer<&'long u32> {
    f
}

pub fn join_consumers<'short, 'long: 'short>(
    flag: bool,
    left: Consumer<&'short u32>,
    right: Consumer<&'long u32>,
) -> Consumer<&'long u32> {
    if flag { left } else { right }
}

// This direction is invalid: the consumer may require a static reference.
#[charon::borrow_check(should_fail, does_fail)]
pub fn cannot_shorten_consumer_input<'a>(f: Consumer<&'static u32>) -> Consumer<&'a u32> {
    f
}

pub struct Producer<T>(fn() -> T);

fn tie_producer<'a>(_: &'a (), f: Producer<&'static u32>) -> Producer<&'a u32> {
    f
}

// Ending the lifetime must discard the folded ADT, not change its argument to Bottom.
pub fn discard_dead_producer(f: Producer<&'static u32>) {
    let _g;
    {
        let anchor = ();
        _g = tie_producer(&anchor, f);
    }
}

pub fn shorten_pointer_output<'a: 'b, 'b>(
    f: for<'x> fn(&'x &'a ()) -> &'a u32,
) -> for<'x> fn(&'x &'a ()) -> &'b u32 {
    f
}

pub fn coerce_bound_when_static<'a: 'static>(
    f: for<'x> fn(&'x &'a (), &'a u32) -> &'x u32,
) -> for<'x> fn(&'x &'static (), &'a u32) -> &'x u32 {
    f
}

pub fn preserve_type_outlives_bound<T>(f: for<'a> fn(&'a T)) -> for<'a> fn(&'a T) {
    f
}

pub fn preserve_nested_pointer_binders<'a>(
    f: for<'b> fn(&'b &'a (), for<'c> fn(&'c &'b ())),
) -> for<'b> fn(&'b &'a (), for<'c> fn(&'c &'b ())) {
    f
}

// The inner pointer's output is related using the outer pointer's bound 'a: 'b.
pub fn shorten_nested_pointer_output<'a>(
    f: for<'b> fn(&'b &'a ()) -> fn() -> &'a u32,
) -> for<'b> fn(&'b &'a ()) -> fn() -> &'b u32 {
    f
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn cannot_escape_nested_pointer_output<'a, 'b>(
    f: for<'c> fn(&'c &'a ()) -> fn() -> &'a u32,
    x: &'a (),
) -> &'b u32 {
    let g: for<'c> fn(&'c &'a ()) -> fn() -> &'c u32 = f;
    g(&x)()
}

// The pointer's bounds imply 'a: 'b within its binder, not in this function's body.
#[charon::borrow_check(should_fail, does_fail)]
pub fn implied_bounds_stay_inside<'a, 'b>(
    x: &'a u32,
    f: for<'c> fn(&'c &'a (), &'b &'c ()),
) -> &'b u32 {
    let _g: for<'c> fn(&'c &'a (), &'b &'c ()) = f;
    x
}

fn tie_output<'a>(_: &'a (), f: fn() -> &'static u32) -> fn() -> &'a u32 {
    f
}

fn accept_output<'a>(_: &'a (), _: fn() -> &'a u32) {}

// Once the output lifetime has ended, subtyping must not make the pointer callable again.
#[charon::borrow_check(should_fail, does_fail)]
pub fn cannot_revive_dead_pointer_output(f: fn() -> &'static u32) {
    let g;
    {
        let anchor = ();
        g = tie_output(&anchor, f);
    }
    accept_output(&(), g);
}

pub fn discard_dead_pointer(f: fn() -> &'static u32) {
    let _g;
    {
        let anchor = ();
        _g = tie_output(&anchor, f);
    }
}
