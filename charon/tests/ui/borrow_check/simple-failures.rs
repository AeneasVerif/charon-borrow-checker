//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from the borrow-checking audit, with passing and failing controls.

// Reborrowing the inner reference should use 'long, not the outer reference's 'short.
fn reborrow_shared<'short, 'long>(p: &'short &'long u32) -> &'long u32 {
    &**p
}

fn copy_shared<'short, 'long>(p: &'short &'long u32) -> &'long u32 {
    *p
}

struct Ref<'a>(&'a u32);

fn reborrow_field<'short, 'long>(p: &'short Ref<'long>) -> &'long u32 {
    &*p.0
}

fn copy_field<'short, 'long>(p: &'short Ref<'long>) -> &'long u32 {
    p.0
}

// At the join, x is either None or Some with a moved-out payload. Folding the
// latter back into Option<T> would require restoring T from bottom.
fn move_from_enum<T>(x: Option<T>) -> Option<T> {
    match x {
        None => None,
        Some(v) => Some(v),
    }
}

fn copy_from_enum<T: Copy>(x: Option<T>) -> Option<T> {
    match x {
        None => None,
        Some(v) => Some(v),
    }
}

fn move_reference_from_enum(x: Option<&mut u32>) -> Option<&mut u32> {
    match x {
        None => None,
        Some(v) => Some(v),
    }
}

#[charon::borrow_check(should_fail, does_fail)]
fn reuse_moved_enum<T>(x: Option<T>) -> (Option<T>, Option<T>) {
    let y = match x {
        None => None,
        Some(v) => Some(v),
    };
    (x, y)
}

struct Pair<T> {
    first: T,
    second: T,
}

fn move_from_struct<T>(x: Pair<T>) -> T {
    x.first
}

// Only the Some branch returns the first borrow; the None branch can end it.
// Rustc accepts it.
#[charon::borrow_check(should_pass, does_pass)]
fn get_or_insert(x: &mut Option<u32>) -> &u32 {
    match x.as_ref() {
        Some(v) => v,
        None => {
            *x = Some(0);
            x.as_ref().unwrap()
        }
    }
}

// Initializer temporaries can be partially moved and remain allocated at return.
const ARITHMETIC: u32 = 100 + 10 + 1;
static PROMOTED: &[u32; 2] = &[1, 2];

fn string_literal() -> &'static str {
    "literal"
}
