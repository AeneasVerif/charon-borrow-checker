//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reduced from or-patterns/basic-switchint.rs. All three rustc borrow checkers
// accept. Borrow-checking must enable reconstruct-matches, which removes the
// discriminant_value calls before their signatures need normalization.
#[derive(PartialEq)]
pub enum E {
    A(u32),
    B,
}
