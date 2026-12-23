//@ no-default-options
//@ charon-args=--charon-borrow-check --hide-marker-traits --reconstruct-panic-calls
//@ rustc-args=--edition=2021 -Znext-solver=coherence -Zcrate-attr=feature(register_tool) -Zcrate-attr=register_tool(charon)

// Standalone examples from the rustc UI evaluation (docs/borrow-check-evaluation.md).
// Keep formatting bodies visible, as in the report's configuration.

// nll/polonius/location-insensitive-constraints-issue-70044.rs: both Polonius modes accept.
#[charon::borrow_check(should_pass, does_pass)]
pub fn branch_local_constraints() {
    let mut zero = &mut 0;
    let mut one = 1;
    {
        let mut r = &mut zero;
        let mut y = &mut one;
        r = &mut y;
    }
    println!("{}", one);
    println!("{}", zero);
}

pub enum Pair {
    A(u32, u32),
    B,
}

// match/privately-uninhabited-issue-137999.rs: the known variant cannot change
// through either field reference, and the two u32 fields are disjoint.
#[charon::borrow_check(should_fail, does_fail)]
pub fn disjoint_variant_fields(x: &mut Pair) {
    let a = match x {
        Pair::A(a, _) => a,
        Pair::B => return,
    };
    let b = match x {
        Pair::A(_, b) => b,
        Pair::B => return,
    };
    *a += 1;
    *b += 1;
}

// lifetimes/refcell-in-tail-expr.rs: the successful arm consumes and drops its
// RefMut before cell dies; the error arm contains no guard.
#[charon::borrow_check(should_pass, does_pass)]
pub fn consumed_guard() {
    let cell = std::cell::RefCell::new(0u8);
    if let Ok(mut byte) = cell.try_borrow_mut() {
        *byte = 1;
    }
}

pub enum Single {
    A(u32),
    B,
}

// borrowck/borrowck-anon-fields-variant.rs: rematching must retain the first loan.
#[charon::borrow_check(should_fail, does_fail)]
pub fn overlapping_variant_fields() -> u32 {
    let mut x = Single::A(0);
    let a = match x {
        Single::A(ref mut a) => a,
        Single::B => panic!(),
    };
    let b = match x {
        Single::A(ref mut b) => b,
        Single::B => panic!(),
    };
    *a = 1;
    *b = 2;
    *a
}

// The field override must also survive rematching through a mutable reference.
#[charon::borrow_check(should_fail, does_fail)]
pub fn overlapping_variant_fields_through_mut(x: &mut Pair) -> u32 {
    let a = match x {
        Pair::A(a, _) => a,
        Pair::B => return 0,
    };
    let b = match x {
        Pair::A(b, _) => b,
        Pair::B => return 0,
    };
    *b = 2;
    *a
}

#[charon::borrow_check(should_fail, does_fail)]
pub fn shared_field_loan_across_match(x: &mut Pair) -> u32 {
    let a = match x {
        Pair::A(ref a, _) => a,
        Pair::B => return 0,
    };
    let b = match x {
        Pair::A(b, _) => b,
        Pair::B => return 0,
    };
    *b = 2;
    *a
}

// An incompatible variant is unreachable, but its body still needs borrow-checking.
#[charon::borrow_check(should_fail, does_fail)]
pub fn borrow_error_in_incompatible_variant(x: &Pair) -> u32 {
    match x {
        Pair::A(..) => match x {
            Pair::A(..) => 0,
            Pair::B => {
                let r;
                {
                    let local = 1;
                    r = &local;
                }
                *r
            }
        },
        Pair::B => 0,
    }
}

pub enum Guarded<'a> {
    A(&'a u32),
    B(bool),
}

// Rematching after a mutable borrow establishes the variant again.
pub fn rematch_after_mutation(value: &mut Guarded<'_>) -> u32 {
    let borrowed = &mut *value;
    *borrowed = Guarded::B(false);
    match value {
        Guarded::A(p) => **p,
        Guarded::B(b) => u32::from(*b),
    }
}

pub enum Only {
    Value(u32),
}

// A single-variant enum needs no discriminant test.
pub fn single_variant(value: Only) -> u32 {
    let Only::Value(x) = value;
    x
}

// borrowck/borrowck-mutate-in-guard.rs: both guards are needed for the reproduction.
#[charon::borrow_check(should_fail, does_fail)]
pub fn inactive_variant_after_guards() -> u32 {
    let mut n = 42;
    let mut e = Guarded::A(&mut n);
    match e {
        Guarded::A(_)
            if {
                e = Guarded::B(false);
                false
            } =>
        {
            1
        }
        Guarded::A(_)
            if {
                let y = &mut e;
                *y = Guarded::B(false);
                false
            } =>
        {
            1
        }
        Guarded::A(p) => *p,
        Guarded::B(_) => 2,
    }
}

// borrowck/slice-index-bounds-check-invalidation.rs: replacing x must invalidate
// the first bounds check before the actual row access.
#[charon::borrow_check(should_fail, does_fail)]
pub fn invalidated_bounds_check(mut x: &[&[u32]]) -> u32 {
    let row: &[u32] = &[1, 2, 3];
    let shorter: &[&[u32]] = &[row];
    x[1][{
        x = shorter;
        2
    }]
}

// borrowck/borrowck-binding-mutbl.rs: ordinary vector indexing is valid.
#[charon::borrow_check(should_pass, does_fail)]
pub fn vector_update() {
    let mut x = vec![1];
    x[0] += 1;
}
