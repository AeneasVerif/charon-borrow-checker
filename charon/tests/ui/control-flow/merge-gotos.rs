//@ revisions=plain,borrowck
//@ charon-args=--ullbc --print-ullbc --hide-marker-traits
//@[borrowck] charon-args=--charon-borrow-check

fn identity(x: &mut u32) -> &mut u32 {
    x
}

// The call's result is available only on its normal edge, before joining.
fn call_into_join(choose: bool, mut x: &mut u32) {
    if choose {
        x = identity(x);
    }
    *x = 1;
}

// The switch has a direct edge to a join, as well as the branch that writes x.
fn conditional_write(choose: bool, x: &mut u32) {
    if choose {
        *x = 1;
    }
    *x = 2;
}

fn loop_entry() -> ! {
    loop {}
}

fn loop_backedge(mut count: u32, x: &mut u32) {
    while count != 0 {
        *x = count;
        count -= 1;
    }
}
