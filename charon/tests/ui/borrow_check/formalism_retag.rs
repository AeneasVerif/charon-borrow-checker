//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// BC-12: the calculus permits this, but Rust retagging compatibility needs justification.
// Unlike working_examples::doc_1_10_move_reborrow, write through the child before
// moving its parent: the report says this also conflicts with Tree Borrows.
// Charon accepts, NLL and both Polonius modes reject. No Miri claim is tested here.
#[charon::borrow_check(should_fail, does_pass)]
pub fn move_parent_after_child_write(p0: &mut u32) -> &mut u32 {
    let p1 = &mut *p0;
    *p1 = 1;
    let p2 = p0;
    *p1 = 2;
    p2
}
