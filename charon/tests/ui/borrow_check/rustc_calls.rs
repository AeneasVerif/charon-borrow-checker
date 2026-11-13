//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from rustc's UI tests and the follow-up audit.

mod dangling_call_read_expr {
    fn read(x: &u32) -> u32 {
        *x
    }
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() -> u32 {
        read({
            let x = 1;
            &x
        })
    }
}

mod arg_invalidation {
    fn read(x: &u32, _: ()) -> u32 {
        *x
    }
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() -> u32 {
        let mut x = 1;
        read(&x, {
            x = 2;
        })
    }
}

mod callee_valid_arg {
    fn read(x: &u32) -> u32 {
        *x
    }
    pub fn good() -> u32 {
        let x = 1;
        read(&x)
    }
}

mod trait_proof_regions {
    trait Trait<'a> {}

    fn require<'a, T: Trait<'a>>(_: &'a (), _: &T) {}

    #[charon::borrow_check(should_fail, does_fail)]
    fn missing_relation<'a, 'b, T: Trait<'a>>(anchor: &'b (), value: &T) {
        require(anchor, value)
    }
}
