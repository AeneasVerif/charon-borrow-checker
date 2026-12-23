//@ charon-args=--charon-borrow-check --hide-marker-traits
struct Foo;

struct Bar {
    x: u32,
    y: u32,
}

fn doc_1_3() {
    let mut x = 0;
    let p1 = &mut x;
    let p2 = &mut *p1;
}

fn doc_1_4() {
    let x = Foo;
    let p1 = &x;
    let p2 = &*p1;
    let _x = x;
}

fn doc_1_5() {
    let mut x = 0;
    let p1 = &mut x;
    let p2 = &mut *p1;
    let _x = x;
}

fn doc_1_6_1() {
    let mut x = 0;
    let mut y = 1;
    let mut p = &mut x;
    // This implies no lifetime constraints between the two borrows!
    p = &mut y;
    let _x = x; // end the first borrow
    *p += 1;
}

// An unannotated local can change type independently of the parameter's annotation.
#[charon::borrow_check(should_pass, does_pass)]
fn doc_1_6_2<'a>(p: &'a mut u32, mut x: u32) {
    let mut p = p;
    p = &mut x;
}

fn doc_1_7() {
    let mut x = 0;
    let mut y = 1;
    let mut p = &mut x;
    let mut pp = &mut p;
    *pp = &mut y;
    let _x = x;
}

fn doc_1_8() {
    let mut x = 0;
    let p = &mut x;
    x = 1;
}

fn doc_1_9_forgettable() {
    let mut x = 0;
    let mut p0 = &mut x;
    let p1 = &mut *p0;
    let mut y = 0;
    p0 = &mut y;
}

fn doc_1_9_self_reborrow() {
    let mut x = 0;
    let mut p = &mut x;
    p = &mut (*p);
}

fn doc_1_9_self_reborrow2<'a>(mut p: &'a mut u32) -> &'a mut u32 {
    p = &mut (*p);
    p
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_10_move_bottom() {
    fn eat_foos(_: (Foo, Foo)) {}
    let mut x = (Foo, Foo);
    let y = x.0;
    let z = x; // technically, this is legal, though perhaps not expected
    eat_foos(z); // this would be ILLEGAL
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_10_move_bottom_adt() {
    struct Pair(Foo, Foo);
    fn eat_pair(_: Pair) {}
    let mut x = Pair(Foo, Foo);
    let y = x.0;
    let z = x; // technically, this is legal, though perhaps not expected
    eat_pair(z); // this would be ILLEGAL
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_10_move_loan(mut x: Box<u32>) {
    let p = &mut *x;
    let y = x; // this is legal in the formalism, not in rust
    let _x = *p;
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_10_move_reborrow() {
    let mut x = 0;
    let mut p0 = &mut x;
    let p1 = &mut *p0;
    let p2 = p0;
    let _x = *p1;
}

fn doc_1_10_copy_shared_loan() {
    let x = 0;
    let p = &x;
    let y = x;
}

fn doc_1_10_self_referential() {
    let x = (0, 1);
    let p = &x.0;
    let pp = &x;
    let pp1 = pp;
}

fn doc_1_13_reserved_borrows() {
    struct Cat;
    impl Cat {
        fn is_meow(&self) -> bool {
            true
        }
        fn method(&mut self, _: bool) {}
    }

    let mut x = Cat;
    x.method(x.is_meow());
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_15_move_from_borrow() {
    let mut x = Foo;
    let p = &mut x;
    let y = *p;
    *p = Foo;
}

struct Wrapper<T>(T);
impl<T> Wrapper<T> {
    fn new(x: T) -> Self {
        Wrapper(x)
    }
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_16_invalidate_adt_lifetime() {
    let mut x = 0;
    let w = Wrapper(&mut x);
    let _x = x;
    drop(w);
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_16_invalidate_adt_lifetime2() {
    let mut x = 0;
    let w = Wrapper::new(&mut x);
    let _x = x;
    drop(w);
}

// Rustc rejects both repairs below; their extra precision still needs a soundness justification.
#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_16_invalidate_adt_lifetime3() {
    let mut x = 0;
    let mut w = Wrapper::new(&mut x);
    let _x = x;
    w.0 = &mut x; // HERE
    drop(w)
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_16_invalidate_adt_lifetime4() {
    let mut x = 0;
    let mut w = Wrapper::new((&x, 0));
    x = 0;
    let _x = w.0.1;
    w.0.0 = &x;
    drop(w)
}

fn doc_1_25_return_outlives<'a, 'b, 'c>(x: &'a mut i32) -> &'c mut i32
where
    'a: 'b,
    'b: 'c,
{
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_25_return_doesnt_outlive<'a, 'b>(x: &'a mut i32) -> &'b mut i32 {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn doc_1_25_consume_move<'a>(x: &'a mut Foo) {
    let y = *x;
}

fn cant_mix_borrows() {
    let mut x = 0;
    let p0 = &x;
    let p1 = &mut x;
    let p2 = &x;
}

fn nested_reborrow() {
    let mut x = 0;
    let mut p = &mut x;
    let pp = &mut **(&mut p);
}

fn nested_reborrow2() {
    let mut x = 0;
    let mut p = &mut x;
    let pp1 = &mut p;
    let pp2 = &mut **pp1;
    let _x = x;
}

fn c() {
    let mut x = 0;
    let p1 = &x;
    let p2 = &x;
    let _x = *p1;
    let _y = *p2;
    let _z = x;
    let _y2 = *p1;
}

#[charon::borrow_check(should_fail, does_fail)]
fn d() {
    let mut x = 0;
    let p1 = &mut x;
    let p2 = &x;
    let _x = *p2;
    let _y = *p1;
}

// Both Polonius versions reject this because keeping `pp` live keeps the borrow of `x` live. Sound
// in our model.
#[charon::borrow_check(should_fail, does_pass)]
fn e() {
    let mut x = 0;
    let mut p = &mut x;
    let pp = &mut p;
    let _x = x; // read `x`
    *pp = &mut x;
    let _pp = pp; // read `pp`
}

#[charon::borrow_check(should_fail, does_fail)]
fn f() {
    let mut x = Foo;
    let p1 = &mut x;
    let mut y = x;
    let p2 = &mut y;
    let z = *p2;
    *p2 = z;
}

fn g() {
    let bar = Bar { x: 0, y: 0 };
    let pbar = &bar;
    let px = &bar.x;
    let pbar_reborrow = &*pbar;
    let px_reborrow = &*px;
    let _b = bar;
}

#[charon::borrow_check(should_fail, does_fail)]
fn h() {
    let mut x = (0, 1);
    let px = &mut x;
    x.0 = 42;
    let _x = *px;
}

fn borrow_a_reborrowed() {
    let mut x = 0;
    let mut reborrowed = &mut x;
    let reborrow = &mut *reborrowed;
    let ppx = &mut reborrowed;
}

fn set_outlives_example() {
    let mut x = 0;
    let mut y = 1;
    let mut z = 2;
    let mut p = &mut x;
    let r = &mut y;
    let s = &mut z;
    let q = &mut p;
    *q = r;
    *q = s;
    let _y = y;
}

fn call_fn_ptr<'a>(f: for<'b> fn(&'b mut i32) -> &'b mut i32, x: &'a mut i32) -> &'a mut i32 {
    f(x)
}

fn exfiltrate_borrow_good<'a, 'b>(x: &'a mut &'b u32, y: &'b u32) {
    *x = y;
}

#[charon::borrow_check(should_fail, does_fail)]
fn exfiltrate_borrow_bad<'a, 'b, 'c>(x: &'a mut &'b u32, y: &'c u32) {
    *x = y;
}

fn nested_mutable_reference_implies_outlives<'a, 'b>(
    reference: &'a mut &'b mut u32,
) -> &'a mut u32 {
    *reference
}

fn as_ref_with_mut<'a, 'b>(opt: &'b Option<&'a mut u32>) -> Option<&'b u32> {
    match opt {
        Some(x) => Some(x),
        None => None,
    }
}

#[charon::borrow_check(should_fail, does_fail)]
fn can_assign_wrong_if_cannot_be_read<'a, 'b>(x: &'a mut &'a u32, y: &'b u32) {
    // The fixed type of x requires the stored reference to outlive 'a even if it is never read.
    *x = y;
}

#[charon::borrow_check(should_fail, does_fail)]
fn unconditional_panic<'a, 'b>(x: &mut &'a u32, y: &'b u32) {
    *x = y;
    panic!()
}

fn reborrow_narrowed_variant(value: &mut Option<u32>) {
    if let Some(_field) = value {
        let reborrow = &mut *value;
        *reborrow = None;
        *value = None;
    }
}

fn reborrow_preserves_current_type(value: &mut Option<u32>) {
    if let Some(_) = value {
        let reborrow = &mut *value;
        match reborrow {
            Some(field) => *field += 1,
            None => unreachable!(),
        }
    }
}

fn not_too_many_lifetimes() {
    // Let's try to get a single lifetime for both borrows.
    let mut a = 0;
    let mut b = 0;
    let p = if true { &mut a } else { &mut b };
}

fn copied_borrows_can_have_different_lifetimes() -> u32 {
    let x = 0;
    let mut p = &x;
    let q = p;
    let mut y = 1;

    // Constrain p through an invariant argument without constraining q.
    exfiltrate_borrow_good(&mut p, &y);
    y = 2; // Ending the loan of y must leave q usable: it still points to x.
    *q
}

fn reborrowed_fields_can_have_different_lifetimes() -> u32 {
    fn set<'a>(dst: &mut &'a (u32, u32), src: &'a (u32, u32)) {
        *dst = src;
    }

    let x = (0, 1);
    let mut p = &x;
    let q = &p.0;
    let mut y = (2, 3);

    // Reborrowing a field must also separate p's lifetime from the reborrow's.
    set(&mut p, &y);
    y = (4, 5);
    *q
}

fn issue_1393() -> bool {
    let y = (0, 0);
    let mut x = ((1, 2), &y);
    x.1 = &x.0;
    let xr = &x;
    let x11r = &(*(*xr).1).1;

    let vv = *x11r;
    vv == 2
}

fn unused_signature_lifetime<'unused, 'a>(x: &'a u32, choose: bool) -> &'a u32 {
    if choose { x } else { x }
}

fn outlives_static<'a: 'static>(x: &'a u32) -> &'static u32 {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn dangling_static() -> &'static u32 {
    let x = 0;
    &x
}
