//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// The calculus permits this, but moving the parent invalidates the child in Rust.
// Unlike working_examples::doc_1_10_move_reborrow, write through the child before
// moving its parent. NLL, both Polonius modes, and Miri reject this.
#[charon::borrow_check(should_fail, does_fail)]
pub fn move_parent_after_child_write(p0: &mut u32) -> &mut u32 {
    let p1 = &mut *p0;
    *p1 = 1;
    let p2 = p0;
    *p1 = 2;
    p2
}
