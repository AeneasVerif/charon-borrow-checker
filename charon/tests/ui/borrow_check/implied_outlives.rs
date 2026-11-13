//@ charon-args=--charon-borrow-check

// The last two arguments are invariant in the named lifetime, tying the callee's fresh
// lifetime arguments to the corresponding caller loans.
fn implied_region_outlives<'long, 'short>(
    _: &'short &'long (),
    _: &mut &'long mut u32,
    _: &mut &'short mut u32,
) {
}

fn implied_region_outlives_positive() {
    let witness = ();
    let witness_inner = &witness;
    let witness_outer = &witness_inner;
    let mut x = 0;
    let mut y = 0;
    let mut long = &mut x;

    {
        let mut short = &mut y;
        implied_region_outlives(witness_outer, &mut long, &mut short);
        *short = 1;
    }
    // The shorter loan has ended, so the longer one can end without invalidating anything.
    let _x = x;
}

#[charon::borrow_check(should_fail, does_fail)]
fn implied_region_outlives_negative() {
    let witness = ();
    let witness_inner = &witness;
    let witness_outer = &witness_inner;
    let mut x = 0;
    let mut y = 0;
    let mut long = &mut x;
    let mut short = &mut y;

    implied_region_outlives(witness_outer, &mut long, &mut short);
    // The implied `'long: 'short` relation makes this end the shorter loan too.
    let _x = x;
    *short = 1;
}
