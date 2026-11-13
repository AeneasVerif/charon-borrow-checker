//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reduced from borrowck/borrowck-closures-two-imm.rs. All three rustc borrow
// checkers accept this. The shared cleanup block requires an unused, moved-out
// boolean temporary to be initialized on one of its incoming paths.
pub fn two_assertions(x: u32) {
    assert_eq!(x, 0);
    assert_eq!(x, 0);
}
