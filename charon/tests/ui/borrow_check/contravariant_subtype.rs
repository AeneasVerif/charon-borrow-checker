//@ charon-args=--charon-borrow-check

const LIMIT: i32 = 10;

fn constant_range(x: i32) -> bool {
    match x {
        LIMIT..=LIMIT => true,
        _ => false,
    }
}

struct Limits<T>(T);
impl<T> Limits<T> {
    const LIMIT: i32 = 10;
}

fn generic_constant_range<'a>(x: i32) -> bool {
    match x {
        Limits::<&'a ()>::LIMIT..=Limits::<&'a ()>::LIMIT => true,
        _ => false,
    }
}
