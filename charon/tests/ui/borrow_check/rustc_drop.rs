//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reductions from rustc's UI tests and the follow-up audit.

mod drop_borrowed_mutation {
    fn read(_: u32) {}
    struct D<'a>(&'a u32);
    impl Drop for D<'_> {
        fn drop(&mut self) {
            read(*self.0);
        }
    }
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() {
        let mut x = 1;
        let d = D(&x);
        x = 2;
    }
}

mod dangling_drop {
    fn read(_: u32) {}
    struct D<'a>(&'a u32);
    impl Drop for D<'_> {
        fn drop(&mut self) {
            read(*self.0);
        }
    }
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad() {
        let d;
        {
            let x = 1;
            d = D(&x);
        }
        drop(d);
    }
}

mod move_from_drop {
    struct D<T>(T);
    impl<T> Drop for D<T> {
        fn drop(&mut self) {}
    }
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad<T>(d: D<T>) -> T {
        d.0
    }
}
