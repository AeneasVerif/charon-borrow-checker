# Charon–Polonius borrow-checker comparison

Tested 2026-11-05 with Charon `5834075d8` in release mode against
rustc nightly-2026-09-17. Counts are individual test files/revisions.
[Every case and its classification](rustc_borrowck_results.tsv).

The target is to accept the same cases as **Polonius-next**, plus selected cases
accepted by **Polonius-legacy**.

For the counts, “Polonius accepts” means at least one of the two modes accepts;
“Polonius rejects” means both reject. When legacy fails internally or times out,
we use next's measured result and record legacy as unavailable.

The dataset contains 2,819 cases from rustc's test suite. Additional standalone
examples from our own tests do not contribute to the TSV counts.

## Classification criteria

1. **Matches Polonius:** Charon and at least one Polonius mode accept, or Charon
   and Polonius reject normally under the baseline rule above. Distinguish frontend
   rejections from borrow-checking results; agreement alone does not prove that both
   caught the same error.
2. **More precise:** Charon accepts a case rejected by both Polonius modes, with
   a sound explanation in terms of the formalism.
3. **Benign difference:** Charon accepts a case rejected by both Polonius modes
   because we ignore a source-level restriction, such as binding mutability.
   This must not hide an escaping reference or a missing safety obligation.
4. **Unsoundness:** we accept code that could lead to UB in safe code, or an unmet
   expectation in unsafe code.
5. **Intentional exclusion:** an unsupported feature (like slice patterns) or
   incompatible build settings. An incorrect acceptance of an out-of-scope feature
   still belongs in 4.
6. **Unwanted rejection or implementation failure:** a supported case accepted by
   Polonius is rejected by Charon, or Charon encounters malformed input, an internal
   failure, or a resource limit. Implementation failures on cases rejected by both
   Polonius modes need proper rejection, not acceptance.

Classify the observed whole-case result. For accepted cases, a missing safety check
wins over benign differences elsewhere in the file. For failed cases, crashes take
precedence over unsupported diagnostics; a deliberate unsupported diagnostic takes
precedence over ordinary borrow errors. Do not silently count either as agreement.

## Counts

| Category | Cases |
| --- | ---: |
| 1. Matches Polonius | 1,854 |
| 2. We accept more because we're more precise | 20 |
| 3. We accept more (benign) | 109 |
| 4. We accept more (unsound) | 4 |
| 5. Rejected because out of scope | 575 |
| 6. Unwanted rejection or implementation failure | 257 |
| **Total** | **2,819** |

- **1:** 613 Charon/Polonius acceptances; 574 rejections with a Charon borrow-check
  error; 667 Charon frontend rejections. The latter are not evidence about Charon's
  borrow checker. Three rejecting cases agree with next while legacy fails internally.
- **5:** 393 rejected cases and 182 harness exclusions (176 build settings,
  five stress tests, one compiler feature).
- **6:** 187 Polonius-accepted cases fail in Charon: 133 borrow-check failures,
  45 malformed-input errors, eight internal failures, and one timeout. Of these,
  **181 are accepted by Polonius-next** and **six only by legacy**. The other
  70 are implementation failures on inputs rejected by next, with no acceptance
  from legacy (60 malformed-input errors, nine internal failures, and one
  memory-limit failure). They require proper rejection, not acceptance.

The measured Polonius outcomes for the 2,637 runnable cases are:

| Mode | Accept | Reject | Internal failure | Timeout |
| --- | ---: | ---: | ---: | ---: |
| Polonius-next | 1,008 | 1,629 | 0 | 0 |
| Polonius-legacy | 1,000 | 1,615 | 21 | 1 |

Eight cases are accepted only by legacy: Charon accepts two and rejects six.
The latter six are listed explicitly in category 6. Compiler frontend errors and
source-level restrictions are included in rejection counts; these are whole-case
compilation outcomes, not solely borrow-checking diagnostics.

Of the 133 Charon acceptances rejected by both Polonius modes, 20 are precision
gains, 109 are benign differences, and four expose missing safety checks. The
examples below were checked independently; none of these programs was executed.

## 1. Agreement with Polonius

### Branch-local borrowing constraints

Charon and both Polonius modes accept; NLL rejects:

```rust
pub fn good() {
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
```

The reborrow of `one` ends with the inner scope; its lifetime constraints must not
prevent the later reads.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/location-insensitive-constraints-issue-70044.rs).

## 2. Greater precision

### Updating the lifetime of an owned field

Charon accepts; both Polonius modes reject:

```rust
pub struct Pair<'a, 'b> {
    pub a: &'a u32,
    pub b: &'b u32,
}
pub fn read(mut p: Pair<'_, '_>) -> u32 {
    p.a = p.b;
    *p.a
}
```

We own `p`, so its current field types can change. No caller relies on the old
lifetime of `p.a`, and no reference escapes. This freedom would not extend to
arbitrarily changing the promised payload type behind `&mut Pair`.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/lifetimes/lifetime-errors/ex3-both-anon-regions-both-are-structs-3.rs).

### Disjoint fields of an enum whose variant is known

Charon accepts; both Polonius modes reject:

```rust
pub enum E { A(u32, u32), B }
pub fn good(x: &mut E) {
    let a = match x { E::A(a, _) => a, E::B => return };
    let b = match x { E::A(_, b) => b, E::B => return };
    *a += 1;
    *b += 1;
}
```

Both borrows access separate `u32` fields. The first match establishes the variant,
and neither borrow can change it. Reading that known discriminant need not conflict
with the field loans. This is distinct from borrowing the *same* field twice,
which Charon also accepts incorrectly (category 4).
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/match/privately-uninhabited-issue-137999.rs).

### A matched destructor-bearing payload is already consumed

In edition 2021, Charon accepts; both Polonius modes reject:

```rust
pub fn good() {
    let cell = std::cell::RefCell::new(0u8);
    if let Ok(mut byte) = cell.try_borrow_mut() {
        *byte = 1;
    }
}
```

The successful arm moves the `RefMut` out of the temporary `Result` and drops it
inside the arm, while `cell` is still alive. The error arm contains no `RefMut`.
Thus the temporary surviving past `cell` contains no remaining guard to destroy.
The trace confirms that the guard's drop precedes `storage_dead(cell)`.
Both Polonius modes accept this in Rust 2024 because its temporary scopes differ.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/lifetimes/refcell-in-tail-expr.rs).

The other precision cases involve infeasible paths, already-consumed fields,
discarded references, advancing an array-held list cursor, and bounds implied by
associated-type equalities. Seven cases involve updating owned place types.
Branch-sensitive cases accepted by Polonius are counted under agreement instead.

## 3. Benign differences

### Binding mutability

Charon accepts; both Polonius modes reject:

```rust
pub fn f() -> u32 {
    let x = 0;
    x = 1;
    x
}
```

The missing `mut` is a source-language restriction, not a borrowing conflict.
Most cases here concern binding mutability or local annotations whose lifetimes
are not needed by the actual uses. Other cases include lint-only failures,
constants with actual static provenance, and structurally copyable payloads whose
`Copy` impl has a stricter lifetime bound.

### A local lifetime annotation is stronger than its actual uses require

Charon accepts; both Polonius modes reject:

```rust
pub fn read() -> u32 {
    let local = 42;
    let r: &'static u32 = &local;
    *r
}
```

The annotation is false, but the actual reference is used only while `local` is
alive. Charon tracks that reference's lifetime rather than assuming it is static.
As a negative control, changing the function to return `r` as `&'static u32` is
rejected by Charon too: ignoring a local annotation does not discharge the return
signature's obligation.
[Related upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/regions/regions-addr-of-self.rs).

## 4. Missing safety checks

The following table covers the families found in the rustc-suite run. These
cases are accepted by Charon and rejected by both Polonius modes.

| Family | Cases |
| --- | ---: |
| Enum matching loses an existing field loan | 1 |
| Guard mutation leaves an inactive enum variant readable | 1 |
| Slice mutation invalidates a prior bounds check | 1 |
| Thread-local reference treated as static | 1 |
| **Total** | **4** |

### Matching an enum must preserve an existing field loan

Charon accepts; both Polonius modes reject:

```rust
pub enum E { A(u32), B }
pub fn bad() -> u32 {
    let mut x = E::A(0);
    let a = match x { E::A(ref mut a) => a, E::B => panic!() };
    let b = match x { E::A(ref mut b) => b, E::B => panic!() };
    *a = 1;
    *b = 2;
    *a
}
```

Both references point at the same field and remain in use across conflicting
writes. The trace retains `a` but resets `x` from a refined variant containing
`mut_loan` to `E::A { .. }` at the second match, allowing a second loan without
invalidating the first. The upstream file also contains a sound disjoint-field
example; the unsafe same-field function determines the whole-file classification.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/borrowck-anon-fields-variant.rs).

### Mutation in match guards must not allow reading an inactive variant

Charon accepts; both Polonius modes reject:

```rust
pub enum E<'a> { A(&'a u32), B(bool) }
pub fn bad() -> u32 {
    let mut n = 42;
    let mut e = E::A(&mut n);
    match e {
        E::A(_) if { e = E::B(false); false } => 1,
        E::A(_) if { let y = &mut e; *y = E::B(false); false } => 1,
        E::A(p) => *p,
        E::B(_) => 2,
    }
}
```

The guards replace `A` with `B` and then fall through. The subsequent `A(p)` arm
reads the pointer payload of an inactive variant. In the trace, ending the mutable
borrow restores the unrefined enum type before that projection. Removing the
second guard makes Charon reject the smaller program, so both guards are material
to this reproduction.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/borrowck-mutate-in-guard.rs).

### A bounds check must remain valid until its indexing operation

Charon accepts; both Polonius modes reject:

```rust
pub fn bad(mut x: &[&[u32]]) -> u32 {
    let row: &[u32] = &[1, 2, 3];
    let shorter: &[&[u32]] = &[row];
    x[1][{ x = shorter; 2 }]
}
```

For an input with at least two rows, the first bounds check succeeds. Evaluating
the second index then replaces `x` with a one-row slice, after which the generated
code still accesses row 1 without checking its new length. This is an out-of-bounds
access, not merely a binding-mutability restriction. The LLBC trace confirms the
order: check the old length, overwrite `x`, project `(*x)[1]`.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/slice-index-bounds-check-invalidation.rs).

### A thread-local allocation is not process-static

```rust
#![feature(thread_local)]
#[thread_local]
static X: u8 = 3;

pub fn bad() -> &'static u8 { &X }
```

The allocation belongs to the current thread. Giving its reference a static
lifetime permits retaining it after that thread exits. Unlike an ordinary
immutable static, it cannot justify this return type.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/borrowck-thread-local-static-borrow-outlives-fn.rs).

### Additional cases from the formalism report

These standalone examples come from `Claude-Borrowck-Report.zip`; the `BC-xx`
identifiers refer to its findings. They do not contribute to the rustc-suite counts.
All displayed safety candidates are rejected by both Polonius modes.
No invalid program was executed.

Two findings have accepted reproductions with the report's flags:

| Report ID | Gap | Conditions |
| --- | --- | --- |
| BC-05 | Borrowing an aggregate loses an existing field loan | Ordinary flags |
| BC-06 | Preparing a destination invalidates lifetimes only in the state, not in the value being assigned | Ordinary flags; assignments and calls |

#### Borrowing an outer place must preserve loans on its fields (BC-05)

```rust
pub fn bad() -> u8 {
    let mut x = (String::from("a"), 0u32);
    let a = &x.0;
    let bytes = a.as_bytes();
    let b = &x;
    let _ = b;
    x.0 = String::new();
    bytes[0]
}
```

Before `&x`, the type is `(shared_loan 'a String, u32)`. Afterwards it becomes
`shared_loan 'b (String, u32)`: the inner loan has disappeared. Ending only `'b`
then permits the overwrite without invalidating `a`. `Rv-SharedBorrow-Fresh`
must preserve the original payload, including its loans, underneath the new loan;
only the returned reference's type may discard them. This also occurs when the
tuple is accessed through `&mut (String, u32)`. Saving the byte slice before the
overwrite makes the consequence explicit: the final read uses the old allocation,
not the replacement String.
[Tests](../charon/tests/ui/borrow_check/formalism_loans.rs).

#### Destination preparation must also account for the value being written (BC-06)

```rust
pub struct S<'a> { a: &'a u32, b: &'a &'a u32 }
pub fn bad() -> u32 {
    let z = 7;
    let zz = &z;
    let mut s = S { a: &z, b: &zz };
    let r = &s.a;
    {
        let w = 5;
        s = S { a: &w, b: r };
    }
    **s.b
}
```

The assignment value has already been computed when preparing `s` for writing
ends the loan of `s.a`. Ending its lifetime updates the state but misses the
in-flight value, which is then stored with a borrow of that ended lifetime.
`s.b` still points at the overwritten `s.a`, and eventually reaches the dead `w`.
This is not legitimate support for self-reference: the constraints must still
account for writes through the alias. Calls that write their result into a
borrowed destination have the same problem. The formalism reorganizes the state
between statements; ending a loan before evaluation would also invalidate the
value read by this statement.
[Assignment and call tests](../charon/tests/ui/borrow_check/formalism_loans.rs).

#### Retagging compatibility, separately from the calculus (BC-12)

```rust
pub fn move_parent(p0: &mut u32) -> &mut u32 {
    let p1 = &mut *p0;
    *p1 = 1;
    let p2 = p0;
    *p1 = 2;
    p2
}
```

Charon accepts this calculus-permitted move. Compatibility with Stacked/Tree
Borrows depends on the retagging of `p0`'s pointee when it moves. This was not
checked with Miri here, so it is not counted as a confirmed formalism violation.
[Test](../charon/tests/ui/borrow_check/formalism_retag.rs).

## 5. Intentional exclusions

Of the **393 cases that ran and were intentionally rejected**:

| Reported limitation | Cases |
| --- | ---: |
| Function-pointer subtyping, including differing binder arities | 112 |
| Array/slice patterns, disjoint places, and element joins | 73 |
| Pointer/trait-object unsizing, subtyping, and upcasting | 71 |
| Coroutines / async translation | 36 |
| Experimental `Reborrow` trait rvalues | 32 |
| Global-place mutation / mutable borrowing | 27 |
| Higher-ranked outlives predicates | 19 |
| Union field access | 11 |
| Opaque types | 8 |
| Two-phase mutable borrows | 2 |
| Box allocator field access during translation | 1 |
| Missing crate/module or other build setting | 1 |
| **Total that ran** | **393** |

Separately, the harness excluded **182 cases** before running them: 176
build-setting cases, five stress tests, and one compiler-feature case, bringing
category 5 to 575.

These are mutually exclusive buckets based on the recorded blocking limitation,
which can occur inside a library call; they are not counts of every feature used
in the sources. Cases involving higher-ranked operations can fail on erased
lifetimes or malformed input before reaching an unsupported operation, appearing
in category 6. Their classification does not establish support for those operations.

Two-phase borrows, disjoint array/slice places, and unions are out of scope.
Some such cases produce ordinary borrow errors and should instead explain the
unsupported feature. The `Reborrow` row concerns the experimental trait/rvalue,
not ordinary expressions such as `&mut *x`.

## 6. Unwanted rejections and failures

### A simple vector update produces malformed input

Both Polonius modes accept; Charon rejects:

```rust
pub fn good() {
    let mut x = vec![1];
    x[0] += 1;
}
```

Charon reports `MalformedInput("invalid projection")`. This uses ordinary vector
indexing and no overlapping borrows. Malformed-input failures affect 105 cases,
including 45 Polonius-accepted cases; this is a diagnostic count, not a claim that all
105 share one cause.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/borrowck-binding-mutbl.rs).

### An unreachable destructor path is treated as an error

Both Polonius modes accept; Charon rejects:

```rust
pub enum Never {}
impl Drop for Never {
    fn drop(&mut self) {}
}
pub fn good(x: Never) {}
```

The type has no inhabitants, so safe code cannot supply a value to `good` or invoke
its destructor. Charon nevertheless rejects the generated drop path with
`reached an unreachable block`. Ten Polonius-accepted suite cases have that diagnostic.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/drop/drop-uninhabited-enum.rs).

### A conditional reborrow loses the fallback reference

Both Polonius modes accept; NLL and Charon reject:

```rust
pub fn choose(x: &mut u32, b: bool) -> &mut u32 {
    let r = &mut *x;
    if b { r } else { x }
}
```

Charon reports that it cannot end the lifetime of `x` from the function signature.
The return from one branch should not invalidate the other branch's access to `x`.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-2-issue-92038.rs).

### Calling a generic `dyn Fn`

Both Polonius modes accept; Charon rejects:

```rust
pub fn good<T>(x: T, f: &dyn Fn(T)) {
    f(x)
}
```

The callable's output is known to be `()`. Charon fails to relate the associated
`FnOnce::Output` reached through the `Fn` object's supertraits to that type.
This is an ordinary call through a shared trait-object reference, distinct from
the explicitly unsupported unsizing operations in category 5.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/unboxed-closures/unboxed-closures-infer-arg-types-from-expected-object-type.rs).

### A generic bound is unnecessarily strengthened to static

Both Polonius modes accept; Charon rejects:

```rust
pub fn good<'a, T: 'a>() -> &'a () {
    &()
}
```

The promoted constant can be borrowed for `'a`; nothing requires `T: 'static`.
Charon nevertheless demands that stronger bound. This reduces the helper function
in [projection-body.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/ty-outlives/projection-body.rs)
and [projection-where-clause-env.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/ty-outlives/projection-where-clause-env.rs):
the failing helper needs neither associated types nor higher-ranked predicates.
Thus those files' failures should not simply be attributed to projection handling.

### A guarded recursive reborrow loses the fallback place

Both Polonius modes accept; NLL and Charon reject:

```rust
pub enum Tree<'a> {
    Leaf,
    Branch(&'a mut Tree<'a>, u32),
}
pub fn find<'a, 'b>(tree: &'b mut Tree<'a>, key: u32) -> &'b mut Tree<'a> {
    match tree {
        Tree::Branch(child, value) if *value > key => find(child, key),
        other => other,
    }
}
```

Only the successful guarded arm needs the recursive child borrow. The fallback
must retain access to the original tree. Charon reports that it cannot end
`'b`, a lifetime from the function signature.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-68934.rs).

### Advancing a boxed cursor while retaining disjoint element borrows

Both Polonius modes accept; Charon rejects:

```rust
pub struct List<T> {
    value: T,
    next: Option<Box<List<T>>>,
}
pub fn values<T>(mut list: Box<&mut List<T>>) -> Vec<&mut T> {
    let mut result = Vec::new();
    loop {
        result.push(&mut list.value);
        if let Some(next) = list.next.as_mut() {
            *list = next;
        } else {
            return result;
        }
    }
}
```

Each iteration retains a borrow of the current node's value and advances through
its disjoint `next` field. Charon reports
``mutable access through a `const` pointer``. Removing the outer `Box` and assigning
`list = next` makes this reduction pass, so ordinary list traversal itself
is not the missing feature.
[Upstream example](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/assignment-kills-loans.rs).

The category also contains 36 erased-lifetime failures, 28 initialization/type-state
failures, 23 attempts to end a signature lifetime, and other place, outlives, or
subtyping failures. The 17 internal failures, one memory-limit failure, and one
timeout are separate from ordinary borrow rejections in the per-case data.
These are mutually exclusive diagnostic groupings, not a complete root-cause
analysis. Some cases have several diagnostics.

### Failures in `nll/polonius`

There are 35 Polonius-accepted file/revisions in this directory that Charon rejects
or fails to process: 29 accepted by next and six accepted only by legacy. Of the
35, 33 belong in category 6 and two hit the explicit category-5 limitation shown
below. Revisions are source configurations; the “Accepting mode” column reports
actual compiler runs, independently of those revision names.

| Test | Revisions | Accepting mode | Failure |
| --- | --- | --- | --- |
| [assignment-kills-loans.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/assignment-kills-loans.rs) | polonius, polonius_next | Both | Mutable access through a const pointer |
| [filtering-lending-iterator-issue-92985.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/filtering-lending-iterator-issue-92985.rs) | legacy, polonius | Both | Erased lifetimes |
| [flow-sensitive-invariance.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/flow-sensitive-invariance.rs) | legacy, nll, polonius | Legacy only; next rejects | Missing outlives relation |
| [iterating-updating-cursor-issue-108704.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/iterating-updating-cursor-issue-108704.rs) | legacy | Legacy only; next rejects | Initialization/type-state mismatch |
| [iterating-updating-cursor-issue-57165.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/iterating-updating-cursor-issue-57165.rs) | legacy | Legacy only; next rejects | Place state / lifetime ending |
| [iterating-updating-cursor-issue-63908.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/iterating-updating-cursor-issue-63908.rs) | legacy | Legacy only; next rejects | Place state / lifetime ending |
| [iterating-updating-mutref.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/iterating-updating-mutref.rs) | legacy, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-2-issue-92038.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-2-issue-92038.rs) | legacy, nll, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-3-issue-112087.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-112087.rs) | legacy, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-3-issue-123839.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-123839.rs) | legacy, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-3-issue-124070.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-124070.rs) | legacy, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-3-issue-124254.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-124254.rs) | legacy, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-3-issue-21906.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-21906.rs) | legacy, polonius | Both | Unsupported function-pointer subtyping (category 5) |
| [nll-problem-case-3-issue-51526.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-51526.rs) | legacy, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-3-issue-51545.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-51545.rs) | legacy, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-3-issue-54663.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-54663.rs) | legacy, polonius | Both | Cannot end a signature lifetime |
| [nll-problem-case-3-issue-58787.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-58787.rs) | legacy, polonius | Both | Place state / lifetime ending |
| [nll-problem-case-3-issue-68934.rs](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-68934.rs) | legacy, polonius | Both | Cannot end a signature lifetime |

## Reproduction procedure

Pinned rustc source: `923c95cdf5ba65cea505aa2ea829f578e1506ed8`, as in
[nix/rustc-tests.nix](../nix/rustc-tests.nix). The 18 directories are `borrowck`,
`nll`, `moves`, `move-expr`, `regions`, `reborrow`, `dropck`, `closures`,
`unboxed-closures`, `destructuring-assignment`, `pattern`, `match`, `or-patterns`,
`loops`, `for-loop-while`, `drop`, `lifetimes`, and `annotate-moves`.

Build the tested executable with `cd charon && cargo build --release --bins`.
Use the TSV's case list to select the cases, and the revision parser and exclusions
in [nix/rustc-tests.py](../nix/rustc-tests.py).
For every runnable case, run Charon and three separate rustc compilations, honoring
its edition, revision cfg, and other compile flags. For the rustc runs, replace any
source-selected Polonius flag (including the two-argument `-Z polonius=...` form)
with `-Zpolonius=next`, `-Zpolonius=legacy`, or `-Zpolonius=off`. Revision names do
not determine the baseline mode. Baselines are measured outcomes, not the test's
expected-result comments. Add `-Znext-solver=coherence`,
`--emit=metadata`, and `-Awarnings`; force the pinned toolchain for subprocesses.
Charon uses:

```text
--charon-borrow-check --error-on-warnings --deallocate-all-locals
--hide-marker-traits --reconstruct-panic-calls --treat-box-as-builtin
--no-serialize
```

Match reconstruction is enabled by borrow-checking itself; allocator types remain
visible because borrow checking forces `hide_allocator` off. Use the matching
Miri-built standard library. This run used four workers, a 90-second timeout and
a 6 GiB address-space limit per invocation. The Charon timeout is
`closures/deeply-nested_closures.rs`. Polonius-legacy times out on
`borrowck/multiple-mutable-borrows-error-65131.rs`. Charon hits the memory limit
on that macro-expanded case after reporting a borrow error; it is counted as a
resource failure, not agreement.

Standalone reductions use `--crate-type=lib --edition=2021` and the same flags,
unless another edition is stated. Test them without the UI harness's `does_fail`
annotations, which otherwise invert expected failures.

Inspect the actual uses and obligations of every Charon acceptance rejected by
both Polonius modes. Compile each displayed reduction with Charon, explicit NLL
(`-Zpolonius=off`), legacy, and next. The TSV records `polonius_next`,
`polonius_legacy`, `nll`, and `charon` outcomes separately; NLL never determines
the category. Harness exclusions have no measured compiler outcomes.
