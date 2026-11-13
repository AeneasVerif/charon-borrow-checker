//@ charon-args=--charon-borrow-check --hide-marker-traits

#[charon::borrow_check(should_pass, does_fail)]
pub fn read_guard(x: Option<String>) -> usize {
    match x {
        Some(s) if s.len() > 0 => s.len(),
        _ => 0,
    }
}

pub fn copy_guard(x: Option<u32>, guard: bool) -> u32 {
    match x {
        Some(n) if guard => n,
        _ => 0,
    }
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn change_while_borrowed(mut x: Option<String>) {
    match x {
        Some(ref s)
            if {
                x = None;
                !s.is_empty()
            } => {}
        _ => {}
    }
}
