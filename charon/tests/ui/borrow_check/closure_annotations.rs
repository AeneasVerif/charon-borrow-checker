//@ charon-args=--charon-borrow-check --hide-marker-traits
#![feature(closure_lifetime_binder)]

// Inserting the tupled argument must shift annotations along with their locals.
fn converted_argument() {
    let closure = |x: i32| {
        let _: i64 = x.into();
    };
    closure(0);
}

fn named_lifetime() {
    let closure = for<'a> || -> () {
        let _: &'a bool = &true;
    };
    closure();
}
