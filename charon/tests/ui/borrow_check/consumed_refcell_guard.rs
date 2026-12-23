//@ charon-args=--charon-borrow-check

use std::cell::RefCell;

// Rustc and both Polonius modes reject dropping cell while result is still alive.
// On the Ok path its guard has already been moved out and dropped; the Err path
// has no guard. Explicitly dropping cell makes this independent of temporary scopes.
#[charon::borrow_check(should_pass, does_pass)]
fn consumed_guard() {
    let cell = RefCell::new(0u8);
    let result = cell.try_borrow_mut();

    if let Ok(mut guard) = result {
        *guard = 1;
    }

    drop(cell);
}
