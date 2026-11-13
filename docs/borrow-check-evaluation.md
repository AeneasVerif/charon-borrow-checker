# Borrow-checker evaluation against rustc

We evaluated Charon-BC's `--charon-borrow-check` on the rustc test suite.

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

## Running the evaluation

Run from the repository root on Linux, with Nix and flakes enabled:

```sh
nix develop
make eval-borrowck
```

The Nix development shell selects a patched rustc (see below) and supplies Python and `prlimit`,
which the runner uses to limit each compiler invocation's memory. Each run saves results, summaries
and logs to `borrowck-evaluation/`. The output directory must not already exist, to avoid mixing
runs.

The script gets the pinned source using `nix`
and reads the directory lists above. It reuses the directive
and revision parser in [nix/rustc-tests.py](../nix/rustc-tests.py).
Each test file may give rise to several "revisions", each with its own options.
Below, we count individual revisions.

### Keeping borrow-checking statements in elaborated MIR

By default, rustc erases some borrowck-relevant information in elaborated MIR.
We want to use elaborated MIR in order to borrow-check function bodies that have accurate drops,
so we use a forked rustc, where we tweaked the `CleanupPostBorrowck` pass to leave some information
in the later MIR phase, namely user type annotations and fake borrows. The patch to rustc can be
found in [nix/rustc-preserve-borrowck.patch](../nix/rustc-preserve-borrowck.patch).

## Comparison procedure

1. Run rustc with the test's original flags, and with all three borrow-checking modes: NLL, Polonius
   Alpha, and Polonius legacy;
2. Run Charon with `--preset borrow-check --error-on-warnings
   --reconstruct-panic-calls --no-serialize`. This checks whether translation succeeds without
   running Charon's borrow-checker;
3. Run Charon with the same flags plus `--charon-borrow-check`. This runs Charon's borrow-checker.

When rustc errors, we distinguish borrow-checking errors from other errors by their error codes and
specific strings in the output.
See `RUSTC_BORROW_CODES` and `RUSTC_BORROW_MESSAGES` in `borrow-check-evaluation.py`,

When Charon errors, we distinguish borrow-checking errors from other errors by looking for
a specific string in the output, see `borrow-check-evaluation.py`, `def classify`. We also use exit
codes to distinguish errors coming from rustc queries versus those emitted by Charon itself.

- **Charon and rustc agree:** means they both accept or both reject this case; if either Polonius
  mode accepts, that counts as accepting. Rejections are split by whether Charon rejects before or
  in its borrow-checker.
- **Charon could not process this test:** means that Charon could not process this code, either
  because of an error during translation before reaching borrow-checking, unsupported build
  settings, borrow-checking rejected the input as malformed (e.g. because there was an erase
  lifetime left), or encountered a crash or timeout.
- **Charon unsupported borrowck feature:** Charon succeeded in translating the code, but
  borrow-checking encountered an unsupported feature, such as slice patterns.
- **Charon failed to run borrow-checking:** Charon succeeded in translating the code, but
  borrow-checking encountered another error like a panic or timeout.
- **Rustc borrow-check error; Charon accepts:** these are hand-sorted into three categories:
  - "sound" means cases where Charon is more precise, as allowed by BC;
  - "benign" means cases where Charon is missing information or a non-borrow-check check that would
    reject this test, but otherwise does the right thing;
  - "unsound" means cases where Charon accepts code that can cause UB in safe code, and not because
    of missing information as above.
- **Rustc other error; Charon accepts:** rustc reports at least one other error. This also includes
  cases with a mix of borrow-check and other errors.
- The other buckets are self-explanatory.

## Evaluation results: 2026-12-21

Evaluated the **4,274 cases** found in the directories listed above with Charon
`d967314660`; see [the detailed results](./borrow-check-evaluation-results.tsv).

| Bucket | Cases |
| --- | ---: |
| Charon could not process this test | 820 |
| Charon unsupported borrowck feature | 309 |
| Charon and rustc agree; both accept | 1133 |
| Charon and rustc agree; both reject before borrow-checking | 1194 |
| Charon and rustc agree; both reject in borrow-checking | 704 |
| Rustc borrow-check error; Charon accepts (unsound) | 0 |
| Rustc borrow-check error; Charon accepts (sound) | 3 |
| Rustc borrow-check error; Charon accepts (benign) | 9 |
| Rustc other error; Charon accepts | 8 |
| NLL or Polonius alpha accepts; Charon borrow-check error | 85 |
| Polonius legacy accepts; Charon and Polonius alpha borrow-check error | 6 |
| Charon failed to run borrow-checking | 3 |
| **Total** | **4274** |

Below is a breakdown of the "rustc rejects/charon accepts" cases with the input, output, and an
explanation.

## Sound (3)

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

We correctly detect that no value that borrows the value is left, which rustc does not see.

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

We correctly detect that no value that borrows the value is left, which rustc does not see.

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

## Benign (9)

### borrowck/borrowck-drop-from-guard.rs

Rustc prevents this by adding fake control-flow edges to the MIR. These are removed by the time
Charon sees them, so we don't know to reject this.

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

Charon should reject `trivial_bound`'s signature but we don't currently         check higher-ranked proofs like this outside of borrow-checking bodies.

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

### nll/issue-46036.rs

The local cannot satisfy 'static, but it can never be read because of the infinite loop so Charon
accepts it.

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

Despite the annotation, we remember that the `&22` is `&'static`; that's a mismatch in the meaning of type annotations.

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

Rustc prevents this by adding fake control-flow edges to the MIR. These are removed by the time
Charon sees them, so we don't know to reject this.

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

The annotation on the closure is treated differently than other annotations and Charon doesn't
know to extract it.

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

Mismatch in the meaning of type annotations.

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

Mismatch in the meaning of type annotations.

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
