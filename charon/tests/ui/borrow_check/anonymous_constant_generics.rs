//@ charon-args=--charon-borrow-check

// Array lengths do not inherit their enclosing item's generics or predicates.
fn array_length<T>(_: [T; 0]) {}

// Repeat counts and inline constants do inherit their enclosing context.
fn repeat<T: Copy>(value: T) -> [T; 2] {
    [value; 2]
}

trait Value {
    const VALUE: usize;
}

fn inline<T: Value>() -> usize {
    const { T::VALUE }
}
