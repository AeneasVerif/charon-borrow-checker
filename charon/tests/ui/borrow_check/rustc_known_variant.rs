//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reduced from pattern/bindings-after-at/borrowck-pat-by-copy-bindings-in-at.rs.
// Borrow-checking must enable reconstruct-matches to eliminate the impossible
// Some branch. All three rustc borrow checkers accept.
pub fn known_none() -> u32 {
    match None::<&u32> {
        Some(r) => *r,
        None => 0,
    }
}
