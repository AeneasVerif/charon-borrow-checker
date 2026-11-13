//@ charon-args=--charon-borrow-check --hide-marker-traits

// BC-AUDIT-08: a proof of T: Tr may mention 'b without T containing 'b.
trait Tr {}
trait Sub<'b>: Tr {}
struct Holder<T: Tr>(T);
trait Exploit<'b> {
    fn extend<'a>(&'a self, y: &'b i32) -> &'a i32;
}
impl<'b, T: Sub<'b>> Exploit<'b> for Holder<T> {
    #[charon::borrow_check(should_fail, does_fail)]
    fn extend<'a>(&'a self, y: &'b i32) -> &'a i32 {
        y
    }
}

// Same, using the Sized proof carried by a slice.
trait SubSized<'b>: Sized {}
impl<'b, T: ?Sized + SubSized<'b>> Exploit<'b> for [T] {
    #[charon::borrow_check(should_fail, does_fail)]
    fn extend<'a>(&'a self, y: &'b i32) -> &'a i32 {
        y
    }
}
