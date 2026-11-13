//@ charon-args=--charon-borrow-check --hide-marker-traits

// Higher-ranked reproducer from https://github.com/rust-lang/rust/issues/25860.
// Currently rejected because higher-ranked outlives predicates are unsupported.
// All three rustc modes accept this unsound lifetime extension; keep should_fail.

static UNIT: &'static &'static () = &&();

fn foo<'a, 'b, T>(_: &'a &'b (), v: &'b T, _: &()) -> &'a T {
    v
}

#[charon::borrow_check(should_fail, does_fail)]
fn bad<'a, T>(x: &'a T) -> &'static T {
    let f: for<'b> fn(_, &'a T, &'b ()) -> &'static T = foo;
    f(UNIT, x, &())
}

fn main() {}
