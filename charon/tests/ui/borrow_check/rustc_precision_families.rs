//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence

// Extra-precision families from docs/borrow-check-evaluation-results.tsv.
// Each should_pass exception below explains why the rejected Rust source is safe.

// borrowck/borrowck-drop-from-guard.rs: the None arm cannot run after the guard
// consumes the String, because the scrutinee is known to be Some.
#[charon::borrow_check(should_pass, does_pass)]
pub fn move_in_guard() {
    let value = String::from("hello");
    match Some(42) {
        Some(_)
            if {
                drop(value);
                false
            } => {}
        Some(_) => {}
        None => drop(value),
    }
}

// nll/match-cfg-fake-edges2.rs: the only arm using r does not read y.1.
// The lowered matching order never reads the field while its borrow is live.
#[charon::borrow_check(should_pass, does_pass)]
pub fn matching_order(y: &mut (bool, bool)) {
    let r = &mut y.1;
    match y {
        (false, true) => {}
        (true, _) => drop(r),
        (false, _) => {}
    }
}

// match/borrowck-uninhabited.rs: the nested Err arm is impossible after matching Ok.
// Neither a field borrow nor reading the discriminant can change the variant.
#[charon::borrow_check(should_fail, does_fail)]
pub fn incompatible_variants(x: &mut Result<String, String>) {
    match x {
        Ok(y) => match x {
            Err(z) => {
                let _y = y;
                let _z = z;
            }
            _ => {}
        },
        _ => {}
    }
}

mod unreachable_bound {
    fn require_static<T: 'static>() {}

    // nll/issue-54943.rs: the call and its unsatisfied obligation are unreachable.
    #[charon::borrow_check(should_fail, does_fail)]
    pub fn unreachable_call<'a>() {
        return;
        require_static::<&'a u32>();
    }
}

mod associated_bounds {
    pub trait User {
        type Id;
    }
    pub trait Backend {
        type User: User;
    }
    pub struct Session<B: Backend> {
        data: Option<<B::User as User>::Id>,
    }
    pub trait Authorized: Sized {
        type Backend: Backend<User = Self>;
    }

    // dropck/dropck-only-error.rs: Unclear where this stands: rustc finds a type error during
    // dropck due to resolving traits across environments. We don't have this problem because our
    // trait proofs owrk nicely across environments. Arguably a rustc bug.
    #[charon::borrow_check(should_pass, does_pass)]
    pub fn implied_bound<U: Authorized>(session: Session<U::Backend>) {}
}

mod associated_bounds_gat {
    pub trait Ordered {
        type Item: Ord;
    }
    pub trait Clonable {
        type Item: Clone;
    }
    pub trait Container {
        type Value<T: Clone>;
    }
    pub struct Boxed;
    impl Container for Boxed {
        type Value<T: Clone> = Box<T>;
    }
    pub struct Inner<T: Clonable, C: Container> {
        value: C::Value<T::Item>,
    }
    pub struct Outer<T: Ordered, U: Clonable> {
        inner: Inner<U, Boxed>,
        value: T,
    }
    impl<T: Ordered, U: Clonable<Item = T::Item>> Outer<T, U> {
        // dropck/dropck-only-error-gat.rs: Same kind of situation as above.
        #[charon::borrow_check(should_pass, does_pass)]
        pub fn new() -> Self {
            todo!()
        }
    }
}

pub struct List<T> {
    value: T,
    next: Option<Box<List<T>>>,
}

// nll/issue-62007-assign-const-index.rs: advancing the cursor ends its borrow of
// next while the retained references point only to disjoint value fields.
#[charon::borrow_check(should_fail, does_fail)]
pub fn array_cursor<T>(mut list: [&mut List<T>; 2]) -> Vec<&mut T> {
    let mut result = Vec::new();
    loop {
        result.push(&mut list[0].value);
        if let Some(next) = list[0].next.as_mut() {
            list[0] = next;
        } else {
            return result;
        }
    }
}

struct IncrementOnDrop<'a>(&'a mut i32);
impl Drop for IncrementOnDrop<'_> {
    fn drop(&mut self) {
        *self.0 += 1;
    }
}
struct Fields<'a> {
    text: String,
    guard: IncrementOnDrop<'a>,
}

// nll/maybe-initialized-drop-implicit-fragment-drop.rs: the guard is consumed
// before x is assigned. Only the String remains for the implicit destructor.
#[charon::borrow_check(should_pass, does_fail)]
pub fn consumed_field() {
    let mut x = 0;
    let fields = Fields {
        text: String::from("str"),
        guard: IncrementOnDrop(&mut x),
    };
    drop(fields.guard);
    x = 1;
}

// nll/maybe-initialized-drop-with-uninitialized-fragments.rs: no fields remain
// for the implicit destructor after both explicit drops.
#[charon::borrow_check(should_pass, does_pass)]
pub fn consumed_all_fields() {
    let mut x = 0;
    let fields = Fields {
        text: String::from("str"),
        guard: IncrementOnDrop(&mut x),
    };
    drop(fields.text);
    drop(fields.guard);
    x = 1;
}

// nll/polonius/nll-legacy-unnecessary-error.rs: accepted only by Polonius next.
// y retains the original reference; it never borrows z through the reassigned x.
#[charon::borrow_check(should_pass, does_pass)]
pub fn dead_intermediate_loan() -> u32 {
    let mut x: (&u32,) = (&1,);
    let mut y: (&u32,) = (&2,);
    let mut z = 3;
    y.0 = x.0;
    x.0 = &z;
    z += 1;
    *y.0
}
