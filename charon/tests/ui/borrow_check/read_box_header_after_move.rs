//@ charon-args=--charon-borrow-check --hide-marker-traits

#[charon::borrow_check(should_pass, does_pass)]
fn take_pointee(value: Box<String>) -> String {
    *value
}

#[charon::borrow_check(should_pass, does_pass)]
fn take_field(value: Box<(String, String)>) -> String {
    value.0
}

struct Root {
    boxed: Box<(String, String)>,
}

// Drop elaboration inserts a flag assignment between CopyForDeref and the field move.
// Reconstruction succeeds, but drop-flag detection runs too early to recognize the field move.
#[charon::borrow_check(should_pass, does_fail)]
fn take_field_conditionally(value: Root, take: bool) -> Option<String> {
    if take {
        Some(value.boxed.0)
    } else {
        None
    }
}
