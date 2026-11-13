//@ charon-args=--charon-borrow-check --hide-marker-traits

trait Produces {
    type Item;
    fn produce() -> Self::Item;
}

trait Factory<'a> {
    type Maker: Produces<Item = &'a u32>;
}

// The equality is declared on Factory, not on this function.
#[charon::borrow_check(should_pass, does_pass)]
fn inherited<'a, T: Factory<'a>>() -> &'a u32 {
    T::Maker::produce()
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_extend<'a, T: Factory<'a>>() -> &'static u32 {
    T::Maker::produce()
}

trait Nested<'a> {
    type Factory: Factory<'a>;
}

#[charon::borrow_check(should_pass, does_pass)]
fn nested<'a, T: Nested<'a>>() -> &'a u32 {
    <<T::Factory as Factory<'a>>::Maker as Produces>::produce()
}
