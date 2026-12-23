//@ charon-args=--charon-borrow-check --hide-marker-traits

fn shared<'a>(x: &'a mut u32) -> &'a u32 { x }
fn selected<'a>(p: &(Box<u32>, Option<&'a u32>)) -> Option<&'a u32> { p.1 }

// Comparing the first component can end a lifetime used by the second component.
// The second comparison must use the updated type.
#[charon::borrow_check(should_fail, does_fail)]
fn mutable_loan_in_first_field() -> u32 {
    let mut p: (Box<u32>, Option<&u32>) = (Box::new(42), None);
    p.1 = Some(shared(&mut *p.0));
    let selected = selected(&p);
    drop(p.0);
    match selected { Some(r) => *r, None => 0 }
}

#[charon::borrow_check(should_fail, does_fail)]
fn shared_loan_in_first_field() -> u32 {
    let mut p: (Box<u32>, Option<&u32>) = (Box::new(42), None);
    p.1 = Some(&*p.0);
    let selected = selected(&p);
    drop(p.0);
    match selected { Some(r) => *r, None => 0 }
}

// Ending the first component's loans must not discard an unrelated reference.
fn independent_borrow() -> u32 {
    let value = 42;
    let p = (Box::new(0), Some(&value));
    let selected = selected(&p);
    drop(p.0);
    match selected { Some(r) => *r, None => 0 }
}
