//@ known-failure
//@ charon-args=--charon-borrow-check --hide-marker-traits

fn inline_constant() -> i32 {
    const { let mut x = 1; let r = &x; x = 2; *r }
}
fn array_length() -> [u8; { let mut x = 1; let r = &x; x = 2; *r }] {
    [0; 2]
}
fn valid_inline_constant() -> i32 {
    const { let x = 1; let r = &x; *r }
}
fn nested_function() -> i32 {
    const {
        fn unused() -> i32 {
            let x;
            x
        }
        0
    }
}
