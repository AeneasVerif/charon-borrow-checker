//@ charon-args=--charon-borrow-check --hide-marker-traits

// Initialized scalars stay in the state until their storage is deallocated.
fn initialized_scalar(input: u32, choice: bool) -> u32 {
    let value = input;
    if choice {
        let temporary = value;
        return temporary;
    }
    value
}

// A local initialized on both branches remains usable after the join.
fn initialized_on_both_branches(choice: bool) -> u32 {
    let value;
    if choice {
        value = 1;
    } else {
        value = 2;
    }
    value
}

// StorageLive alone does not initialize the value, even for a scalar.
#[charon::borrow_check(should_fail, does_fail)]
fn uninitialized_scalar() -> u32 {
    let value: u32;
    value
}

#[charon::borrow_check(should_fail, does_fail)]
fn initialized_on_one_branch(choice: bool) -> u32 {
    let value;
    if choice {
        value = 1;
    }
    value
}

// A scoped reference temporary must not reappear with its declared erased lifetime.
fn scoped_reference(value: &u32, choice: bool) -> u32 {
    let result;
    if choice {
        let reference = &*value;
        result = *reference;
    } else {
        result = 0;
    }
    result
}
