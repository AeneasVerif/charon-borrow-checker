//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// Unwanted rejections from docs/borrow-check-precision-report.md. Rustc accepts these
// with NLL and both Polonius modes, except the guarded reborrow (Polonius only).

#[charon::borrow_check(should_pass, does_pass)]
pub fn map_known_none<'a>() {
    let x: Option<&'a u8> = None;
    let _ = x.map(|&ref v| v);
}

#[charon::borrow_check(should_pass, does_pass)]
pub fn call_dyn_fn<T>(x: T, f: &dyn Fn(T)) {
    f(x)
}

// Borrowing the promoted constant for 'a must not require T: 'static.
#[charon::borrow_check(should_pass, does_pass)]
pub fn promoted_generic_bound<'a, T: 'a>() -> &'a () {
    &()
}

pub enum Tree<'a> {
    Leaf,
    Branch(&'a mut Tree<'a>, u32),
}

#[charon::borrow_check(should_pass, does_fail)]
pub fn guarded_reborrow<'a, 'b>(tree: &'b mut Tree<'a>, key: u32) -> &'b mut Tree<'a> {
    match tree {
        Tree::Branch(child, value) if *value > key => guarded_reborrow(child, key),
        other => other,
    }
}
