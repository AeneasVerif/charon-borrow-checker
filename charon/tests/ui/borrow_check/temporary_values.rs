//@ charon-args=--charon-borrow-check --hide-marker-traits

#[charon::borrow_check(should_fail, does_fail)]
pub fn use_unaffected_component() -> u32 {
    let value = 7;
    let reference = &value;
    let mut pair = (&value, &reference);
    let borrowed = &pair.0;
    pair = (&value, borrowed);
    *pair.0
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn use_invalidated_component() -> u32 {
    let value = 7;
    let reference = &value;
    let mut pair = (&value, &reference);
    let borrowed = &pair.0;
    pair = (&value, borrowed);
    **pair.1
}
