//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// BC-16: moving out and restoring is allowed by the calculus, but MIR drops *r
// before overwriting it. Rustc does not track moves through &mut, so that drop is
// unconditional after drop elaboration. It frees x's buffer before restoration.
// The unconditional drop must reject the moved-out value.
#[charon::borrow_check(should_fail, does_fail)]
pub fn move_and_restore(r: &mut String) {
    let x = *r;
    *r = x;
}
