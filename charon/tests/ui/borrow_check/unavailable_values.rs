//@ charon-args=--charon-borrow-check --hide-marker-traits

// Moving a reference and ending its lifetime leave different states behind.
fn move_reference(x: &mut u32) {
    let reference = &mut *x;
    let moved = reference;
    *moved = 1;
}

fn end_reference(x: &mut u32) {
    let reference = &mut *x;
    *x = 1;
}

// Neither kind of unavailable value can be read.
#[charon::borrow_check(should_fail, does_fail)]
fn use_moved_reference(x: &mut u32) {
    let reference = &mut *x;
    let moved = reference;
    *reference = 1;
}

#[charon::borrow_check(should_fail, does_fail)]
fn use_dead_reference(x: &mut u32) {
    let reference = &mut *x;
    *x = 1;
    *reference = 2;
}

// At the join the reference has been moved on one branch and invalidated on the other.
// The joined state is Bottom?: it must not claim that both branches moved it out.
fn join_moved_and_dead(x: &mut u32, choice: bool) {
    let mut reference = &mut *x;
    if choice {
        drop(reference);
    } else {
        *x = 1;
    }
    reference = &mut *x;
    *reference = 2;
}

// Joining a live reference with a dead one must keep it unusable.
#[charon::borrow_check(should_fail, does_fail)]
fn join_live_and_dead(x: &mut u32, choice: bool) {
    let reference = &mut *x;
    if choice {
        *x = 1;
    }
    *reference = 2;
}

// A value moved out on both branches remains MovedOut at the join.
fn join_both_moved(x: &mut u32, choice: bool) {
    let mut reference = &mut *x;
    if choice {
        drop(reference);
    } else {
        let moved = reference;
        *moved = 1;
    }
    reference = &mut *x;
    *reference = 2;
}

// The join retains the initialized branch's type as MaybeMovedOut.
fn join_moved_and_initialized(x: &mut u32, choice: bool) {
    let mut reference = &mut *x;
    if choice {
        drop(reference);
    }
    reference = &mut *x;
    *reference = 2;
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_out_of_borrowed_reference(x: &mut u32) {
    let mut reference = &mut *x;
    let slot = &mut reference;
    let moved = *slot;
    *moved = 1;
}

#[charon::borrow_check(should_fail, does_fail)]
fn use_maybe_moved_reference(x: &mut u32, choice: bool) {
    let reference = &mut *x;
    if choice {
        drop(reference);
    }
    *reference = 1;
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_maybe_moved_value(value: String, choice: bool) -> String {
    if choice {
        drop(value);
    }
    value
}

// Repeated joins must not nest MaybeMovedOut wrappers.
fn repeated_partial_move(x: &mut u32, first: bool, second: bool) {
    let mut reference = &mut *x;
    if first {
        if second {
            drop(reference);
        }
    }
    reference = &mut *x;
    *reference = 1;
}

// A possibly moved field does not prevent access to the other fields, or reinitialization.
fn maybe_moved_field(mut value: (String, u32), choice: bool) -> (String, u32) {
    if choice {
        drop(value.0);
    }
    value.1 += 1;
    value.0 = String::new();
    value
}

struct MoveOnly(u32);

// The optional move wraps the loan, not the other way around. Reassigning `value`
// ends that loan without changing the shape of the optional move.
fn join_moved_and_mutably_borrowed(mut value: MoveOnly, mut other: MoveOnly, choice: bool) {
    let borrowed;
    if choice {
        drop(value);
        borrowed = &mut other;
    } else {
        borrowed = &mut value;
    }
    borrowed.0 = 1;
    value = MoveOnly(0);
}

fn join_moved_and_shared_borrowed(mut value: MoveOnly, other: MoveOnly, choice: bool) {
    let borrowed;
    if choice {
        drop(value);
        borrowed = &other;
    } else {
        borrowed = &value;
    }
    let _ = borrowed.0;
    value = MoveOnly(0);
}

// Ending the reference's lifetime leaves Bottom inside the optional move.
fn end_maybe_moved_reference(x: &mut u32, choice: bool) {
    let reference = &mut *x;
    if choice {
        drop(reference);
    }
    *x = 1;
}
