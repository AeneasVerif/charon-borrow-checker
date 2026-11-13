//@ charon-args=--charon-borrow-check --hide-marker-traits

pub enum Void {}

// We do not yet recognize that an empty enum cannot have a value.
#[charon::borrow_check(should_pass, does_fail)]
pub fn empty_match(value: Void) -> ! {
    match value {}
}

// Ordinary divergence and panics are not undefined behavior.
pub fn diverge() -> ! {
    loop {}
}

pub fn call_diverging() -> ! {
    diverge()
}

pub fn panic() {
    panic!()
}

// The overflow intrinsic's unwind edge ends in UndefinedBehavior.
pub fn arithmetic(x: u32) -> u32 {
    x + 1
}
