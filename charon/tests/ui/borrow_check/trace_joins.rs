//@ charon-args=--charon-borrow-check

struct ByRef<'a, T: 'a>(&'a mut T);

fn by_ref<T>(x: &mut T) -> ByRef<'_, T> {
    ByRef(x)
}

fn use_ref<T>(_: &ByRef<'_, T>) {}

// The unwind join restores a ByRef value that is absent on one incoming path.
fn restore_type_outlives<T>(mut x: T) {
    use_ref(&by_ref(&mut x));
}

fn read(x: &usize) -> usize {
    *x
}

// The assertion introduces a tuple of references whose types and trait proofs
// must be well-formed when restored on the unwind path from `read`.
fn tuple_comparison(p: Box<usize>) {
    let r = read(&p);
    assert_eq!(r, 3);
}

// The join after the loop combines the None and Some variants of next()'s result,
// including the Sized proof for its reference type argument.
fn joined_proofs(x: &[i32]) -> i32 {
    let mut sum = 0;
    for i in x {
        if sum > 10 {
            break;
        }
        sum += *i;
    }
    sum
}
