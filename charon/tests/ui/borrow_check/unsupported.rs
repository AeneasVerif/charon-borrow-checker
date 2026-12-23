//@ charon-args=--charon-borrow-check --hide-marker-traits
struct Cat;

impl Cat {
    fn observe(&self) {}

    fn update(&mut self, _: ()) {}
}

fn two_phase_borrow() {
    let mut cat = Cat;
    cat.update(cat.observe());
}

// A reserved mutable borrow already forbids a competing mutable borrow,
// even when the competing borrow ends before activation.
#[charon::borrow_check(should_fail, does_fail)]
fn two_phase_competing_mutable_borrow() {
    let mut cat = Cat;
    cat.update(cat.update(()));
}

// A shared borrow created during reservation must end before activation.
#[charon::borrow_check(should_fail, does_fail)]
fn two_phase_shared_borrow_through_activation() {
    let mut cat = Cat;
    let shared;
    cat.update({
        shared = &cat;
    });
    shared.observe();
}

fn unique_immutable_borrow() {
    let mut value = 0;
    let reference = &mut value;
    let _closure = || *reference += 1;
}

fn shallow_borrow(value: Option<u32>, guard: bool) {
    match value {
        Some(_) if guard => {}
        _ => {}
    }
}

#[charon::borrow_check(should_pass, does_fail)]
fn higher_ranked_function_pointer_subtyping(function: for<'a> fn(&'a u32)) -> fn(&'static u32) {
    function
}
