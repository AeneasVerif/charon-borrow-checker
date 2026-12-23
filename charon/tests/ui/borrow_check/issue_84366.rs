//@ known-failure
//@ charon-args=--charon-borrow-check --hide-marker-traits
//! Original reproducer from https://github.com/rust-lang/rust/issues/84366.

use std::fmt;
trait Trait {
    type Associated;
}

impl<R, F: Fn() -> R> Trait for F {
    type Associated = R;
}

// Valid given T: 'static, but currently fails on missing box unsizing.
// The soundness bug is in establishing that bound for the closure below.
#[charon::borrow_check(should_pass, does_fail)]
fn static_transfers_to_associated<T: Trait + 'static>(
    _: &T,
    x: T::Associated,
) -> Box<dyn fmt::Display /* + 'static */>
where
    T::Associated: fmt::Display,
{
    Box::new(x) // T::Associated: 'static follows from T: 'static
}

// Correctly fails to prove `closure: 'static`, despite all three rustc modes accepting it.
#[charon::borrow_check(should_fail, does_fail)]
fn make_static_displayable<'a>(s: &'a str) -> Box<dyn fmt::Display> {
    let f = || -> &'a str { "" };
    // problem is: the closure type of `f` is 'static
    static_transfers_to_associated(&f, s)
}

// The caller is valid given make_static_displayable's signature.
#[charon::borrow_check(should_pass, does_pass)]
fn main() {
    let d;
    {
        let x = "Hello World".to_string();
        d = make_static_displayable(&x);
    }
    println!("{}", d);
}
