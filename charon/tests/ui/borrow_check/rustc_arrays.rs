//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from rustc's UI tests and the follow-up audit.

mod array_element_lifetimes {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad<'a>(x: &'a u32) -> [&'a u32; 2] {
        let y = 1;
        [x, &y]
    }
}

mod array_element_lifetimes_reverse {
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad<'a>(x: &'a u32) -> [&'a u32; 2] {
        let y = 1;
        [&y, x]
    }
}

mod array_elements_control {
    pub fn good<'a>(x: &'a u32, y: &'a u32) -> [&'a u32; 2] {
        [x, y]
    }
}

fn raw_pointer_elements<'a, 'b>(x: *const &'a u32, y: *const &'b u32) {
    let _array = [x, y];
}
