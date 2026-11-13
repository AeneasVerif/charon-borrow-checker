//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from rustc's UI tests and the follow-up audit.

mod unsize_extend {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad<'a>(x: &'a [u32; 1]) -> &'static [u32] {
        x
    }
}

mod dangling_slice {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad(x: u32) -> &'static [u32] {
        &[x]
    }
}

mod unsize_valid_control {
    pub fn good(x: &[u32; 1]) -> &[u32] {
        x
    }
}

mod dyn_unsize_outlives {
    use std::fmt::Debug;

    // The nested reference implies 'inner: 'outer.
    pub fn good<'outer, 'inner>(x: &'outer &'inner u32) -> &'outer (dyn Debug + 'outer) {
        x
    }
}

fn mutable_slice(x: &mut [u32; 2]) -> &mut [u32] {
    x
}
fn reference_elements<'a>(x: &'a [&'a u32; 2]) -> &'a [&'a u32] {
    x
}

// Unsizing must preserve the promise to restore elements with the original lifetime.
#[charon::borrow_check(should_fail, does_fail)]
fn overwrite_borrowed_elements<'a>(x: &mut [&'a u32; 2]) {
    let local = 0;
    let slice: &mut [&u32] = x;
    slice[0] = &local;
}

struct Holder<T: ?Sized>(T);

fn unsize_field_override(value: &mut u32) {
    let holder = Holder([value]);
    let slice: &Holder<[&mut u32]> = &holder;
}

#[charon::borrow_check(should_fail, does_fail)]
fn unsize_borrowed_field(value: &mut u32) {
    let mut holder = Holder([value]);
    let field = &mut holder.0;
    let slice: &Holder<[&mut u32]> = &holder;
    *field[0] = 1;
}

#[charon::borrow_check(should_fail, does_fail)]
fn unsize_moved_field(value: &mut u32) {
    let holder = Holder([value]);
    let field = holder.0;
    let slice: &Holder<[&mut u32]> = &holder;
}

#[charon::borrow_check(should_fail, does_fail)]
fn unsize_overwrite_borrowed_field<'a>(value: &'a u32) {
    let mut holder = Holder([value]);
    let local = 0;
    let slice: &mut Holder<[&u32]> = &mut holder;
    slice.0[0] = &local;
    let original: &'a u32 = holder.0[0];
}
