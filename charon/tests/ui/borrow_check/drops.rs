//@ charon-args=--charon-borrow-check --hide-marker-traits

struct ReadOnDrop<'a>(&'a u32);

impl Drop for ReadOnDrop<'_> {
    fn drop(&mut self) {
        std::hint::black_box(*self.0);
    }
}

// Vec's #[may_dangle] allows its references to expire before its implicit drop:
// dropping a reference does not access its pointee.
#[charon::borrow_check(should_pass, does_fail)]
pub fn vec_dangling_references() {
    let mut v = Vec::new();
    {
        let x = 1;
        v.push(&x);
    }
}

// #[may_dangle] must still keep borrows alive when dropping owned elements
// accesses their pointees.
#[charon::borrow_check(should_fail, does_fail)]
pub fn vec_dangling_elements_with_drop() {
    let mut v = Vec::new();
    {
        let x = 1;
        v.push(ReadOnDrop(&x));
    }
}

pub fn conditional_initialization(b: bool) {
    let x = 1;
    let d;
    if b {
        d = ReadOnDrop(&x);
    }
}

pub fn conditional_move(b: bool) {
    let x = 1;
    let d = ReadOnDrop(&x);
    if b {
        drop(d);
    }
}

pub fn partial_move(b: bool) {
    let x = 1;
    let pair = (ReadOnDrop(&x), ReadOnDrop(&x));
    if b {
        drop(pair.0);
    }
}

pub fn loop_drop(bs: &[bool]) {
    let x = 1;
    for &b in bs {
        let d;
        if b {
            d = ReadOnDrop(&x);
        }
    }
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn mutate_before_drop() {
    let mut x = 1;
    let d = ReadOnDrop(&x);
    x = 2;
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn mutate_before_conditional_drop(b: bool) {
    let mut x = 1;
    let d;
    if b {
        d = ReadOnDrop(&x);
    }
    x = 2;
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn mutate_before_unwind_drop() {
    let mut x = 1;
    let d = ReadOnDrop(&x);
    x = 2;
    panic!();
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn move_twice(b: bool) {
    let x = 1;
    let d = ReadOnDrop(&x);
    if b {
        drop(d);
    }
    drop(d);
}
