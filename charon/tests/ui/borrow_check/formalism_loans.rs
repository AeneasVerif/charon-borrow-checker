//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// Claude-Borrowck-Report, BC-04/05/06: the annotations track the remaining
// missing checks. See docs/rustc_borrowck_examples.md.

// BC-04: the shared reborrow must also be bounded by the inner mutable borrow.
#[charon::borrow_check(should_fail, does_fail)]
pub fn reborrow_through_shared() -> u8 {
    let mut x = String::from("hi");
    let m = &mut x;
    let r = &m;
    let s = &**r;
    drop(x);
    s.as_bytes()[0]
}

// The same constraint when starting from a shared loan on `m`.
#[charon::borrow_check(should_fail, does_fail)]
pub fn reborrow_from_shared_loan() -> u8 {
    let mut x = String::from("hi");
    let m = &mut x;
    let r = &m;
    let s = &*m;
    let _ = r;
    drop(x);
    s.as_bytes()[0]
}

// Every mutable dereference after the shared borrow must bound the reborrow.
#[charon::borrow_check(should_fail, does_fail)]
pub fn reborrow_through_two_mutable_borrows() -> u8 {
    let mut x = String::from("hi");
    let mut m = &mut x;
    let n = &mut m;
    let r = &n;
    let s = &***r;
    drop(x);
    s.as_bytes()[0]
}

// Ending the middle mutable borrow must also invalidate the reborrow, even if
// the innermost mutable borrow's lifetime has not ended.
#[charon::borrow_check(should_fail, does_fail)]
pub fn reborrow_through_two_mutable_borrows_end_middle() -> u8 {
    let mut x = String::from("hi");
    let mut m = &mut x;
    let n = &mut m;
    let r = &n;
    let s = &***r;
    drop(m);
    s.as_bytes()[0]
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn nested_reborrow<'a, 'b, 'c, 'd>(x: &'a &'b mut &'c mut u32) -> &'d u32
where
    'c: 'd,
{
    &***x
}

// An inner shared reference can be copied out: its reborrow need not be bounded
// by the outer shared reference or the mutable reference preceding it.
pub fn reborrow_inner_shared<'a, 'b, 'c>(x: &'a &'b mut &'c u32) -> &'c u32 {
    &***x
}

// Without a shared borrow or loan to reuse, reborrowing must create a fresh loan.
#[charon::borrow_check(should_fail, does_fail)]
pub fn write_through_mutable_after_reborrow(m: &mut u32) -> u32 {
    let s = &*m;
    *m = 42;
    *s
}

pub fn write_through_mutable_after_last_use(m: &mut u32) -> u32 {
    let s = &*m;
    let value = *s;
    *m = 42;
    value
}

// BC-05: borrowing the tuple must preserve the existing loan on its field.
#[charon::borrow_check(should_fail, does_fail)]
pub fn borrow_outer_tuple() -> u8 {
    let mut x = (String::from("a"), 0u32);
    let a = &x.0;
    let bytes = a.as_bytes();
    let b = &x;
    let _ = b;
    x.0 = String::new();
    bytes[0]
}

// The same lost loan inside a mutable borrow's current type.
#[charon::borrow_check(should_fail, does_fail)]
pub fn borrow_outer_pointee(m: &mut (String, u32)) -> u8 {
    let a = &m.0;
    let bytes = a.as_bytes();
    let b = &*m;
    let _ = b;
    m.0 = String::new();
    bytes[0]
}

pub struct S<'a> {
    a: &'a u32,
    b: &'a &'a u32,
}

// BC-06: preparing the destination ends `r`'s lifetime, but does not invalidate
// the reference to it already held in the in-flight assignment value.
#[charon::borrow_check(should_fail, does_fail)]
pub fn assignment_to_borrowed_destination() -> u32 {
    let z = 7;
    let zz = &z;
    let mut s = S { a: &z, b: &zz };
    let r = &s.a;
    {
        let w = 5;
        s = S { a: &w, b: r };
    }
    **s.b
}

fn pair<'a, 'b, 'c>(a: &'a u32, b: &'b &'c u32) -> (&'a u32, &'b &'c u32) {
    (a, b)
}

// Call results have the same problem as assignment values.
#[charon::borrow_check(should_fail, does_fail)]
pub fn call_to_borrowed_destination() -> u32 {
    let z = 7;
    let zz = &z;
    let mut s = (&z, &zz);
    let r = &s.0;
    {
        let w = 5;
        s = pair(&w, r);
    }
    **s.1
}
