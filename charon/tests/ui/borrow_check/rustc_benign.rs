//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// Benign extra acceptances from docs/borrow-check-evaluation.md.
// These omit source-level restrictions, while the negative controls still need
// to reject references escaping their actual lifetimes.

#[charon::borrow_check(should_fail, does_fail)]
pub fn binding_mutability() -> u32 {
    let x = 0;
    x = 1;
    x
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn unused_static_annotation() -> u32 {
    let local = 42;
    let r: &'static u32 = &local;
    *r
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn escaping_static_annotation() -> &'static u32 {
    let local = 42;
    let r: &'static u32 = &local;
    r
}

// Parameter annotations constrain later writes through mutable borrows too.
#[charon::borrow_check(should_fail, does_fail)]
fn parameter_borrow<'a, 'b>(mut values: Vec<&'a u32>, value: &'b u32) {
    values.push(value);
}

// In this pre-2024 edition rustc requires an explicit capture of the input's
// lifetime. The translated return type currently contains erased lifetimes.
#[charon::borrow_check(should_fail, does_fail)]
pub fn opaque_capture(x: &u32) -> impl std::fmt::Debug {
    x
}

// Currently rejected because the translated opaque type contains erased lifetimes.
#[charon::borrow_check(should_fail, does_fail)]
pub fn escaping_opaque_capture() {
    let result;
    {
        let local = 1;
        result = opaque_capture(&local);
    }
    println!("{:?}", result);
}
