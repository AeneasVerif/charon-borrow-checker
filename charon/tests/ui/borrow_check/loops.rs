//@ charon-args=--charon-borrow-check --hide-marker-traits
struct Foo;
struct Shared<'a>(&'a u32);

enum List {
    Nil,
    Cons(Foo, Box<List>),
}

#[charon::borrow_check(should_pass, does_fail)]
fn doc_1_21_loop_by_val(mut l: List, mut i: usize) -> Option<Foo> {
    loop {
        match l {
            List::Nil => return None,
            List::Cons(hd, tl) => {
                if i == 0 {
                    break Some(hd);
                } else {
                    i -= 1;
                    l = *tl;
                }
            }
        }
    }
}

#[charon::borrow_check(should_pass, does_pass)]
fn doc_1_21_loop_by_ref(mut l: &mut List, mut i: usize) -> Option<&mut Foo> {
    loop {
        match l {
            List::Nil => return None,
            List::Cons(hd, tl) => {
                if i == 0 {
                    break Some(hd);
                } else {
                    i -= 1;
                    l = &mut **tl;
                }
            }
        }
    }
}

// The central example of the paper: none of rustc's borrow-checkers accept it; sound in our model.
#[charon::borrow_check(should_pass, does_pass)]
fn iter_list_next<'a, 'b>(it: &'a mut &'b mut List) -> Option<&'b mut Foo> {
    match it {
        List::Nil => None,
        List::Cons(hd, tl) => {
            *it = tl;
            Some(hd)
        }
    }
}

fn loop_breaks_immediately(x: &mut u32) {
    loop {
        *x += 1;
        break;
    }
}

fn reachable_empty_loop_state(mut x: u32) -> u32 {
    loop {
        if x == 0 {
            break;
        }
        x -= 1;
    }
    x += 1;
    x
}

fn reachable_empty_switch_state(mut x: u32) -> u32 {
    if x == 0 {
        x = 1;
    } else {
        x = 2;
    }
    x += 1;
    x
}

fn foo() {
    let mut x = 0;
    let mut y = 0;
    let mut p = &mut x;
    loop {
        if true {
            break;
        }
        p = &mut y;
    }
}

fn reborrow_each_iteration(x: &mut u32, mut n: usize) {
    loop {
        if n == 0 {
            break;
        }
        let p = &mut *x;
        *p += 1;
        n -= 1;
    }
}

fn branch_reborrow_each_iteration(x: &mut u32, y: &mut u32, mut n: usize) {
    loop {
        if n == 0 {
            break;
        }
        let p = if n % 2 == 0 { &mut *x } else { &mut *y };
        *p += 1;
        n -= 1;
    }
}

#[charon::borrow_check(should_pass, does_pass)]
fn loop_carried_reborrow(p: &mut u32, q: &mut u32, mut n: usize) {
    let mut p = p;
    loop {
        *p += 1;
        if n == 0 {
            break;
        }
        p = &mut *q;
        n -= 1;
    }
}

// The backedge makes `x` bottom at the head. An exit state inferred before
// visiting that backedge must also learn that `x` can be bottom.
fn move_out_reaches_earlier_exit(mut again: bool) {
    let mut x = Foo;
    while again {
        x = Foo;
        consume(x);
        again = false;
    }
}

// Likewise, the head learns that `q` contains a loan and that `p` can borrow
// from it. The earlier exit must preserve that possibility.
#[charon::borrow_check(should_pass, does_pass)]
fn reborrow_reaches_earlier_exit(p: &mut u32, q: &mut u32, mut again: bool) {
    let mut p = p;
    while again {
        *p = 1;
        p = &mut *q;
        again = false;
    }
}

fn read_shared_each_iteration(x: &u32, mut n: usize) -> u32 {
    let mut sum = 0;
    loop {
        if n == 0 {
            break sum;
        }
        sum += *x;
        n -= 1;
    }
}

fn consume(_: Foo) {}

fn consume_and_reinitialize(mut x: Foo, mut n: usize) {
    loop {
        consume(x);
        x = Foo;
        if n == 0 {
            break;
        }
        n -= 1;
    }
}

fn join_break_states(x: &mut u32, y: &mut u32, mut choice: u8) {
    let p;
    loop {
        if choice == 0 {
            p = &mut *x;
            break;
        }
        if choice == 1 {
            p = &mut *y;
            break;
        }
        choice -= 1;
    }
    *p += 1;
}

fn nested_reborrow_each_iteration(x: &mut u32, mut outer: usize) {
    loop {
        if outer == 0 {
            break;
        }
        let mut inner = outer;
        loop {
            if inner == 0 {
                break;
            }
            let p = &mut *x;
            *p += 1;
            inner -= 1;
        }
        outer -= 1;
    }
}

fn nested_join_break_states(x: &mut u32, y: &mut u32, mut outer: u8, mut inner: u8) {
    loop {
        let p = loop {
            if inner == 0 {
                break &mut *x;
            }
            if inner == 1 {
                break &mut *y;
            }
            inner -= 1;
        };
        *p += 1;
        if outer == 0 {
            break;
        }
        outer -= 1;
        inner = outer;
    }
}

fn nested_continue_outer(x: &mut u32, y: &mut u32, mut outer: u32, mut inner: u32) {
    let mut p = &mut *x;
    'outer: while outer < 2 {
        while inner < 2 {
            if outer + inner == 1 {
                inner += 1;
                continue;
            }
            p = &mut *y;
            outer += 1;
            continue 'outer;
        }
        inner = 0;
        p = &mut *x;
        outer += 1;
    }
    *p += 1;
}

fn nested_break_outer(x: &mut u32, y: &mut u32, outer: u32, mut inner: u32) {
    let mut p = &mut *x;
    'outer: while outer < 2 {
        while inner < 2 {
            if outer + inner == 1 {
                inner += 1;
                continue;
            }
            p = &mut *y;
            break 'outer;
        }
        p = &mut *x;
    }
    *p += 1;
}

fn rotate_loop_carried_borrows(x: &mut u32, y: &mut u32, z: &mut u32, mut n: usize) {
    let (mut p0, mut p1, mut p2) = (&mut *x, &mut *y, &mut *z);
    loop {
        if n == 0 {
            break;
        }
        (p0, p1, p2) = (p1, p2, p0);
        n -= 1;
    }
    *p0 += 1;
    *p1 += 1;
    *p2 += 1;
}

fn rotate_four_loop_carried_borrows(
    x: &mut u32,
    y: &mut u32,
    z: &mut u32,
    w: &mut u32,
    mut n: usize,
) {
    let (mut p0, mut p1, mut p2, mut p3) = (&mut *x, &mut *y, &mut *z, &mut *w);
    loop {
        if n == 0 {
            break;
        }
        (p0, p1, p2, p3) = (p1, p2, p3, p0);
        n -= 1;
    }
    *p0 += 1;
    *p1 += 1;
    *p2 += 1;
    *p3 += 1;
}

fn rotate_ten_loop_carried_borrows(
    x0: &mut u32,
    x1: &mut u32,
    x2: &mut u32,
    x3: &mut u32,
    x4: &mut u32,
    x5: &mut u32,
    x6: &mut u32,
    x7: &mut u32,
    x8: &mut u32,
    x9: &mut u32,
    mut n: usize,
) {
    let (mut p0, mut p1, mut p2, mut p3, mut p4, mut p5, mut p6, mut p7, mut p8, mut p9) =
        (x0, x1, x2, x3, x4, x5, x6, x7, x8, x9);
    loop {
        if n == 0 {
            break;
        }
        (p0, p1, p2, p3, p4, p5, p6, p7, p8, p9) = (p1, p2, p3, p4, p5, p6, p7, p8, p9, p0);
        n -= 1;
    }
}

fn conditionally_rotate_four_loop_carried_borrows(
    x: &mut u32,
    y: &mut u32,
    z: &mut u32,
    w: &mut u32,
    mut n: usize,
) {
    let (mut p0, mut p1, mut p2, mut p3) = (&mut *x, &mut *y, &mut *z, &mut *w);
    loop {
        if n == 0 {
            break;
        }
        if n % 2 == 0 {
            (p0, p1, p2, p3) = (p1, p2, p3, p0);
        }
        n -= 1;
    }
    *p0 += 1;
    *p1 += 1;
    *p2 += 1;
    *p3 += 1;
}

fn shift_shared_loop_carried_borrows(x: &u32, y: &u32, z: &u32, w: &u32, mut n: usize) -> u32 {
    let (mut p0, mut p1, mut p2, mut p3) = (x, y, z, w);
    loop {
        if n == 0 {
            break;
        }
        (p0, p1, p2, p3) = (p1, p2, p3, p3);
        n -= 1;
    }
    *p0 + *p1 + *p2 + *p3
}

fn conditionally_shift_shared_loop_carried_borrows(
    x: &u32,
    y: &u32,
    z: &u32,
    w: &u32,
    mut n: usize,
) -> u32 {
    let (mut p0, mut p1, mut p2, mut p3) = (x, y, z, w);
    loop {
        if n == 0 {
            break;
        }
        (p0, p1, p2, p3) = if n % 2 == 0 {
            (p1, p2, p3, p3)
        } else {
            (p0, p0, p1, p2)
        };
        n -= 1;
    }
    *p0 + *p1 + *p2 + *p3
}

fn rotate_loop_carried_adt_regions(x: &u32, y: &u32, z: &u32, w: &u32, mut n: usize) -> u32 {
    let (mut p0, mut p1, mut p2, mut p3) = (Shared(x), Shared(y), Shared(z), Shared(w));
    loop {
        if n == 0 {
            break;
        }
        (p0, p1, p2, p3) = (p1, p2, p3, p0);
        n -= 1;
    }
    *p0.0 + *p1.0 + *p2.0 + *p3.0
}

fn rotate_loop_carried_borrows_with_temporary_reborrow(
    x: &mut u32,
    y: &mut u32,
    z: &mut u32,
    w: &mut u32,
    mut n: usize,
) {
    let (mut p0, mut p1, mut p2, mut p3) = (&mut *x, &mut *y, &mut *z, &mut *w);
    loop {
        if n == 0 {
            break;
        }
        *(&mut *p0) += 1;
        (p0, p1, p2, p3) = (p1, p2, p3, p0);
        n -= 1;
    }
    *p0 += 1;
    *p1 += 1;
    *p2 += 1;
    *p3 += 1;
}

fn rotate_loop_carried_borrows2(mut n: usize) {
    let (mut x, mut y, mut z) = (0, 1, 2);
    let (mut p0, mut p1, mut p2) = (&mut x, &mut y, &mut z);
    loop {
        if n == 0 {
            break;
        }
        (p0, p1, p2) = (p1, p2, p0);
        n -= 1;
    }
    *p0 += 1;
    *p1 += 1;
    *p2 += 1;
    let _x = x;
}

fn loop_without_break(x: &mut u32) {
    loop {
        *x += 1;
    }
}

#[charon::borrow_check(should_fail, does_fail)]
fn move_across_iterations(x: Foo, mut n: usize) {
    loop {
        if n == 0 {
            break;
        }
        consume(x);
        n -= 1;
    }
}

#[charon::borrow_check(should_fail, does_fail)]
fn overlapping_borrow_across_iterations(mut x: u32, mut n: usize) {
    let p = &mut x;
    loop {
        if n == 0 {
            break;
        }
        let q = &mut x;
        *p += *q;
        n -= 1;
    }
}

// The two copies must keep the same loan alive across statements and loop iterations.
fn shared_copies(mut n: usize) -> u32 {
    let mut x = 0;
    let p = &x;
    let q = p;
    while n > 0 {
        let _ = *p + *q;
        n -= 1;
    }
    let result = *q;
    x = 1;
    result + x
}

#[charon::borrow_check(should_fail, does_fail)]
fn shared_copy_outlives_loan(mut n: usize) -> u32 {
    let mut x = 0;
    let p = &x;
    let q = p;
    while n > 0 {
        let _ = *p;
        n -= 1;
    }
    x = 1;
    *q
}

// Refreshing under a function-pointer binder must preserve its bound lifetime and
// the invariant relationship with the lifetime from the function signature.
fn invariant_under_binder<'a>(
    f: for<'b> fn(&'b &'a u32) -> &'a u32,
    mut n: usize,
) -> for<'b> fn(&'b &'a u32) -> &'a u32 {
    let mut g = f;
    while n > 0 {
        g = f;
        n -= 1;
    }
    g
}
