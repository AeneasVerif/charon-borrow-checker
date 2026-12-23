//@ charon-args=--charon-borrow-check --hide-marker-traits

#[charon::borrow_check(should_fail, does_fail)]
fn assign() -> i32 {
    let mut a = 0;
    let mut s = (&mut a, 1);
    s = (&mut s.1, 2);
    s.1
}
fn pair(x: &mut i32, y: i32) -> (&mut i32, i32) {
    (x, y)
}
#[charon::borrow_check(should_fail, does_fail)]
fn call() -> i32 {
    let mut a = 0;
    let mut s = (&mut a, 1);
    s = pair(&mut s.1, 2);
    s.1
}
fn independent() -> i32 {
    let mut a = 0;
    let mut b = 1;
    let mut s = (&mut a, 1);
    s = pair(&mut b, 2);
    s.1
}
