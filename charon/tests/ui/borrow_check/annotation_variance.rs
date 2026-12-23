//@ charon-args=--charon-borrow-check

#[charon::borrow_check(should_pass, does_pass)]
fn shorten_box<'a>(value: Box<&'static u32>) -> Box<&'a u32> {
    value
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_lengthen_box<'a>(value: Box<&'a u32>) -> Box<&'static u32> {
    value
}

struct Consumer<T>(fn(T));

#[charon::borrow_check(should_pass, does_pass)]
fn lengthen_consumer<'short, 'long: 'short>(
    value: Consumer<&'short ()>,
) -> Consumer<&'long ()> {
    value
}

trait Trait {}

struct Object<'a> {
    field: &'a Box<dyn Trait + 'a>,
}

#[charon::borrow_check(should_pass, does_pass)]
fn shorten_object<'a>(value: &'a Box<dyn Trait>, mut object: Object<'a>) {
    object.field = value;
}

trait Constant<'a> {
    const VALUE: &'a u32;
}

impl<'a> Constant<'a> for () {
    const VALUE: &'a u32 = &22;
}

#[charon::borrow_check(should_pass, does_pass)]
fn reference_constant_pattern() {
    let value = 22;
    match &value {
        <() as Constant<'static>>::VALUE => {}
        &_ => {}
    }
}

fn higher_ranked<'b>(
    value: Box<for<'a> fn(&'a u32) -> &'static u32>,
) -> Box<for<'a> fn(&'a u32) -> &'b u32> {
    value
}
