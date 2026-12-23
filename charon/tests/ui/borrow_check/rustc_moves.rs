//@ charon-args=--charon-borrow-check --hide-marker-traits

#[charon::borrow_check(should_fail, does_fail)]
fn move_field_out_and_restore<T>(x: &mut (T, u32)) {
    let value = x.0;
    x.0 = value;
}

fn move_out_of_owned_box<T>(x: Box<T>) -> T {
    *x
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_borrowed_reference(x: &mut u32) -> u32 {
    let p = &*x;
    let q = x;
    *q = 22;
    *p
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_borrowed_field(x: (&mut u32,)) -> u32 {
    let p = &*x.0;
    let q = x.0;
    *q = 22;
    *p
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_borrowed_aggregate(x: (&mut u32,)) -> u32 {
    let p = &*x.0;
    let q = x;
    *q.0 = 22;
    *p
}

#[charon::borrow_check(should_fail, does_fail)]
fn borrow_again_after_move(x: &mut u32) -> u32 {
    let p = &*x;
    let q = x;
    let r = &mut *q;
    *r = 22;
    *p
}

fn read_before_write(x: &mut u32) -> u32 {
    let p = &*x;
    let value = *p;
    let q = x;
    *q = 22;
    value
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_with_live_reborrow(x: &mut u32) -> u32 {
    let p = &*x;
    let q = x;
    let value = *p;
    *q = 22;
    value
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_nested_with_live_reborrow(x: &mut &mut u32) {
    let child = &mut **x;
    *child = 1;
    let parent = x;
    *child = 2;
    let _ = parent;
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_aggregate_with_live_reborrow(x: (&mut u32,)) {
    let child = &mut *x.0;
    *child = 1;
    let parent = x;
    *child = 2;
    let _ = parent;
}

fn move_after_reborrow_ends(x: &mut u32) -> u32 {
    let child = &mut *x;
    *child = 1;
    let parent = x;
    *parent = 2;
    *parent
}

struct NotCopy;

// Moving the shared reference must not invalidate the borrow it points to.
fn move_through_shared(x: &u32) -> u32 {
    let child = &*x;
    let parent = (x, NotCopy);
    let moved = parent;
    *child + *moved.0
}

fn copy_borrowed_fields() -> u32 {
    let x = (1, 2);
    let p = &x.0;
    let y = x;
    y.1 + *p
}

fn copy_reference_with_borrowed_pointee(x: &u32) -> u32 {
    let p = &*x;
    let q = x;
    *p + *q
}

fn read_borrowed_box() -> u32 {
    fn borrow<T>(x: &T) -> &T {
        x
    }
    let x = Box::new(3);
    let p = borrow(&*x);
    assert_eq!(*x, *p);
    *p
}
