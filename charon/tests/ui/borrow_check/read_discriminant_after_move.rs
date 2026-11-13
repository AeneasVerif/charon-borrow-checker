//@ charon-args=--charon-borrow-check --hide-marker-traits

enum Value {
    Pair { left: String, right: String },
    Empty,
}

#[charon::borrow_check(should_pass, does_pass)]
fn drop_remaining_fields(value: Value) {
    let Value::Pair { left, .. } = value else {
        return;
    };
    drop(left);
}
