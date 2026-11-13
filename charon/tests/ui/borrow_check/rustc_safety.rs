//@ no-default-options
//@ charon-args=--charon-borrow-check --hide-marker-traits --reconstruct-panic-calls
//@ rustc-args=-Znext-solver=coherence -Zcrate-attr=feature(register_tool) -Zcrate-attr=register_tool(charon)

// The test defaults exclude core::fmt, which prevents checking the println! in Drop::drop.

#![feature(thread_local)]

// Safety checks from docs/rustc_borrowck_examples.md. The does_pass annotations
// track missing checks; NLL and both Polonius modes reject these cases.

mod drop_before_return {
    pub struct Replace<'a>(&'a mut Box<u32>);
    impl Drop for Replace<'_> {
        fn drop(&mut self) {
            *self.0 = Box::new(0);
        }
    }
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad(x: &mut Box<u32>) -> &u32 {
        let guard = Replace(x);
        &**guard.0
    }
}

mod move_from_observing_drop {
    pub struct D(String);
    impl Drop for D {
        fn drop(&mut self) {
            println!("{}", self.0);
        }
    }
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad(d: D) -> String {
        d.0
    }
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn overwrite_aliased_string(s: &'static mut String) -> u8 {
    let alias: &'static mut String = s;
    let inner: &str = &alias;
    *s = String::new();
    inner.as_bytes()[0]
}

// Currently rejected because the translated return type contains erased lifetimes.
#[charon::borrow_check(should_fail, does_fail)]
pub fn opaque_local(short: u32, out: &'static u32) -> impl std::fmt::Debug {
    if true {
        return &short;
    }
    out
}

mod inherent_bound {
    pub struct Foo<'a, 'b: 'a>(&'a &'b u32);
    impl<'a, 'b> Foo<'a, 'b> {
        fn shorten(_: &'b u32) -> &'a u32 {
            panic!()
        }
    }
    // Even though the method diverges, calling it requires its impl's 'b: 'a bound.
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn bad<'a, 'b>(x: &'b u32) -> &'a u32 {
        Foo::<'a, 'b>::shorten(x)
    }
}

#[thread_local]
static X: u8 = 3;

#[charon::borrow_check(should_fail, does_fail)]
pub fn thread_local_escape() -> &'static u8 {
    &X
}

// Even short borrows are unsupported until we track thread-local loans.
#[charon::borrow_check(should_pass, does_fail)]
pub fn thread_local_short_borrow() -> u8 {
    let r = &X;
    *r
}

static PROCESS_STATIC: u8 = 3;

pub fn process_static_borrow() -> &'static u8 {
    &PROCESS_STATIC
}
