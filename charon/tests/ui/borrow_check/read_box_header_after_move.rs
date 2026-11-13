//@ charon-args=--charon-borrow-check --hide-marker-traits

#[charon::borrow_check(should_pass, does_pass)]
fn take_pointee(value: Box<String>) -> String {
    *value
}

#[charon::borrow_check(should_pass, does_pass)]
fn take_field(value: Box<(String, String)>) -> String {
    value.0
}
