//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from rustc's UI tests and the follow-up audit.

mod generic_uninitialized {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad<T>() -> T {
        let x: T;
        x
    }
}

mod uninit_return {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() -> u32 {
        let x: u32;
        x
    }
}

mod uninit_binary {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() -> u32 {
        let x: u32;
        x + 1
    }
}

mod uninit_branch {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() -> u32 {
        let x: bool;
        if x { 1 } else { 2 }
    }
}

mod uninit_borrow {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() -> u32 {
        let x: u32;
        let r = &x;
        *r
    }
}

mod noncopy_uninitialized {
    pub struct S(u32);
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() -> S {
        let x: S;
        x
    }
}

fn initialized<T>(x: T) -> T {
    let y;
    y = x;
    y
}
fn initialize_in_loop(mut n: u32) {
    while n > 0 {
        let x;
        x = 1;
        let _y = x;
        n -= 1;
    }
}
