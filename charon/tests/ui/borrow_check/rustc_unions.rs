//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from rustc's UI tests and the follow-up audit.

mod union_fields {
    pub union U {
        a: u32,
        b: u32,
    }
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad(x: &mut U) -> u32 {
        unsafe {
            let r = &x.a;
            x.b = 1;
            *r
        }
    }

    #[charon::borrow_check(should_pass, does_fail)]
    pub fn write(x: &mut U) {
        x.a = 1;
    }
}

mod struct_fields_control {
    pub struct S {
        a: u32,
        b: u32,
    }
    pub fn good(x: &mut S) -> u32 {
        let r = &x.a;
        x.b = 1;
        *r
    }
}
