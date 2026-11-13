//@ charon-args=--charon-borrow-check --hide-marker-traits

trait HasValue {
    type Value;
}

fn reference<'a, T: HasValue<Value = &'a u32>>(x: T::Value) -> &'a u32 {
    x
}

// Resolve a projection below both a reference and a function-pointer binder.
fn function_pointer<'a, T: HasValue<Value = &'a u32>>(
    f: for<'b> fn(&'b T::Value),
) -> for<'b> fn(&'b &'a u32) {
    f
}

impl<'a> HasValue for &'a u32 {
    type Value = &'a u32;
}

fn identity<T: HasValue>(x: T::Value) -> T::Value {
    x
}

fn call<'a>(x: &'a u32) -> u32 {
    let y = identity::<&'a u32>(x);
    *y
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_extend<'a, T: HasValue<Value = &'a u32>>(x: T::Value) -> &'static u32 {
    x
}

// Instantiating a generic function exposes projections below the function-pointer binder.
trait Lending {
    type Item<'a>;
}

struct Lender;
impl Lending for Lender {
    type Item<'a> = &'a u32;
}

fn lend<'a, T: Lending>(anchor: &'a (), value: T::Item<'a>) -> T::Item<'a> {
    value
}

fn bound_projection() -> for<'b> fn(&'b (), &'b u32) -> &'b u32 {
    lend::<Lender>
}

fn nested<T: Lending>(f: for<'a> fn(T::Item<'a>)) {}

fn nested_binders() -> fn(for<'b> fn(&'b u32)) {
    nested::<Lender>
}

trait Next {
    type Next: HasValue;
}

fn projection_chain<'a, T: Next<Next = &'a u32>>(value: <T::Next as HasValue>::Value) -> &'a u32 {
    value
}

fn projected_field<'a, T: HasValue<Value = (&'a u32, u32)>>(value: T::Value) -> &'a u32 {
    identity::<T>(value).0
}

fn projected_mutation<'a, T: HasValue<Value = &'a mut u32>>(mut value: T::Value) {
    let value = identity::<T>(value);
    *value = 42;
}

struct WithValue<T: HasValue> {
    value: T::Value,
}

// Even when the struct type is normalized, projecting its field exposes an associated type.
fn projected_struct_mutation<'a, T: HasValue<Value = &'a mut u32>>(mut value: WithValue<T>) {
    *value.value = 42;
    let reborrow = &mut *value.value;
    *reborrow += 1;
}

struct Callback<T: Lending> {
    callback: for<'a> fn(T::Item<'a>),
}

// Field instantiation exposes an associated type beneath the function-pointer binder.
fn projected_callback(callback: Callback<Lender>, value: &u32) {
    (callback.callback)(value);
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_escape_binder(f: for<'a> fn(&'a u32) -> <Lender as Lending>::Item<'a>) -> &'static u32 {
    let value = 0;
    f(&value)
}

// Using this equality requires instantiating a higher-ranked predicate.
#[charon::borrow_check(should_fail, does_fail)]
fn higher_ranked_equality<T: for<'a> Lending<Item<'a> = &'a u32>>(
    value: &'static u32,
) -> &'static u32 {
    let unit = ();
    lend::<T>(&unit, value)
}

fn nested_value<'x, T: HasValue>(anchor: &'x (), f: for<'y> fn(&'y T::Value)) {}

// `T::Item<'b>: 'a` does not imply `'b: 'a`.
#[charon::borrow_check(should_fail, does_fail)]
fn cannot_infer_projection_argument_outlives<'a, 'b, T: Lending>(
    _: &'a T::Item<'b>,
    x: &'b (),
) -> &'a () {
    x
}

trait HasValueWithArg {
    type Value<T>;
}

// The projection's argument still requires `'b: 'a` for its own well-formedness.
fn projection_argument_has_own_bounds<'a, 'b, T: HasValueWithArg>(
    _: T::Value<&'a &'b ()>,
    x: &'b (),
) -> &'a () {
    x
}

fn scoped_equality<'a, T: HasValue<Value = &'a u32>>() -> for<'x> fn(&'x (), for<'y> fn(&'y &'a u32))
{
    nested_value::<T>
}

fn join<'a, T: HasValue<Value = &'a u32>>(flag: bool, x: T::Value) -> &'a u32 {
    let y = if flag { identity::<T>(x) } else { x };
    y
}

#[charon::borrow_check(should_fail, does_fail)]
fn cannot_extend_call<'a, T: HasValue<Value = &'a u32>>(x: &'a u32) -> &'static u32 {
    identity::<T>(x)
}

fn wrap<T: HasValue>(value: T::Value) -> (T::Value,) {
    (value,)
}

fn end_nested_projection() {
    let mut value = 0;
    let wrapped = wrap::<&u32>(&value);
    let _read = *wrapped.0;
    value = 1;
}

#[charon::borrow_check(should_fail, does_fail)]
fn use_ended_nested_projection() -> u32 {
    let mut value = 0;
    let wrapped = wrap::<&u32>(&value);
    value = 1;
    *wrapped.0
}

fn keep_nested_pointer<T: Lending>(
    f: for<'a> fn(&'a (), for<'b> fn(T::Item<'b>)),
) -> for<'a> fn(&'a (), for<'b> fn(T::Item<'b>)) {
    f
}

// The generic call exposes a projection under two binders. Joining the outer
// function pointers also meets their inputs, including the inner function pointer.
fn join_nested_pointers(
    flag: bool,
    f: for<'a> fn(&'a (), for<'b> fn(&'b u32)),
    g: for<'a> fn(&'a (), for<'b> fn(&'b u32)),
) -> for<'a> fn(&'a (), for<'b> fn(&'b u32)) {
    let f = keep_nested_pointer::<Lender>(f);
    let selected = if flag { f } else { g };
    keep_nested_pointer::<Lender>(selected)
}

fn require_static_value<T: HasValue>(value: T::Value)
where
    (T::Value,): 'static,
{
}

// Checking the outlives bound must expose the reference hidden inside the tuple.
#[charon::borrow_check(should_fail, does_fail)]
fn cannot_hide_nested_lifetime<'a, T: HasValue<Value = &'a u32>>(value: T::Value) {
    require_static_value::<T>(value);
}
