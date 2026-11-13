//@ charon-args=--charon-borrow-check --hide-marker-traits

struct Invariant<'a>(std::cell::Cell<&'a u32>);

#[charon::borrow_check(should_pass, does_pass)]
fn unannotated<'a, 'b>(a: Invariant<'a>, b: Invariant<'b>) {
    let mut value = a;
    value = b;
}

#[charon::borrow_check(should_fail, does_fail)]
fn annotated<'a, 'b>(a: Invariant<'a>, b: Invariant<'b>) {
    let mut value: Invariant<'a> = a;
    value = b;
}

#[charon::borrow_check(should_fail, does_fail)]
fn argument<'a, 'b>(mut value: Invariant<'a>, b: Invariant<'b>) {
    value = b;
}

fn annotated_reborrow<'a>(a: &'a u32) {
    let mut value: &'a u32 = a;
    let r = &mut value;
    *r = a;
    let _ = *value;
}
