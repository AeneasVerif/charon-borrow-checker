//@ charon-args=--charon-borrow-check --hide-marker-traits

fn call<F: Fn() -> i32>(f: F) -> i32 {
    f()
}

#[charon::borrow_check(should_pass, does_pass)]
fn call_object(f: &dyn Fn() -> i32) -> i32 {
    call(f)
}

fn call_mut<F: FnMut() -> i32>(mut f: F) -> i32 {
    f()
}

#[charon::borrow_check(should_pass, does_pass)]
fn call_mut_object(f: &mut dyn FnMut() -> i32) -> i32 {
    call_mut(f)
}

fn call_ref<'a, F: Fn() -> &'a u32>(f: F) -> &'a u32 {
    f()
}

#[charon::borrow_check(should_pass, does_pass)]
fn return_reference<'a>(f: &dyn Fn() -> &'a u32) -> &'a u32 {
    call_ref(f)
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_extend<'a>(f: &dyn Fn() -> &'a u32) -> &'static u32 {
    call_ref(f)
}
