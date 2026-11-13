//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// Borrow-checker comparisons from docs/rustc_borrowck_examples.md.

pub struct Pair<'a, 'b> {
    pub a: &'a u32,
    pub b: &'b u32,
}

// Even though we own the pair, its parameter annotation constrains later writes.
#[charon::borrow_check(should_fail, does_fail)]
pub fn update_owned_field(mut pair: Pair<'_, '_>) -> u32 {
    pair.a = pair.b;
    *pair.a
}

pub struct Buffer<'a> {
    buf: &'a mut [u8],
}

// Reborrow the whole slice and restore it to the original reference slot.
// All three rustc modes reject this; keep should_fail until the extra precision is justified.
#[charon::borrow_check(should_fail, does_pass)]
pub fn restore_reborrow(buffer: &mut Buffer<'_>) {
    buffer.buf = &mut buffer.buf[..];
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn escape_reborrow<'a>(buffer: &mut Buffer<'a>) -> &'a mut [u8] {
    &mut buffer.buf[..]
}

// Follow rustc's type constraints even though comparing addresses does not require them.
#[charon::borrow_check(should_fail, does_fail)]
pub fn compare_addresses<'a, 'b>(x: *const &mut &'a u32, y: *const &mut &'b u32) -> bool {
    x == y
}

// Rustc accepts comparisons whose covariant lifetimes can be shortened to a common lifetime.
pub fn compare_covariant_addresses<'a, 'b>(x: *const &'a u32, y: *const &'b u32) -> bool {
    x == y
}

// Mutable raw pointers are invariant in their pointee type.
#[charon::borrow_check(should_fail, does_fail)]
pub fn compare_mut_addresses<'a, 'b>(x: *mut &'a u32, y: *mut &'b u32) -> bool {
    x == y
}

// Equal invariant pointee lifetimes are allowed even with different outer lifetimes.
pub fn compare_same_pointee<'a, 'b, 'c>(
    x: *const &'b mut &'a u32,
    y: *const &'c mut &'a u32,
) -> bool {
    x == y
}

// Function pointer inputs are contravariant, so their common supertype uses a meet.
pub fn compare_fn_addresses<'a, 'b>(x: fn(&'a u32), y: fn(&'b u32)) -> bool {
    x == y
}
