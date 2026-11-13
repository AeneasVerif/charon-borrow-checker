//@ charon-args=--charon-borrow-check --hide-marker-traits

trait Trait<'a> {
    fn get(&self) -> &'a u32;
    fn get_from(&self, value: &'a u32) -> &'a u32;
}

// Instantiating a local higher-ranked clause.
#[charon::borrow_check(should_pass, does_pass)]
fn clause<'a, T: for<'b> Trait<'b>>(x: &T) -> &'a u32 {
    x.get()
}

trait Parent: for<'a> Trait<'a> {}

// Instantiating a higher-ranked supertrait clause.
#[charon::borrow_check(should_pass, does_pass)]
fn parent_clause<'a, T: Parent>(x: &T) -> &'a u32 {
    x.get()
}

trait HasItem {
    type Item<U>: for<'b> Trait<'b>;
}

// Instantiating a higher-ranked clause on an associated type.
#[charon::borrow_check(should_pass, does_pass)]
fn item_clause<'a, T: HasItem>(x: &T::Item<()>) -> &'a u32 {
    x.get()
}

// The instantiated lifetime must relate the input and output of the method.
#[charon::borrow_check(should_pass, does_pass)]
fn clause_input<'a, T: for<'b> Trait<'b>>(x: &T, value: &'a u32) -> &'a u32 {
    x.get_from(value)
}

#[charon::borrow_check(should_fail, does_fail)]
fn clause_leak<'a, 'b, T: for<'c> Trait<'c>>(x: &T, value: &'a u32) -> &'b u32 {
    x.get_from(value)
}

#[charon::borrow_check(should_fail, does_fail)]
fn parent_clause_leak<'a, 'b, T: Parent>(x: &T, value: &'a u32) -> &'b u32 {
    x.get_from(value)
}

#[charon::borrow_check(should_fail, does_fail)]
fn item_clause_leak<'a, 'b, T: HasItem>(x: &T::Item<()>, value: &'a u32) -> &'b u32 {
    x.get_from(value)
}

// Ordinary generic arguments on a trait or GAT don't instantiate a higher-ranked clause.
fn ordinary_clause<'a, T: Trait<'a>>(x: &T) -> &'a u32 {
    x.get()
}

trait OrdinaryParent<'a>: Trait<'a> {}

fn ordinary_parent_clause<'a, T: OrdinaryParent<'a>>(x: &T) -> &'a u32 {
    x.get()
}

trait OrdinaryItem {
    type Item<U>: Trait<'static>;
}

fn ordinary_item_clause<T: OrdinaryItem>(x: &T::Item<()>) -> &'static u32 {
    x.get()
}

trait Family<'a> {
    type Item;
}

#[charon::borrow_check(should_pass, does_fail)]
fn signature_projection<'a, T>(x: <T as Family<'a>>::Item) -> <T as Family<'a>>::Item
where
    <T as Family<'a>>::Item: Trait<'a>,
    T: for<'b, 'unused> Family<'b>,
{
    x
}
