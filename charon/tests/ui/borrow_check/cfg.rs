//@ revisions=llbc,ullbc
//@ charon-args=--charon-borrow-check --hide-marker-traits
//@[ullbc] charon-args=--ullbc --print-ullbc

struct Token;
fn consume(_: Token) {}

fn entry_loop(x: &mut u32) {
    loop {
        *x = 1;
    }
}

fn reference_join(choose: bool, x: &mut u32, y: &mut u32) {
    let p = if choose { x } else { y };
    *p = 1;
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_before_join(choose: bool, value: Token) {
    if choose {
        consume(value);
    }
    consume(value);
}

// Reconstructing the match removes the unused fallback target from the CFG.
fn exhaustive_match(value: Option<u32>) -> u32 {
    match value {
        None => 0,
        Some(value) => value,
    }
}

// A fallback used by the match must remain in the CFG.
fn match_with_fallback(value: Option<u32>) -> u32 {
    match value {
        Some(value) => value,
        _ => 0,
    }
}
