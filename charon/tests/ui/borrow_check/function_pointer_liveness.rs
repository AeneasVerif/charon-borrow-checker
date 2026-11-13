//@ charon-args=--charon-borrow-check --hide-marker-traits

fn evil<'a, 'b>(r: &'a u32, p: (&'b mut Box<u32>,)) -> u32
where
    'a: 'a,
    'b: 'b,
{
    *p.0 = Box::new(0);
    *r
}
fn make_evil<'a, 'b>(_: &'a u32) -> fn(&'a u32, (&'b mut Box<u32>,)) -> u32
where
    'a: 'a,
    'b: 'b,
{
    evil
}
#[charon::borrow_check(should_fail, does_fail)]
fn use_after_free() -> u32 {
    let y = 1;
    let mut b = Box::new(42);
    let tup = (&mut b,);
    let r = &**tup.0;
    make_evil(&y)(r, tup)
}
fn valid_call() -> u32 {
    let y = 1;
    let mut b = Box::new(42);
    let tup = (&mut b,);
    make_evil(&y)(&y, tup)
}
