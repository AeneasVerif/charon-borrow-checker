//@ charon-args=--charon-borrow-check --hide-marker-traits

// Array drop glue coerces its argument to a slice, then calls core::ptr::drop_glue.
// Both operations must preserve the fact that the pointee may be left uninitialized.
fn drop_array<T>(values: [T; 2]) {}

fn drop_array_of_boxes() {
    let _values = [Box::new(1), Box::new(2)];
}

#[charon::borrow_check(should_fail, does_fail)]
fn borrowed_element() {
    let values = [Box::new(1), Box::new(2)];
    let borrowed = &values[0];
    drop(values);
    let _ = **borrowed;
}
