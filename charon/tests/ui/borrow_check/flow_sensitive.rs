//@ charon-args=--charon-borrow-check --hide-marker-traits

// Both Polonius modes accept these. Constraints on a returning branch must not
// prevent ending the borrow on the continuing branch, even without a join.
#[charon::borrow_check(should_pass, does_pass)]
fn early_return(a: &mut u8, choice: bool) -> &mut u8 {
    let b = &mut *a;
    if choice {
        return b;
    }
    a
}

#[charon::borrow_check(should_pass, does_pass)]
fn conditional_return_loop(
    queue: &mut std::collections::VecDeque<u32>,
    above: u32,
) -> Option<&u32> {
    loop {
        let next = queue.front()?;
        if *next > above {
            return Some(next);
        }
        queue.pop_front();
    }
}

// Polonius legacy accepts this stronger case too: the two equalities belong to
// different branches and must not become an equality between 'a and 'b.
struct Invariant<'a>(std::cell::Cell<&'a ()>);
fn create<'a>() -> Invariant<'a> {
    Invariant(std::cell::Cell::new(&()))
}
#[charon::borrow_check(should_pass, does_fail)]
fn invariant_branches<'a, 'b>(choice: bool) -> Result<Invariant<'a>, Invariant<'b>> {
    let value = create();
    if choice { Ok(value) } else { Err(value) }
}

// Both incoming bounds must reach the join, not just their intersection.
#[charon::borrow_check(should_fail, does_fail)]
fn incompatible_join<'a, 'b>(a: &'a u8, b: &'b u8, choice: bool) -> &'a u8 {
    let result = if choice { a } else { b };
    result
}

fn compatible_join<'a, 'b: 'a>(a: &'a u8, b: &'b u8, choice: bool) -> &'a u8 {
    let result = if choice { a } else { b };
    result
}

// Dropping the intermediate reference must preserve the path from the input's
// lifetime to the returned reference, even though its middle node is not carried.
fn through_dead_intermediate<'a>(a: &'a u8) -> &'a u8 {
    let result;
    {
        let intermediate = &*a;
        result = &*intermediate;
    }
    result
}

#[charon::borrow_check(should_fail, does_fail)]
fn extend_through_dead_intermediate<'a, 'b>(a: &'a u8) -> &'b u8 {
    let result;
    {
        let intermediate = &*a;
        result = &*intermediate;
    }
    result
}

// Branch-local constraints do not make an invalid use within that branch legal.
#[charon::borrow_check(should_fail, does_fail)]
fn use_after_ending(a: &mut u8, choice: bool) -> &mut u8 {
    let b = &mut *a;
    if choice {
        b
    } else {
        *a = 0;
        b
    }
}

// A loop backedge must preserve the effects of ending the loan on an iteration.
#[charon::borrow_check(should_fail, does_fail)]
fn use_after_loop(a: &mut u8, mut n: u32) {
    let b = &mut *a;
    while n > 0 {
        *a = 0;
        n -= 1;
    }
    *b = 1;
}

// The first iteration can mutate `y`, but the backedge carries a borrow of it.
#[charon::borrow_check(should_fail, does_fail)]
fn loop_carried_loan() {
    let mut x = 0;
    let mut y = 0;
    let mut r = &mut x;
    loop {
        y += 1;
        *r += 1;
        r = &mut y;
    }
}

fn require_outlives<'a, 'b: 'a>(_: Invariant<'a>, _: Invariant<'b>) {}

// Signature constraints must be checked even on paths that never return or unwind.
#[charon::borrow_check(should_fail, does_fail)]
fn diverging_outlives<'a, 'b>(a: Invariant<'a>, b: Invariant<'b>) {
    require_outlives(a, b);
    loop {}
}
