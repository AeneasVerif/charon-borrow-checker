//@ charon-args=--charon-borrow-check --hide-marker-traits

// BC-AUDIT-09: normalizing Self: 'a must not include lifetimes from trait proofs.
trait Tr {}
trait Sub<'b>: Tr {}
struct Holder<T: Tr>(T);
fn require<'a, 'b: 'a>() {}
impl<'b, T: Sub<'b>> Holder<T> {
    #[charon::borrow_check(should_fail, does_fail)]
    fn check<'a>(&self)
    where
        Self: 'a,
    {
        require::<'a, 'b>();
    }
}
fn contained_lifetime<'a, 'b>()
where
    &'b i32: 'a,
{
    require::<'a, 'b>();
}
