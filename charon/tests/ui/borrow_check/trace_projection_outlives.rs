//@ charon-args=--charon-borrow-check
#![allow(dropping_references)]

trait Family<'a> {
    type Output;
}

fn borrow_static<'a, T: 'a>() -> &'a () {
    &()
}

#[charon::borrow_check(should_pass, does_fail)]
fn projection_body<T: for<'a> Family<'a>>() {
    let x = borrow_static::<T::Output>();
    drop(x);
}
