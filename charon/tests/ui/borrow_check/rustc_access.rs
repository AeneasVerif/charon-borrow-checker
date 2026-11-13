//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from rustc's UI tests and the follow-up audit.

mod write_shared {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad(x: &u32) {
        *x = 1;
    }
}

mod borrow_mut_from_shared {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad(x: &u32) -> &mut u32 {
        &mut *x
    }
}

mod write_nested_shared {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad(x: &&mut u32) {
        **x = 1;
    }
}

fn write_mut(x: &mut u32) {
    *x = 1;
}

fn read_shared(x: &u32) -> u32 {
    *x
}

unsafe fn write_raw(x: &*mut u32) {
    unsafe {
        **x = 1;
    }
}

#[charon::borrow_check(should_fail, does_fail)]
fn write_borrowed_aggregate() -> u32 {
    let mut x = (1, 2);
    let r = &x;
    x.0 = 3;
    r.0
}

#[charon::borrow_check(should_fail, does_fail)]
fn borrow_borrowed_aggregate() -> u32 {
    let mut x = (1, 2);
    let r = &x;
    let m = &mut x.0;
    *m = 3;
    r.0
}

fn read_borrowed_aggregate() -> u32 {
    let x = (1, 2);
    let r = &x;
    x.0 + r.0
}
