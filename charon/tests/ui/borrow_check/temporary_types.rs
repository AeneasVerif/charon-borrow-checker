//@ charon-args=--charon-borrow-check --hide-marker-traits

fn identity(value: &mut u32) -> &mut u32 {
    value
}

// The computed reference must survive preparing the place it will be stored in.
fn reborrow_assignment(mut reference: &mut u32) {
    reference = &mut *reference;
    *reference = 1;
}

fn reborrow_call(mut reference: &mut u32) {
    reference = identity(&mut *reference);
    *reference = 2;
}

// Reconstructing the destination's type must preserve its other field.
fn replace_field<'a>(pair: &mut (&'a u32, &'a u32), replacement: &'a u32) -> u32 {
    let previous = &pair.0;
    let saved = *previous;
    pair.0 = replacement;
    *saved + *pair.1
}

fn reference_array<'a>(left: &'a u32, right: &'a u32) -> [&'a u32; 2] {
    [left, right]
}

fn unsize_reborrow(array: &mut [u32; 2]) -> &mut [u32] {
    &mut *array
}
