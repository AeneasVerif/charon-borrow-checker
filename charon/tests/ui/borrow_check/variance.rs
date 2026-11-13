//@ charon-args=--charon-borrow-check --hide-marker-traits

struct LifetimeCovariant<'a>(&'a u32);
struct LifetimeInvariant<'a>(fn(&'a u32) -> &'a u32);
struct LifetimeContravariant<'a>(fn(&'a u32));

fn static_shorten_positive<'a>(x: &'static u32) -> &'a u32 {
    x
}

fn static_bound_positive<'a: 'static>(x: &'a u32) -> &'static u32 {
    x
}

fn static_bound_implies_outlives_positive<'a: 'static, 'b>(x: &'a u32) -> &'b u32 {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn static_extend_negative<'a>(x: &'a u32) -> &'static u32 {
    x
}

fn requires_static(_: &'static u32) {}

// Signature constraints must be checked even when there is no return or panic.
#[charon::borrow_check(should_fail, does_fail)]
fn static_extend_diverging_negative<'a>(x: &'a u32) {
    requires_static(x);
    loop {}
}

#[charon::borrow_check(should_fail, does_fail)]
fn static_extend_panic_negative<'a>(x: &'a u32) {
    requires_static(x);
    panic!();
}

#[charon::borrow_check(should_fail, does_fail)]
fn outlives_multiple_returns_negative<'a, 'b>(x: &'a u32, y: &'b u32, choose: bool) -> &'b u32 {
    if choose {
        return y;
    }
    x
}

fn lifetime_covariant_positive<'long: 'short, 'short>(
    x: LifetimeCovariant<'long>,
) -> LifetimeCovariant<'short> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn lifetime_covariant_negative<'long: 'short, 'short>(
    x: LifetimeCovariant<'short>,
) -> LifetimeCovariant<'long> {
    x
}

fn lifetime_invariant_identity<'a>(x: LifetimeInvariant<'a>) -> LifetimeInvariant<'a> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn lifetime_invariant_shorten_negative<'long: 'short, 'short>(
    x: LifetimeInvariant<'long>,
) -> LifetimeInvariant<'short> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn lifetime_invariant_extend_negative<'long: 'short, 'short>(
    x: LifetimeInvariant<'short>,
) -> LifetimeInvariant<'long> {
    x
}

fn lifetime_contravariant_positive<'long: 'short, 'short>(
    x: LifetimeContravariant<'short>,
) -> LifetimeContravariant<'long> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn lifetime_contravariant_negative<'long: 'short, 'short>(
    x: LifetimeContravariant<'long>,
) -> LifetimeContravariant<'short> {
    x
}

struct TypeCovariant<T>(T);
struct TypeInvariant<T>(fn(T) -> T);
struct TypeContravariant<T>(fn(T));

fn type_covariant_positive<'long: 'short, 'short>(
    x: TypeCovariant<&'long u32>,
) -> TypeCovariant<&'short u32> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn type_covariant_negative<'long: 'short, 'short>(
    x: TypeCovariant<&'short u32>,
) -> TypeCovariant<&'long u32> {
    x
}

fn type_invariant_identity<'a>(x: TypeInvariant<&'a u32>) -> TypeInvariant<&'a u32> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn type_invariant_shorten_negative<'long: 'short, 'short>(
    x: TypeInvariant<&'long u32>,
) -> TypeInvariant<&'short u32> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn type_invariant_extend_negative<'long: 'short, 'short>(
    x: TypeInvariant<&'short u32>,
) -> TypeInvariant<&'long u32> {
    x
}

fn type_contravariant_positive<'long: 'short, 'short>(
    x: TypeContravariant<&'short u32>,
) -> TypeContravariant<&'long u32> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn type_contravariant_negative<'long: 'short, 'short>(
    x: TypeContravariant<&'long u32>,
) -> TypeContravariant<&'short u32> {
    x
}

// The two contravariant positions compose to make `T` covariant.
struct DoubleContravariant<T>(fn(TypeContravariant<T>));

fn double_contravariant_positive<'long: 'short, 'short>(
    x: DoubleContravariant<&'long u32>,
) -> DoubleContravariant<&'short u32> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn double_contravariant_negative<'long: 'short, 'short>(
    x: DoubleContravariant<&'short u32>,
) -> DoubleContravariant<&'long u32> {
    x
}

struct Mixed<'co, 'inv, 'contra>(&'co u32, fn(&'inv u32) -> &'inv u32, fn(&'contra u32));

fn mixed_positive<'long: 'short, 'short, 'same>(
    x: Mixed<'long, 'same, 'short>,
) -> Mixed<'short, 'same, 'long> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn mixed_covariant_negative<'long: 'short, 'short, 'inv, 'contra>(
    x: Mixed<'short, 'inv, 'contra>,
) -> Mixed<'long, 'inv, 'contra> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn mixed_invariant_negative<'long: 'short, 'short, 'co, 'contra>(
    x: Mixed<'co, 'long, 'contra>,
) -> Mixed<'co, 'short, 'contra> {
    x
}

#[charon::borrow_check(should_fail, does_fail)]
fn mixed_contravariant_negative<'long: 'short, 'short, 'co, 'inv>(
    x: Mixed<'co, 'long, 'inv>,
) -> Mixed<'co, 'short, 'inv> {
    x
}

fn join_lifetime_covariant_positive<'long: 'short, 'short>(
    b: bool,
    x: LifetimeCovariant<'long>,
    y: LifetimeCovariant<'short>,
) -> LifetimeCovariant<'short> {
    let z;
    if b {
        z = x;
    } else {
        z = y;
    }
    z
}

fn join_lifetime_invariant_identity<'a>(
    b: bool,
    x: LifetimeInvariant<'a>,
    y: LifetimeInvariant<'a>,
) -> LifetimeInvariant<'a> {
    let z;
    if b {
        z = x;
    } else {
        z = y;
    }
    z
}

#[charon::borrow_check(should_fail, does_fail)]
fn join_lifetime_invariant_negative<'long: 'short, 'short>(
    b: bool,
    x: LifetimeInvariant<'long>,
    y: LifetimeInvariant<'short>,
) -> LifetimeInvariant<'short> {
    let z;
    if b {
        z = x;
    } else {
        z = y;
    }
    z
}

fn join_lifetime_contravariant_positive<'long: 'short, 'short>(
    b: bool,
    x: LifetimeContravariant<'long>,
    y: LifetimeContravariant<'short>,
) -> LifetimeContravariant<'long> {
    let z;
    if b {
        z = x;
    } else {
        z = y;
    }
    z
}

fn join_type_contravariant_positive<'long: 'short, 'short>(
    b: bool,
    x: TypeContravariant<&'long u32>,
    y: TypeContravariant<&'short u32>,
) -> TypeContravariant<&'long u32> {
    let z;
    if b {
        z = x;
    } else {
        z = y;
    }
    z
}

fn discard_function_pointer<'a>(f: fn(&'a u32)) {
    let _ = f;
}

#[charon::borrow_check(should_fail, does_fail)]
fn function_pointer_contravariant_negative<'long, 'short>(f: fn(&'short u32)) -> fn(&'long u32) {
    f
}

fn function_pointer_contravariant_positive<'long: 'short, 'short>(
    f: fn(&'short u32),
) -> fn(&'long u32) {
    f
}

fn function_pointer_binder_positive(f: for<'a> fn(&'a u32)) -> for<'b> fn(&'b u32) {
    f
}

fn function_pointer_binder_outer_positive<'long: 'short, 'short>(
    f: for<'a> fn(&'short u32, &'a u32),
) -> for<'a> fn(&'long u32, &'a u32) {
    f
}

// Requires instantiating a higher-ranked lifetime with an outer lifetime.
#[charon::borrow_check(should_pass, does_fail)]
fn function_pointer_binder_to_outer_positive<'a>(f: for<'b> fn(&'b u32)) -> fn(&'a u32) {
    f
}

// Requires relating binders with different arities.
#[charon::borrow_check(should_pass, does_fail)]
fn function_pointer_binder_arity_positive(
    f: for<'a> fn(&'a u32, &'a u32),
) -> for<'a, 'b> fn(&'a u32, &'b u32) {
    f
}

fn join_mixed_positive<'long: 'short, 'short, 'same>(
    b: bool,
    x: Mixed<'long, 'same, 'short>,
    y: Mixed<'short, 'same, 'long>,
) -> Mixed<'short, 'same, 'long> {
    let z;
    if b {
        z = x;
    } else {
        z = y;
    }
    z
}
