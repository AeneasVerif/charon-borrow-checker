//@ charon-args=--charon-borrow-check --hide-marker-traits

// An explicit annotation constrains later writes
#[charon::borrow_check(should_fail, does_fail)]
fn replace_promoted_local() -> u32 {
    let mut p: &'static u32 = &0;
    let x = 1;
    let q = &mut p;
    *q = &x;
    **q
}

fn replace_signature_local<'a>(p: &'a u32) -> u32 {
    let mut p = p;
    let x = 1;
    let q = &mut p;
    *q = &x;
    **q
}

// An argument's promised type, in contrast, must still be restored on return.
#[charon::borrow_check(should_fail, does_fail)]
fn preserve_argument_contract<'a>(p: &mut &'a u32) {
    let x = 1;
    let q = &mut *p;
    *q = &x;
}

fn replace_argument<'a>(p: &mut &'a u32, x: &'a u32) {
    let q = &mut *p;
    *q = x;
}

#[charon::borrow_check(should_fail, does_fail)]
fn replace_static_local() -> usize {
    let mut p: &'static str = "before";
    let x = String::from("after");
    let q = &mut p;
    *q = &x;
    q.len()
}

#[charon::borrow_check(should_pass, does_fail)]
fn replace_inferred_mut_local(p: &'static mut u32) -> u32 {
    let mut p = p;
    let mut x = 1;
    let q = &mut p;
    *q = &mut x;
    **q
}

// Accepted by both Polonius modes. Returning `b` on one branch must not prevent
// ending its loan to use `a` on the other branch.
#[charon::borrow_check(should_pass, does_pass)]
fn branch_sensitive_reborrow(a: &mut u8, choice: bool) -> &mut u8 {
    let b = &mut *a;
    if choice { b } else { a }
}
