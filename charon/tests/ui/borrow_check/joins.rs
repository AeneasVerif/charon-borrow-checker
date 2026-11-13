//@ charon-args=--charon-borrow-check --hide-marker-traits
struct Foo;
impl Foo {
    fn method(&self) {}
}

fn doc_1_17_joins1() {
    let mut x = 0;
    let mut y = 1;
    let p;
    if true {
        p = &mut x;
    } else {
        p = &mut y;
    }
    *p += 1;
}

fn doc_1_17_joins2() {
    let mut x = 0;
    let mut y = 1;
    let mut z = 2;
    let (p0, p1);
    if true {
        p0 = &mut x;
        p1 = &mut y;
    } else {
        p0 = &mut y;
        p1 = &mut z;
    }
    x += 1;
    *p1 += 1;
}

fn doc_1_17_joins2_reborrows(x: &mut i32, y: &mut i32, z: &mut i32) {
    let (p0, p1);
    if true {
        p0 = &mut *x;
        p1 = &mut *y;
    } else {
        p0 = &mut *y;
        p1 = &mut *z;
    }
    *x += 1;
    *p1 += 1;
}

fn doc_1_18_mut_loan_and_bottom() {
    let mut x = Foo;
    let mut y = Foo;
    let mut p = &mut x;
    if true {
        p = &mut y;
    } else {
        drop(y);
    }
    p.method();
    x = Foo;
}

fn doc_1_19_shared_loan_and_bottom() {
    let mut x = Foo;
    let y = Foo;
    let mut p = &x;
    if true {
        p = &y;
    } else {
        drop(y);
    }
    p.method();
    x = Foo;
}

fn doc_1_20_enum() {
    enum E<'a, 'b, T> {
        Left(&'a mut T),
        Right(&'b mut T),
    }
    let mut x = 0;
    let mut y = 1;
    let e;
    if true {
        e = E::Left(&mut x);
    } else {
        e = E::Right(&mut y);
    }
    x += 1;
}

fn doc_1_20_enum2() {
    let mut x = 0;
    let mut y = 1;
    let e;
    if true {
        e = Ok(&mut x);
    } else {
        e = Err(&mut y);
    }
    x += 1;
}

fn doc_1_20_struct() {
    struct Wrap<'a>(&'a mut u32);
    fn mkwrap<'a>(x: &'a mut u32) -> Wrap<'a> {
        Wrap(x)
    }
    let mut x = 0;
    let mut y = 0;
    let q = if true { Wrap(&mut x) } else { mkwrap(&mut y) };
    *q.0 += 1;
}

fn conditional_borrow() {
    let x = 0;
    let y = 0;
    let p = if true { &x } else { &y };
}

fn join_different_loan_kinds() {
    let mut x = 1;
    let mut y = 0;
    let q = if true { (&x, &mut y) } else { (&y, &mut x) };
    *q.1 += *q.0;
}

fn join_different_loan_kinds_nested<'a>(mut x: &'a mut u32, mut y: &'a mut u32) {
    let q = if true { (&x, &mut y) } else { (&y, &mut x) };
    **q.1 += **q.0;
}

fn choose<'a>(b: bool, x: &'a mut u32, y: &'a mut u32) -> &'a mut u32 {
    if b { x } else { y }
}

#[charon::borrow_check(should_pass, does_pass)]
fn reuse_lifetime() {
    let mut x = 0;
    let mut y = 1;
    let mut p = &mut x;
    if true {
        y = x; // killing the lifetime
        p = &mut y;
    }
    *p += 1;
}

#[charon::borrow_check(should_pass, does_pass)]
fn graph_simplification() {
    let mut x = 0;
    let y = 0;
    let a;
    let b;
    {
        let px = &x;
        if true {
            a = &*px;
            b = &x;
        } else {
            a = &y;
            b = &y;
        };
    }
    x += 1;
}

#[charon::borrow_check(should_pass, does_pass)]
fn graph_simplification2() {
    let mut x = 0;
    let y = 0;
    let a;
    let b;
    {
        let px = &x;
        a = if true { &*px } else { &y };
        b = if true { &x } else { &y };
    }
    x += 1;
}

fn join_nested_mut_refs(choose_left: bool, x: &mut u32, y: &mut u32) -> u32 {
    let mut left = &mut *x;
    let mut right = &mut *y;
    let slot = if choose_left { &mut left } else { &mut right };
    **slot
}

fn join_nested_mut_refs_then_write(choose_left: bool, x: &mut u32, y: &mut u32, z: &mut u32) {
    let mut left = &mut *x;
    let mut right = &mut *y;
    let slot = if choose_left { &mut left } else { &mut right };
    *slot = &mut *z;
    **slot = 10;
}

fn join_arrays<'a>(choose_left: bool, x: &'a mut u32, y: &'a mut u32) -> [&'a mut u32; 1] {
    let joined;
    if choose_left {
        joined = [&mut *x];
    } else {
        joined = [&mut *y];
    }
    joined
}

fn join_array_index_overrides(choose_left: bool, array: &mut [u32; 2]) {
    let elem;
    if choose_left {
        elem = &mut array[0];
    } else {
        elem = &mut array[1];
    }
    *elem += 1;
}

fn join_same_array_index_override(choose_left: bool, array: &mut [u32; 2]) {
    let elem = &mut array[0];
    if choose_left {
        *elem = 1;
    } else {
        *elem = 2;
    }
    *elem += 1;
}

fn loop_array_index_override(array: &mut [u32; 2], index: usize, mut count: u32) {
    let elem = &mut array[index];
    while count > 0 {
        *elem += 1;
        count -= 1;
    }
    *elem += 1;
}

fn join_slice_reborrow(choose_left: bool, slice: &mut [&mut u32], index: usize) {
    let elem = &mut *slice[index];
    if choose_left {
        *elem = 1;
    } else {
        *elem = 2;
    }
    *elem += 1;
}

fn join_mut_loan_across_variants() {
    let mut value = Some(0);
    let selected = match value {
        Some(ref mut field) => Some(&mut *field),
        None => None,
    };
    if let Some(field) = selected {
        *field += 1;
    }
}

fn join_shared_loan_across_variants() {
    let value = Some(0);
    let selected = match value {
        Some(ref field) => Some(field),
        None => None,
    };
    if let Some(field) = selected {
        let _ = *field;
    }
}

fn join_multiple_mut_loans_across_variants(value: &mut Option<(u32, u32)>) {
    let selected = match value {
        Some((left, right)) => Some((left, right)),
        None => None,
    };
    if let Some((left, right)) = selected {
        *left += 1;
        *right += 1;
    }
}

fn join_mixed_loans_across_variants(value: &mut Option<(u32, u32)>) {
    let selected = match *value {
        Some((ref left, ref mut right)) => Some((left, right)),
        None => None,
    };
    if let Some((left, right)) = selected {
        *right += *left;
    }
}
