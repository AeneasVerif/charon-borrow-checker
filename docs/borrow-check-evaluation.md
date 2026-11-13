# Borrow-checker evaluation against rustc

We want to evaluate Charon's `--charon-borrow-check` on the rustc test suite.

## Test source

This survey uses rustc revision `923c95cdf5ba65cea505aa2ea829f578e1506ed8`, pinned in
[nix/rustc-tests.nix](../nix/rustc-tests.nix). All directory names below are relative to
`tests/ui/`.

We selected the following directories that likely related to borrow-checking:

### Core directories

- `borrowck/`
- `nll/`
- `moves/`
- `move-expr/`
- `liveness/`
- `lifetimes/`
- `regions/`
- `dropck/`
- `drop/`
- `closures/`
- `unboxed-closures/`

### Patterns, places, and control flow

- `pattern/`
- `binding/`
- `match/`
- `or-patterns/`
- `destructuring-assignment/`
- `let-else/`
- `loops/`
- `for-loop-while/`
- `array-slice-vec/`
- `coercion/`
- `deref/`
- `overloaded/`
- `autoref-autoderef/`
- `union/`
- `functional-struct-update/`
- `mut/`
- `thread-local/`
- `static/`
- `statics/`
- `rfcs/rfc-0107-bind-by-move-pattern-guards/`,

### Lifetime and feature interactions

- `implied-bounds/`
- `higher-ranked/`
- `late-bound-lifetimes/`
- `variance/`
- `generic-associated-types/`
- `associated-types/`
- `associated-type-bounds/`
- `object-lifetime/`
- `rfcs/rfc-2093-infer-outlives/`,

### Other places worth mining


## Running the evaluation

```sh
cargo build --release --bins --manifest-path charon/Cargo.toml
python3 nix/borrow-check-evaluation.py
```

The script gets the pinned source using `nix`
and reads the directory lists above. It reuses the directive
and revision parser in [nix/rustc-tests.py](../nix/rustc-tests.py).
Each test file may give rise to several "revision" with its own options.
Below, we count individual revisions.

Each run saves results, summaries and logs to `charon/target/borrow-check-evaluation/`.

### Keeping borrow-checking statements in elaborated MIR

By default, rustc erases a bunch of borrowck-relevant information in elaborated MIR.
We want to use elaborated MIR to borrow-check function bodies with accurate drops,
so we use a forked rustc, where we tweaked the `CleanupPostBorrowck` pass to leave some information
in the later MIR phase, namely user type annotations and fake borrows.

## Comparison procedure

1. Run rustc with the test's original flags, with all three borrow-checking modes: NLL, Polonius
   Alpha, and Polonius legacy;
2. Run Charon with `--preset borrow-check --error-on-warnings
   --reconstruct-panic-calls --no-serialize`. This checks whether translation succeeds without
   running Charon's borrow-checker;
3. Run Charon with the same flags plus `--charon-borrow-check`. This runs Charon's borrow-checker;

The runner adds `-Znext-solver=coherence` before test flags to match rustc's default test suite
settings, as well as `--emit=metadata`, `-Awarnings`, and `-Zthreads=1`.

When rustc errors, we distinguish borrow-checking errors from other errors by their error codes and
specific strings in the output.
See `RUSTC_BORROW_CODES` and `RUSTC_BORROW_MESSAGES` in `borrow-check-evaluation.py`,

When Charon errors, we distinguish borrow-checking errors from other errors by looking for
a specific string in the output, see `borrow-check-evaluation.py`, `def classify`.
We also use exit codes to distinguish errors coming from rustc queries refusing invalid code versus
Charon causing extra errors.

- **Charon and rustc agree:** means they both accept or both reject this case; if either Polonius
  mode accepts, that counts as accepting.
- **Charon could not process this test:** means that Charon could not process this code, either
  because of an error during translation before reaching borrow-checking, unsupported build
  settings, or encountered a crash or timeout.
- **Charon unsupported borrowck feature:** Charon succeeded in translating the code, but
  borrow-checking encountered an unsupported feature, such as slice patterns.
- **Charon failed to run borrow-checking:** Charon succeeded in translating the code, but
  borrow-checking encountered another error like a panic or timeout.
- **Rustc borrow-check error; Charon accepts:** these are hand-sorted into three categories:
  - "sound" means cases where Charon is more precise, as allowed by BC;
  - "benign" means cases where Charon is missing information or a non-borrow-check test that would
    reject this test, but otherwise does the right thing;
  - "unsound" means cases where Charon accepts code that can cause UB in safe code, and not because
    of missing information as above.
- **Rustc other error; Charon accepts:** rustc reports at least one other error. This also includes
  cases with a mix of borrow-check and other errors.
- The other buckets are self-explanatory.

## Latest full evaluation: 2026-11-11

Evaluated the **4,274 cases** found in the directories listed above with Charon
`2a6ef6c91`; see [the detailed results](rustc_borrowck_results.tsv).

| Bucket | Cases |
| --- | ---: |
| Charon could not process this test (K) | 818 |
| Charon unsupported borrowck feature (M) | 307 |
| Charon and rustc agree | 3027 |
| Rustc borrow-check error; Charon accepts (unsound) | 0 |
| Rustc borrow-check error; Charon accepts (sound) | 4 |
| Rustc borrow-check error; Charon accepts (benign) | 11 |
| Rustc other error; Charon accepts | 11 |
| NLL or Polonius alpha accepts; Charon borrow-check error | 85 |
| Polonius legacy accepts; Charon and Polonius alpha borrow-check error | 6 |
| Charon failed to run borrow-checking | 5 |
| **Total** | **4274** |

## Sound (4)

### closures/issue-113087.rs

We notice that the closure's implicit lifetime can be         freely subtyped, which allows more flexibility than rustc

```rust
fn some_fn<'a>(_: &'a i32, _: impl FnOnce(&'a i32)) {}

fn main() {
    let some_closure = |_| {};

    for a in [1] {
        some_fn(&a, |c| { //~ ERROR does not live long enough
            some_closure(c);
        });
    }
}
```

```text
error[E0597]: `a` does not live long enough
  --> closures/issue-113087.rs:7:17
   |
 6 |     for a in [1] {
   |         - binding `a` declared here
 7 |         some_fn(&a, |c| { //~ ERROR does not live long enough
   |                 ^^ borrowed value does not live long enough
 8 |             some_closure(c);
   |             ------------ borrow later captured here by closure
 9 |         });
10 |     }
   |     - `a` dropped here while still borrowed
```

### lifetimes/lifetime-errors/e0621-mut-ref-aliases-pointee-lifetime.rs

We replace a slice with a reborrow of itself.

```rust
// Regression test for #156682
// E0621 should not suggest `&'a mut Buffer<'a>`, which would alias the outer
// reference's lifetime with one already used inside the pointee.

pub struct Buffer<'a> {
    buf: &'a mut [u8],
}

pub fn foo<'a>(buffer: &mut Buffer<'a>) {
    buffer.buf = &mut buffer.buf[..];
    //~^ ERROR explicit lifetime required in the type of `buffer`
}

pub struct Wrapper<'a> {
    inner: Buffer<'a>,
}

pub fn baz<'a>(wrapper: &mut Wrapper<'a>) {
    wrapper.inner.buf = &mut wrapper.inner.buf[..];
    //~^ ERROR explicit lifetime required in the type of `wrapper`
}

fn main() {}
```

```text
error[E0621]: explicit lifetime required in the type of `buffer`
  --> lifetimes/lifetime-errors/e0621-mut-ref-aliases-pointee-lifetime.rs:10:5
   |
10 |     buffer.buf = &mut buffer.buf[..];
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ lifetime `'a` required
   |
   = help: see <https://doc.rust-lang.org/nomicon/borrow-splitting.html> for more information about lifetime errors related to mutable references

error[E0621]: explicit lifetime required in the type of `wrapper`
  --> lifetimes/lifetime-errors/e0621-mut-ref-aliases-pointee-lifetime.rs:19:5
   |
19 |     wrapper.inner.buf = &mut wrapper.inner.buf[..];
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^^ lifetime `'a` required
   |
   = help: see <https://doc.rust-lang.org/nomicon/borrow-splitting.html> for more information about lifetime errors related to mutable references
```

### lifetimes/refcell-in-tail-expr.rs.edition2021

We correctly detect that no value that borrows the thing is left.

```rust
//@ revisions: edition2021 edition2024
//@ [edition2021] edition: 2021
//@ [edition2024] edition: 2024
//@ [edition2024] check-pass

fn main() {
    let cell = std::cell::RefCell::new(0u8);

    if let Ok(mut byte) = cell.try_borrow_mut() {
        //[edition2021]~^ ERROR: `cell` does not live long enough
        *byte = 1;
    }
}
```

```text
error[E0597]: `cell` does not live long enough
  --> lifetimes/refcell-in-tail-expr.rs:9:27
   |
 7 |     let cell = std::cell::RefCell::new(0u8);
   |         ---- binding `cell` declared here
 8 |
 9 |     if let Ok(mut byte) = cell.try_borrow_mut() {
   |                           ^^^^-----------------
   |                           |
   |                           borrowed value does not live long enough
   |                           a temporary with access to the borrow is created here ...
...
13 | }
   | -
   | |
   | `cell` dropped here while still borrowed
   | ... and the borrow might be used here, when that temporary is dropped and runs the destructor for type `Result<RefMut<'_, u8>, BorrowMutError>`
   |
help: consider adding semicolon after the expression so its temporaries are dropped sooner, before the local variables declared by the block are dropped
   |
12 |     };
   |      +
```

### nll/maybe-initialized-drop-with-uninitialized-fragments.rs

We correctly detect that no value that borrows the thing is left.

```rust
#![allow(warnings)]

struct Wrap<'p> { p: &'p mut i32 }

impl<'p> Drop for Wrap<'p> {
    fn drop(&mut self) {
        *self.p += 1;
    }
}

struct Foo<'p> { a: String, b: Wrap<'p> }

fn main() {
    let mut x = 0;
    let wrap = Wrap { p: &mut x };
    let s = String::from("str");
    let foo = Foo { a: s, b: wrap };
    std::mem::drop(foo.a);
    std::mem::drop(foo.b);
    x = 1; //~ ERROR cannot assign to `x` because it is borrowed [E0506]
    // FIXME ^ This currently errors and it should not.
}
```

```text
error[E0506]: cannot assign to `x` because it is borrowed
  --> nll/maybe-initialized-drop-with-uninitialized-fragments.rs:20:5
   |
15 |     let wrap = Wrap { p: &mut x };
   |                          ------ `x` is borrowed here
...
20 |     x = 1; //~ ERROR cannot assign to `x` because it is borrowed [E0506]
   |     ^^^^^ `x` is assigned to here but it was already borrowed
21 |     // FIXME ^ This currently errors and it should not.
22 | }
   | - borrow might be used here, when `foo` is dropped and runs the destructor for type `Foo<'_>`
```

## Benign (11)

### borrowck/borrowck-drop-from-guard.rs

We're missing some fake control-flow to prevent this.

```rust
fn foo(_:String) {}

fn main()
{
    let my_str = "hello".to_owned();
    match Some(42) {
        Some(_) if { drop(my_str); false } => {}
        Some(_) => {}
        None => { foo(my_str); } //~ ERROR [E0382]
    }

    let my_str = "hello".to_owned();
    match Some(42) {
        Some(_) if let Some(()) = { drop(my_str); None } => {}
        Some(_) => {}
        None => { foo(my_str); } //~ ERROR [E0382]
    }
}
```

```text
error[E0382]: use of moved value: `my_str`
 --> borrowck/borrowck-drop-from-guard.rs:9:23
  |
5 |     let my_str = "hello".to_owned();
  |         ------ move occurs because `my_str` has type `String`, which does not implement the `Copy` trait
6 |     match Some(42) {
7 |         Some(_) if { drop(my_str); false } => {}
  |                           ------ value moved here
8 |         Some(_) => {}
9 |         None => { foo(my_str); } //~ ERROR [E0382]
  |                       ^^^^^^ value used here after move
  |
help: consider cloning the value if the performance cost is acceptable
  |
7 |         Some(_) if { drop(my_str.clone()); false } => {}
  |                                 ++++++++

error[E0382]: use of moved value: `my_str`
  --> borrowck/borrowck-drop-from-guard.rs:16:23
   |
12 |     let my_str = "hello".to_owned();
   |         ------ move occurs because `my_str` has type `String`, which does not implement the `Copy` trait
13 |     match Some(42) {
14 |         Some(_) if let Some(()) = { drop(my_str); None } => {}
   |                                          ------ value moved here
15 |         Some(_) => {}
16 |         None => { foo(my_str); } //~ ERROR [E0382]
   |                       ^^^^^^ value used here after move
   |
help: consider cloning the value if the performance cost is acceptable
   |
14 |         Some(_) if let Some(()) = { drop(my_str.clone()); None } => {}
   |                                                ++++++++
```

### generic-associated-types/bugs/hrtb-implied-3.rs

Charon should reject `trivial_bound`'s signature but we don't currently         check higher-kinded proofs like this outside of borrow-checking bodies.

```rust
trait LendingIterator {
    type Item<'a>
    where
        Self: 'a;
}

impl LendingIterator for &str {
    type Item<'a> = () where Self:'a;
}

fn trivial_bound<I>(_: I)
where
    I: LendingIterator,
    for<'a> I::Item<'a>: Sized,
{
}

fn fails(iter: &str) {
    trivial_bound(iter);
    //~^ ERROR borrowed data escapes
}

fn main() {}
```

```text
error[E0521]: borrowed data escapes outside of function
  --> generic-associated-types/bugs/hrtb-implied-3.rs:19:5
   |
18 | fn fails(iter: &str) {
   |          ----  - let's call the lifetime of this reference `'1`
   |          |
   |          `iter` is a reference that is only valid in the function body
19 |     trivial_bound(iter);
   |     ^^^^^^^^^^^^^^^^^^^
   |     |
   |     `iter` escapes the function body here
   |     argument requires that `'1` must outlive `'static`
   |
note: due to a current limitation of the type system, this implies a `'static` lifetime
  --> generic-associated-types/bugs/hrtb-implied-3.rs:14:5
   |
14 |     for<'a> I::Item<'a>: Sized,
   |     ^^^^^^^^^^^^^^^^^^^^^^^^^^
```

### higher-ranked/subtype/hr-subtype.rs.free_inv_x_vs_free_inv_y

We correctly observe that since the value is `None`, it can freely subtype to         any other `Option<T>`, which does not match how rustc treats type annotations.

```rust
// Targeted tests for the higher-ranked subtyping code.

#![allow(dead_code)]

//@ revisions: bound_a_vs_bound_a
//@ revisions: bound_a_vs_bound_b
//@ revisions: bound_inv_a_vs_bound_inv_b
//@ revisions: bound_co_a_vs_bound_co_b
//@ revisions: bound_a_vs_free_x
//@ revisions: free_x_vs_free_x
//@ revisions: free_x_vs_free_y
//@ revisions: free_inv_x_vs_free_inv_y
//@ revisions: bound_a_b_vs_bound_a
//@ revisions: bound_co_a_b_vs_bound_co_a
//@ revisions: bound_contra_a_contra_b_ret_co_a
//@ revisions: bound_co_a_co_b_ret_contra_a
//@ revisions: bound_inv_a_b_vs_bound_inv_a
//@ revisions: bound_a_b_ret_a_vs_bound_a_ret_a

//@[bound_a_vs_bound_a] check-pass
//@[bound_a_vs_bound_b] check-pass
//@[bound_inv_a_vs_bound_inv_b] check-pass
//@[bound_co_a_vs_bound_co_b] check-pass
//@[free_x_vs_free_x] check-pass
//@[bound_co_a_b_vs_bound_co_a] check-pass
//@[bound_co_a_co_b_ret_contra_a] check-pass
//@[bound_a_b_vs_bound_a] check-pass
//@[bound_contra_a_contra_b_ret_co_a] check-pass

fn gimme<T>(_: Option<T>) {}

struct Inv<'a> {
    x: *mut &'a u32,
}

struct Co<'a> {
    x: fn(&'a u32),
}

struct Contra<'a> {
    x: &'a u32,
}

macro_rules! check {
    ($rev:ident: ($t1:ty, $t2:ty)) => {
        #[cfg($rev)]
        fn subtype<'x, 'y: 'x, 'z: 'y>() {
            gimme::<$t2>(None::<$t1>);
            //[free_inv_x_vs_free_inv_y]~^ ERROR
        }

        #[cfg($rev)]
        fn supertype<'x, 'y: 'x, 'z: 'y>() {
            gimme::<$t1>(None::<$t2>);
            //[bound_a_vs_free_x]~^ ERROR
            //[free_x_vs_free_y]~^^ ERROR
            //[bound_inv_a_b_vs_bound_inv_a]~^^^ ERROR
            //[bound_inv_a_b_vs_bound_inv_a]~| ERROR
            //[bound_a_b_ret_a_vs_bound_a_ret_a]~^^^^^ ERROR
            //[free_inv_x_vs_free_inv_y]~^^^^^^ ERROR
        }
    };
}

// If both have bound regions, they are equivalent, regardless of
// variant.
check! { bound_a_vs_bound_a: (for<'a> fn(&'a u32),
for<'a> fn(&'a u32)) }
check! { bound_a_vs_bound_b: (for<'a> fn(&'a u32),
for<'b> fn(&'b u32)) }
check! { bound_inv_a_vs_bound_inv_b: (for<'a> fn(Inv<'a>),
for<'b> fn(Inv<'b>)) }
check! { bound_co_a_vs_bound_co_b: (for<'a> fn(Co<'a>),
for<'b> fn(Co<'b>)) }

// Bound is a subtype of free.
check! { bound_a_vs_free_x: (for<'a> fn(&'a u32),
fn(&'x u32)) }

// Two free regions are relatable if subtyping holds.
check! { free_x_vs_free_x: (fn(&'x u32),
fn(&'x u32)) }
check! { free_x_vs_free_y: (fn(&'x u32),
fn(&'y u32)) }
check! { free_inv_x_vs_free_inv_y: (fn(Inv<'x>),
fn(Inv<'y>)) }

// Somewhat surprisingly, a fn taking two distinct bound lifetimes and
// a fn taking one bound lifetime can be interchangeable, but only if
// we are co- or contra-variant with respect to both lifetimes.
//
// The reason is:
// - if we are covariant, then 'a and 'b can be set to the call-site
//   intersection;
// - if we are contravariant, then 'a can be inferred to 'static.
check! { bound_a_b_vs_bound_a: (for<'a,'b> fn(&'a u32, &'b u32),
for<'a>    fn(&'a u32, &'a u32)) }
check! { bound_co_a_b_vs_bound_co_a: (for<'a,'b> fn(Co<'a>, Co<'b>),
for<'a>    fn(Co<'a>, Co<'a>)) }
check! { bound_contra_a_contra_b_ret_co_a: (for<'a,'b> fn(Contra<'a>, Contra<'b>) -> Co<'a>,
for<'a>    fn(Contra<'a>, Contra<'a>) -> Co<'a>) }
check! { bound_co_a_co_b_ret_contra_a: (for<'a,'b> fn(Co<'a>, Co<'b>) -> Contra<'a>,
for<'a>    fn(Co<'a>, Co<'a>) -> Contra<'a>) }

// If we make those lifetimes invariant, then the two types are not interchangeable.
check! { bound_inv_a_b_vs_bound_inv_a: (for<'a,'b> fn(Inv<'a>, Inv<'b>),
for<'a>    fn(Inv<'a>, Inv<'a>)) }
check! { bound_a_b_ret_a_vs_bound_a_ret_a: (for<'a,'b> fn(&'a u32, &'b u32) -> &'a u32,
for<'a>    fn(&'a u32, &'a u32) -> &'a u32) }

fn main() {}
```

```text
error: lifetime may not live long enough
  --> higher-ranked/subtype/hr-subtype.rs:48:13
   |
47 |           fn subtype<'x, 'y: 'x, 'z: 'y>() {
   |                      --  -- lifetime `'y` defined here
   |                      |
   |                      lifetime `'x` defined here
48 |               gimme::<$t2>(None::<$t1>);
   |               ^^^^^^^^^^^^^^^^^^^^^^^^^ argument requires that `'x` must outlive `'y`
...
85 | / check! { free_inv_x_vs_free_inv_y: (fn(Inv<'x>),
86 | | fn(Inv<'y>)) }
   | |______________- in this macro invocation
   |
   = help: consider adding the following bound: `'x: 'y`
   = note: requirement occurs because of the type `Inv<'_>`, which makes the generic argument `'_` invariant
   = note: the struct `Inv<'a>` is invariant over the parameter `'a`
   = help: see <https://doc.rust-lang.org/nomicon/subtyping.html> for more information about variance
   = note: this error originates in the macro `check` (in Nightly builds, run with -Z macro-backtrace for more info)

error: lifetime may not live long enough
  --> higher-ranked/subtype/hr-subtype.rs:54:13
   |
53 |           fn supertype<'x, 'y: 'x, 'z: 'y>() {
   |                        --  -- lifetime `'y` defined here
   |                        |
   |                        lifetime `'x` defined here
54 |               gimme::<$t1>(None::<$t2>);
   |               ^^^^^^^^^^^^^^^^^^^^^^^^^ argument requires that `'x` must outlive `'y`
...
85 | / check! { free_inv_x_vs_free_inv_y: (fn(Inv<'x>),
86 | | fn(Inv<'y>)) }
   | |______________- in this macro invocation
   |
   = help: consider adding the following bound: `'x: 'y`
   = note: requirement occurs because of the type `Inv<'_>`, which makes the generic argument `'_` invariant
   = note: the struct `Inv<'a>` is invariant over the parameter `'a`
   = help: see <https://doc.rust-lang.org/nomicon/subtyping.html> for more information about variance
   = note: this error originates in the macro `check` (in Nightly builds, run with -Z macro-backtrace for more info)
```

### higher-ranked/subtype/hr-subtype.rs.free_x_vs_free_y

We correctly observe that since the value is `None`, it can freely subtype to         any other `Option<T>`, which does not match how rustc treats type annotations.

```rust
// Targeted tests for the higher-ranked subtyping code.

#![allow(dead_code)]

//@ revisions: bound_a_vs_bound_a
//@ revisions: bound_a_vs_bound_b
//@ revisions: bound_inv_a_vs_bound_inv_b
//@ revisions: bound_co_a_vs_bound_co_b
//@ revisions: bound_a_vs_free_x
//@ revisions: free_x_vs_free_x
//@ revisions: free_x_vs_free_y
//@ revisions: free_inv_x_vs_free_inv_y
//@ revisions: bound_a_b_vs_bound_a
//@ revisions: bound_co_a_b_vs_bound_co_a
//@ revisions: bound_contra_a_contra_b_ret_co_a
//@ revisions: bound_co_a_co_b_ret_contra_a
//@ revisions: bound_inv_a_b_vs_bound_inv_a
//@ revisions: bound_a_b_ret_a_vs_bound_a_ret_a

//@[bound_a_vs_bound_a] check-pass
//@[bound_a_vs_bound_b] check-pass
//@[bound_inv_a_vs_bound_inv_b] check-pass
//@[bound_co_a_vs_bound_co_b] check-pass
//@[free_x_vs_free_x] check-pass
//@[bound_co_a_b_vs_bound_co_a] check-pass
//@[bound_co_a_co_b_ret_contra_a] check-pass
//@[bound_a_b_vs_bound_a] check-pass
//@[bound_contra_a_contra_b_ret_co_a] check-pass

fn gimme<T>(_: Option<T>) {}

struct Inv<'a> {
    x: *mut &'a u32,
}

struct Co<'a> {
    x: fn(&'a u32),
}

struct Contra<'a> {
    x: &'a u32,
}

macro_rules! check {
    ($rev:ident: ($t1:ty, $t2:ty)) => {
        #[cfg($rev)]
        fn subtype<'x, 'y: 'x, 'z: 'y>() {
            gimme::<$t2>(None::<$t1>);
            //[free_inv_x_vs_free_inv_y]~^ ERROR
        }

        #[cfg($rev)]
        fn supertype<'x, 'y: 'x, 'z: 'y>() {
            gimme::<$t1>(None::<$t2>);
            //[bound_a_vs_free_x]~^ ERROR
            //[free_x_vs_free_y]~^^ ERROR
            //[bound_inv_a_b_vs_bound_inv_a]~^^^ ERROR
            //[bound_inv_a_b_vs_bound_inv_a]~| ERROR
            //[bound_a_b_ret_a_vs_bound_a_ret_a]~^^^^^ ERROR
            //[free_inv_x_vs_free_inv_y]~^^^^^^ ERROR
        }
    };
}

// If both have bound regions, they are equivalent, regardless of
// variant.
check! { bound_a_vs_bound_a: (for<'a> fn(&'a u32),
for<'a> fn(&'a u32)) }
check! { bound_a_vs_bound_b: (for<'a> fn(&'a u32),
for<'b> fn(&'b u32)) }
check! { bound_inv_a_vs_bound_inv_b: (for<'a> fn(Inv<'a>),
for<'b> fn(Inv<'b>)) }
check! { bound_co_a_vs_bound_co_b: (for<'a> fn(Co<'a>),
for<'b> fn(Co<'b>)) }

// Bound is a subtype of free.
check! { bound_a_vs_free_x: (for<'a> fn(&'a u32),
fn(&'x u32)) }

// Two free regions are relatable if subtyping holds.
check! { free_x_vs_free_x: (fn(&'x u32),
fn(&'x u32)) }
check! { free_x_vs_free_y: (fn(&'x u32),
fn(&'y u32)) }
check! { free_inv_x_vs_free_inv_y: (fn(Inv<'x>),
fn(Inv<'y>)) }

// Somewhat surprisingly, a fn taking two distinct bound lifetimes and
// a fn taking one bound lifetime can be interchangeable, but only if
// we are co- or contra-variant with respect to both lifetimes.
//
// The reason is:
// - if we are covariant, then 'a and 'b can be set to the call-site
//   intersection;
// - if we are contravariant, then 'a can be inferred to 'static.
check! { bound_a_b_vs_bound_a: (for<'a,'b> fn(&'a u32, &'b u32),
for<'a>    fn(&'a u32, &'a u32)) }
check! { bound_co_a_b_vs_bound_co_a: (for<'a,'b> fn(Co<'a>, Co<'b>),
for<'a>    fn(Co<'a>, Co<'a>)) }
check! { bound_contra_a_contra_b_ret_co_a: (for<'a,'b> fn(Contra<'a>, Contra<'b>) -> Co<'a>,
for<'a>    fn(Contra<'a>, Contra<'a>) -> Co<'a>) }
check! { bound_co_a_co_b_ret_contra_a: (for<'a,'b> fn(Co<'a>, Co<'b>) -> Contra<'a>,
for<'a>    fn(Co<'a>, Co<'a>) -> Contra<'a>) }

// If we make those lifetimes invariant, then the two types are not interchangeable.
check! { bound_inv_a_b_vs_bound_inv_a: (for<'a,'b> fn(Inv<'a>, Inv<'b>),
for<'a>    fn(Inv<'a>, Inv<'a>)) }
check! { bound_a_b_ret_a_vs_bound_a_ret_a: (for<'a,'b> fn(&'a u32, &'b u32) -> &'a u32,
for<'a>    fn(&'a u32, &'a u32) -> &'a u32) }

fn main() {}
```

```text
error: lifetime may not live long enough
  --> higher-ranked/subtype/hr-subtype.rs:54:13
   |
53 |           fn supertype<'x, 'y: 'x, 'z: 'y>() {
   |                        --  -- lifetime `'y` defined here
   |                        |
   |                        lifetime `'x` defined here
54 |               gimme::<$t1>(None::<$t2>);
   |               ^^^^^^^^^^^^^^^^^^^^^^^^^ argument requires that `'x` must outlive `'y`
...
83 | / check! { free_x_vs_free_y: (fn(&'x u32),
84 | | fn(&'y u32)) }
   | |______________- in this macro invocation
   |
   = help: consider adding the following bound: `'x: 'y`
   = note: this error originates in the macro `check` (in Nightly builds, run with -Z macro-backtrace for more info)
```

### nll/issue-46036.rs

The local cannot satisfy 'static in rustc, but it can never be read because of the infinite loop.

```rust
// Issue 46036: [NLL] false edges on infinite loops
// Infinite loops should create false edges to the cleanup block.

struct Foo { x: &'static u32 }

fn foo() {
    let a = 3;
    let foo = Foo { x: &a }; //~ ERROR E0597
    loop { }
}

fn main() { }
```

```text
error[E0597]: `a` does not live long enough
  --> nll/issue-46036.rs:8:24
   |
 7 |     let a = 3;
   |         - binding `a` declared here
 8 |     let foo = Foo { x: &a }; //~ ERROR E0597
   |                        ^^
   |                        |
   |                        borrowed value does not live long enough
   |                        this usage requires that `a` is borrowed for `'static`
 9 |     loop { }
10 | }
   | - `a` dropped here while still borrowed
```

### nll/issue-54779-anon-static-lifetime.rs

We give the method the type that the         trait expects (with `&'a dyn DebugContext + 'static`) instead of the one the user         wrote (with `&'a dyn DebugContext + 'a`); that's a Charon translation mistake

```rust
// Regression test for #54779, checks if the diagnostics are confusing.

trait DebugWith<Cx: ?Sized> {
    fn debug_with<'me>(&'me self, cx: &'me Cx) -> DebugCxPair<'me, Self, Cx> {
        DebugCxPair { value: self, cx }
    }

    fn fmt_with(&self, cx: &Cx, fmt: &mut std::fmt::Formatter<'_>) -> std::fmt::Result;
}

struct DebugCxPair<'me, Value: ?Sized, Cx: ?Sized>
where
    Value: DebugWith<Cx>,
{
    value: &'me Value,
    cx: &'me Cx,
}

trait DebugContext {}

struct Foo {
    bar: Bar,
}

impl DebugWith<dyn DebugContext> for Foo {
    fn fmt_with(
        &self,
        cx: &dyn DebugContext,
        fmt: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        let Foo { bar } = self;
        bar.debug_with(cx); //~ ERROR borrowed data escapes outside of method
        Ok(())
    }
}

struct Bar {}

impl DebugWith<dyn DebugContext> for Bar {
    fn fmt_with(
        &self,
        cx: &dyn DebugContext,
        fmt: &mut std::fmt::Formatter<'_>,
    ) -> std::fmt::Result {
        Ok(())
    }
}

fn main() {}
```

```text
error[E0521]: borrowed data escapes outside of method
  --> nll/issue-54779-anon-static-lifetime.rs:32:9
   |
28 |         cx: &dyn DebugContext,
   |         --  - let's call the lifetime of this reference `'1`
   |         |
   |         `cx` is a reference that is only valid in the method body
...
32 |         bar.debug_with(cx); //~ ERROR borrowed data escapes outside of method
   |         ^^^^^^^^^^^^^^^^^^
   |         |
   |         `cx` escapes the method body here
   |         argument requires that `'1` must outlive `'static`
```

### nll/issue-55401.rs

Despite the annotation, we remember that the `&22` is `&'static`; mismatch in the meaning of type annotations.

```rust
fn static_to_a_to_static_through_ref_in_tuple<'a>(x: &'a u32) -> &'static u32 {
    let (ref y, _z): (&'a u32, u32) = (&22, 44);
    *y //~ ERROR
}

fn main() {}
```

```text
error: lifetime may not live long enough
 --> nll/issue-55401.rs:3:5
  |
1 | fn static_to_a_to_static_through_ref_in_tuple<'a>(x: &'a u32) -> &'static u32 {
  |                                               -- lifetime `'a` defined here
2 |     let (ref y, _z): (&'a u32, u32) = (&22, 44);
3 |     *y //~ ERROR
  |     ^^ returning this value requires that `'a` must outlive `'static`
```

### nll/match-cfg-fake-edges2.rs

We're missing some fake control-flow to prevent this.

```rust
// Test that we have enough false edges to avoid exposing the exact matching
// algorithm in borrow checking.

fn all_previous_tests_may_be_done(y: &mut (bool, bool)) {
    let r = &mut y.1;
    // We don't actually test y.1 to select the second arm, but we don't want
    // borrowck results to be based on the order we match patterns.
    match y {
        //~^ ERROR cannot use `y.1` because it was mutably borrowed
        (false, true) => {}
        // Borrowck must not know we don't test `y.1` when `y.0` is `true`.
        (true, _) => drop(r),
        (false, _) => {}
    };

    // Fine in the other order.
    let r = &mut y.1;
    match y {
        (true, _) => drop(r),
        (false, true) => {}
        (false, _) => {}
    };
}

fn main() {}
```

```text
error[E0503]: cannot use `y.1` because it was mutably borrowed
  --> nll/match-cfg-fake-edges2.rs:8:5
   |
 5 |     let r = &mut y.1;
   |             -------- `y.1` is borrowed here
...
 8 |     match y {
   |     ^^^^^^^ use of borrowed `y.1`
...
12 |         (true, _) => drop(r),
   |                           - borrow later used here
```

### nll/user-annotations/issue-54124.rs

Some annotation got lost along the way.

```rust
fn test<'a>() {
    let _:fn(&()) = |_:&'a ()| {}; //~ ERROR lifetime may not live long enough
    //~^ ERROR lifetime may not live long enough
}

fn main() {
    test();
}
```

```text
error: lifetime may not live long enough
 --> nll/user-annotations/issue-54124.rs:2:22
  |
1 | fn test<'a>() {
  |         -- lifetime `'a` defined here
2 |     let _:fn(&()) = |_:&'a ()| {}; //~ ERROR lifetime may not live long enough
  |                      ^ - let's call the lifetime of this reference `'1`
  |                      |
  |                      requires that `'1` must outlive `'a`

error: lifetime may not live long enough
 --> nll/user-annotations/issue-54124.rs:2:22
  |
1 | fn test<'a>() {
  |         -- lifetime `'a` defined here
2 |     let _:fn(&()) = |_:&'a ()| {}; //~ ERROR lifetime may not live long enough
  |                      ^ requires that `'a` must outlive `'static`
```

### nll/user-annotations/issue-55748-pat-types-constrain-bindings.rs

Some annotation got lost along the way.

```rust
// This test is ensuring that type ascriptions on let bindings
// constrain both:
//
// 1. the input expression on the right-hand side (after any potential
//    coercion, and allowing for covariance), *and*
//
// 2. the bindings (if any) nested within the pattern on the left-hand
//    side (and here, the type-constraint is *invariant*).

#![allow(dead_code, unused_mut)]
type PairUncoupled<'a, 'b, T> = (&'a T, &'b T);
type PairCoupledRegions<'a, T> = (&'a T, &'a T);
type PairCoupledTypes<T> = (T, T);

fn uncoupled_lhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((mut y, mut _z),): (PairUncoupled<u32>,) = ((s, &_x),); // ok
    // Above compiling does *not* imply below would compile.
    // ::std::mem::swap(&mut y, &mut _z);
    y
}

fn swap_regions((mut y, mut _z): PairCoupledRegions<u32>) {
    ::std::mem::swap(&mut y, &mut _z);
}

fn coupled_regions_lhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),): (PairCoupledRegions<u32>,) = ((s, &_x),);
    // If above line compiled, so should line below ...

    // swap_regions((y, _z));

    // ... but the ascribed type also invalidates this use of `y`
    y //~ ERROR lifetime may not live long enough
}

fn swap_types((mut y, mut _z): PairCoupledTypes<&u32>) {
    ::std::mem::swap(&mut y, &mut _z);
}

fn coupled_types_lhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),): (PairCoupledTypes<&u32>,) = ((s, &_x),);
    // If above line compiled, so should line below ...

    // swap_types((y, _z));

    // ... but the ascribed type also invalidates this use of `y`
    y //~ ERROR lifetime may not live long enough
}

fn swap_wilds((mut y, mut _z): PairCoupledTypes<&u32>) {
    ::std::mem::swap(&mut y, &mut _z);
}

fn coupled_wilds_lhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),): (PairCoupledTypes<_>,) = ((s, &_x),);
    // If above line compiled, so should line below
    // swap_wilds((y, _z));

    // ... but the ascribed type also invalidates this use of `y`
    y //~ ERROR lifetime may not live long enough
}

fn main() {
    uncoupled_lhs(&3, &4);
    coupled_regions_lhs(&3, &4);
    coupled_types_lhs(&3, &4);
    coupled_wilds_lhs(&3, &4);
}
```

```text
error: lifetime may not live long enough
  --> nll/user-annotations/issue-55748-pat-types-constrain-bindings.rs:33:5
   |
26 | fn coupled_regions_lhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
   |                        -- lifetime `'a` defined here
...
33 |     y //~ ERROR lifetime may not live long enough
   |     ^ returning this value requires that `'a` must outlive `'static`

error: lifetime may not live long enough
  --> nll/user-annotations/issue-55748-pat-types-constrain-bindings.rs:47:5
   |
40 | fn coupled_types_lhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
   |                      -- lifetime `'a` defined here
...
47 |     y //~ ERROR lifetime may not live long enough
   |     ^ returning this value requires that `'a` must outlive `'static`

error: lifetime may not live long enough
  --> nll/user-annotations/issue-55748-pat-types-constrain-bindings.rs:60:5
   |
54 | fn coupled_wilds_lhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
   |                      -- lifetime `'a` defined here
...
60 |     y //~ ERROR lifetime may not live long enough
   |     ^ returning this value requires that `'a` must outlive `'static`
```

### nll/user-annotations/issue-57731-ascibed-coupled-types.rs

Some annotation got lost along the way.

```rust
// Check that repeated type variables are correctly handled

#![allow(unused)]
#![feature(type_ascription)]

type PairUncoupled<'a, 'b, T> = (&'a T, &'b T);
type PairCoupledTypes<T> = (T, T);
type PairCoupledRegions<'a, T> = (&'a T, &'a T);

fn uncoupled_wilds_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),) = type_ascribe!(((s, _x),), (PairUncoupled<_>,));
    y // OK
}

fn coupled_wilds_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),) = type_ascribe!(((s, _x),), (PairCoupledTypes<_>,));
    y //~ ERROR lifetime may not live long enough
}

fn coupled_regions_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),) = type_ascribe!(((s, _x),), (PairCoupledRegions<_>,));
    y //~ ERROR lifetime may not live long enough
}

fn cast_uncoupled_wilds_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),) = ((s, _x),) as (PairUncoupled<_>,);
    y // OK
}

fn cast_coupled_wilds_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),) = ((s, _x),) as (PairCoupledTypes<_>,);
    y //~ ERROR lifetime may not live long enough
}

fn cast_coupled_regions_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
    let ((y, _z),) = ((s, _x),) as (PairCoupledRegions<_>,);
    y //~ ERROR lifetime may not live long enough
}

fn main() {}
```

```text
error: lifetime may not live long enough
  --> nll/user-annotations/issue-57731-ascibed-coupled-types.rs:17:5
   |
15 | fn coupled_wilds_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
   |                      -- lifetime `'a` defined here
16 |     let ((y, _z),) = type_ascribe!(((s, _x),), (PairCoupledTypes<_>,));
17 |     y //~ ERROR lifetime may not live long enough
   |     ^ returning this value requires that `'a` must outlive `'static`

error: lifetime may not live long enough
  --> nll/user-annotations/issue-57731-ascibed-coupled-types.rs:22:5
   |
20 | fn coupled_regions_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
   |                        -- lifetime `'a` defined here
21 |     let ((y, _z),) = type_ascribe!(((s, _x),), (PairCoupledRegions<_>,));
22 |     y //~ ERROR lifetime may not live long enough
   |     ^ returning this value requires that `'a` must outlive `'static`

error: lifetime may not live long enough
  --> nll/user-annotations/issue-57731-ascibed-coupled-types.rs:32:5
   |
30 | fn cast_coupled_wilds_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
   |                           -- lifetime `'a` defined here
31 |     let ((y, _z),) = ((s, _x),) as (PairCoupledTypes<_>,);
32 |     y //~ ERROR lifetime may not live long enough
   |     ^ returning this value requires that `'a` must outlive `'static`

error: lifetime may not live long enough
  --> nll/user-annotations/issue-57731-ascibed-coupled-types.rs:37:5
   |
35 | fn cast_coupled_regions_rhs<'a>(_x: &'a u32, s: &'static u32) -> &'static u32 {
   |                             -- lifetime `'a` defined here
36 |     let ((y, _z),) = ((s, _x),) as (PairCoupledRegions<_>,);
37 |     y //~ ERROR lifetime may not live long enough
   |     ^ returning this value requires that `'a` must outlive `'static`
```

## Unsound (0)
