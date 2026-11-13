//@ charon-args=--charon-borrow-check --hide-marker-traits

// Exercise temporarily incompatible contents restored before the mutable borrow ends.
// Fixed local types now require the contents to be compatible at every update.
#[charon::borrow_check(should_fail, does_fail)]
fn temporary_incompatible_reference<'a, 'b>(
    p: &mut &'a u32,
    temporary: &'b u32,
    final_value: &'a u32,
) {
    *p = temporary;
    *p = final_value;
}

fn temporary_compatible_reference<'a, 'b: 'a>(
    p: &mut &'a u32,
    temporary: &'b u32,
    final_value: &'a u32,
) {
    *p = temporary;
    *p = final_value;
}

fn nested_reborrow(p: &mut u32) {
    let q = &mut *p;
    *q += 1;
    *p += 1;
}

// Likewise, exercise moving out and restoring before the mutable borrow ends.
struct Value;
#[charon::borrow_check(should_fail, does_fail)]
fn temporary_bottom(p: &mut Value) {
    let value = *p;
    *p = value;
}

// Reading `slot` ends the mutable borrow. Its current contents must already
// outlive the reference it promises to restore.
fn restore_on_read<'a>(initial: &'a u32, replacement: &'a u32) -> &'a u32 {
    let mut slot = initial;
    let p = &mut slot;
    *p = replacement;
    slot
}
