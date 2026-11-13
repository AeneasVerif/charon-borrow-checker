//@ charon-args=--charon-borrow-check --hide-marker-traits
#![feature(stmt_expr_attributes)]

struct Token;

fn consume(_: Token) {}

fn move_out_twice(token: Token) {
    let _ = (#[charon::borrow_check(should_fail, does_fail)]
    || {
        consume(token);
        consume(token);
    })();
}

// Regression test for https://github.com/AeneasVerif/charon/issues/1040.
fn return_borrowed_upvar(s: &u8) {
    let _ = (|| &*s)();
}

fn call_once<'a, F: FnOnce() -> &'a u32>(f: F) -> &'a u32 {
    f()
}

fn call_mut<'a, F: FnMut() -> &'a u32>(mut f: F) -> &'a u32 {
    f()
}

fn call_shared<'a, F: Fn() -> &'a u32>(f: F) -> &'a u32 {
    f()
}

fn inferred_bounds<'a>(x: &'a u32) -> (&'a u32, &'a u32, &'a u32) {
    (call_once(|| x), call_mut(|| x), call_shared(|| x))
}

fn nested_closures(x: &u32) -> &u32 {
    (|| call_once(|| x))()
}

// The receiver lifetime is method-bound: it cannot become an impl requirement.
fn borrow_owned_capture() {
    let x = 0;
    let _ = (#[charon::borrow_check(should_fail, does_fail)]
    move || &x);
}

// Inferring a closure's requirements must enforce them at the use of its impl.
#[charon::borrow_check(should_fail, does_fail)]
fn escaping_capture() -> &'static u32 {
    let x = 0;
    call_once(|| &x)
}

#[charon::borrow_check(should_fail, does_fail)]
fn escaping_mut_capture() -> &'static u32 {
    let x = 0;
    call_mut(|| &x)
}

#[charon::borrow_check(should_fail, does_fail)]
fn escaping_shared_capture() -> &'static u32 {
    let x = 0;
    call_shared(|| &x)
}

#[charon::borrow_check(should_fail, does_fail)]
fn escaping_direct_call() -> &'static u32 {
    let x = 0;
    (|| &x)()
}

fn call<R>(f: impl FnOnce() -> R) -> R {
    f()
}

fn trait_proof_relates_closure_lifetimes<'a, 'b>(x: &'a u32) -> &'b u32
where
    // Make the lifetimes early-bound
    'a: 'static,
    'b: 'static,
{
    call(|| x)
}
