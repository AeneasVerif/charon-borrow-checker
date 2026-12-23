//@ charon-args=--charon-borrow-check --hide-marker-traits

static S: i32 = 42;
#[charon::borrow_check(should_fail, does_fail)]
fn uninitialized() -> i32 {
    let p;
    if false { p = const { &S }; 0 } else { *p }
}
fn initialized() -> i32 {
    let p = const { &S };
    *p
}
fn direct() -> i32 { S }
