//@ charon-args=--charon-borrow-check --hide-marker-traits
#![feature(stmt_expr_attributes)]

pub fn delayed_initialization(b: bool) -> u32 {
    let x;
    if b {
        x = 1;
    } else {
        x = 2;
    }
    x
}

pub fn initialized_each_iteration() -> u32 {
    let mut sum = 0;
    let mut i = 0;
    while i < 3 {
        let x;
        x = i;
        sum += x;
        i += 1;
    }
    sum
}

pub fn mutable_binding() -> u32 {
    let mut x = 0;
    x = 1;
    let r = &mut x;
    *r = 2;
    x
}

pub fn immutable_reference_binding(r: &mut u32) {
    *r = 1;
    let s = &mut *r;
    *s = 2;
}

pub fn unique_immutable_capture(r: &mut u32) {
    let mut f = || *r += 1;
    f();
    f();
}

pub fn owned_mutable_capture() -> u32 {
    let mut x = 0;
    let mut f = move || {
        x += 1;
        x
    };
    f()
}

pub fn mutable_box() {
    let mut x = Box::new(0);
    *x = 1;
}

pub fn mutable_box_slice(x: &mut Box<[u32]>) -> &mut [u32] {
    &mut **x
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn assign_after_move() -> Box<u32> {
    let x = Box::new(0);
    let _y = x;
    x = Box::new(1);
    x
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn assign_after_drop() {
    let x = Box::new(0);
    drop(x);
    x = Box::new(1);
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn assign_after_join(b: bool) -> u32 {
    let x;
    if b {
        x = 1;
    }
    x = 2;
    x
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn assign_in_loop(b: bool) {
    let x;
    while b {
        x = 1;
    }
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn borrow_immutable() {
    let x = 0;
    let _r = &mut x;
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn immutable_box() {
    let x = Box::new(0);
    *x = 1;
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn mutable_raw_borrow() {
    let x = 0;
    let _p = &raw mut x;
}
