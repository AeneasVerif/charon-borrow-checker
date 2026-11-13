# Why Charon rejects these 91 rustc-accepted cases

This report covers all **91 file/revision cases** in the saved comparison where
translation succeeds, Charon reports a borrow-checking error, and at least one of
NLL, Polonius Alpha, or Polonius Legacy accepts the program. They come from
**82 distinct source files**.

The failures are grouped by the best-supported cause, or by the observed failure
mechanism when a precise cause still needs investigation. They are **not 91
independent borrow-checker limitations**: several fail in generated drop glue,
closure methods, promoted-constant accesses, or derived equality rather than in
the operation named by the test.

## Scope and evidence

Inspected on 2026-11-12, using:

- [The saved result table](rustc_borrowck_results.tsv), selecting exactly
  `charon-borrow-rustc-accept` and `charon-borrow-polonius-legacy-accept`.
- [Run metadata](../borrowck-evaluation/run.json) and the per-case diagnostics and
  commands linked below.
- Charon `0.1.316 (2a6ef6c914bbaf09244fa09a2b4b4cba4ce2e828)`.
- The forked rustc `1.100.0-nightly (923c95cdf 2026-09-16)`,
  `charon-preserve-borrowck`. Source links and listings are pinned to
  `923c95cdf5ba65cea505aa2ea829f578e1506ed8`.
- Fresh `--print-llbc` runs of one revision of each of the 82 sources, using the
  **same release binaries** as the saved run (both binary hashes match).
  All 82 reproduced the same diagnostics as their saved logs. The other nine
  revisions are covered by their saved results, not claimed as additional reruns.

See [the evaluation methodology](borrow-check-evaluation.md) for the broader
experiment. No checker behavior was changed for this investigation.

| NLL | Alpha | Legacy | Cases |
| --- | --- | --- | ---: |
| accept | accept | accept | 74 |
| accept | accept | crash | 7 |
| reject | accept | accept | 4 |
| reject | reject | accept | 6 |
| **Total** | | | **91** |

Thus **81 pass NLL**, **85 pass Alpha**, and **6 are Legacy-only**.
The seven Legacy crashes are the associated/opaque-type liveness family, not
Legacy rejections. Revision names such as `nll` or `polonius` are part of the
test identifier; the table reports the independently run checker modes.

“Rustc accepts” is a comparison result, not a proof that every generalization
suggested by a test would be sound. In particular, none of this recommends
erasing function-item lifetimes or ignoring reachable UB.

### How to read the entries

Each entry gives the exact case identifiers and checker outcomes, an explanation
of the observed failure, diagnostic excerpts, and the original Rust source.
Several revisions share one source listing. Listings include other revisions and
functions that are **not** claimed to fail. Every listing has added comments
showing types recorded in Charon's LLBC trace, with the original lifetime IDs.
Type-name abbreviations are identified locally; trait-proof arguments and default
allocator arguments may be omitted for readability. For sources with multiple
revisions, the comments identify the revision traced. Generated temporaries keep
their LLBC names, and comments distinguish failures in generated cleanup or
methods from source-level operations. Where a diagnostic does not identify the
local being compared, the comments say so rather than attribute it to a guessed
variable.

Descriptions of concrete trace events are observations. Words such as “likely”,
“points to”, and “needs isolation” identify hypotheses about the underlying fix.
The groups are not exclusive semantic categories: a file may expose another
failure after its first blocker is fixed. Counts assign each case to one group
only and are not estimates of how many tests one patch will repair.

In diagnostics, `∅` means `MovedOut`, `⊥` means `Bottom`, and `T?` means
`MaybeMovedOut(T)`. Long diagnostic types are abbreviated below; linked logs
contain the full messages. Links into `borrowck-evaluation/` refer to the saved
local evaluation directory, which is not tracked in git.

## Groups

Classification completed by Nadri:

- **A:** Could be accepted, but our inference is too weak.
- **B:** Incompleteness of our representation, translation, or type handling.
- **C:** Would require more expressive types.

| Bucket | Cases | Source files |
| --- | ---: | ---: |
| A — Inference too weak | 45 | 40 |
| B — Representation/translation/type-handling incompleteness | 34 | 30 |
| C — More expressive types needed | 12 | 12 |
| **Total** | **91** | **82** |

The impossible-path group is split; its assignments are
[recorded below](#group-unreachable).

| Observed cause or failure family | Cases | Source files | Bucket |
| --- | ---: | ---: | --- |
| [Fake reads and shallow borrows treated as deep accesses](#group-fake) | 6 | 5 | A |
| [Known enum variants lost across promoted constants](#group-promoted) | 3 | 3 | B |
| [Two-phase reservation ends a pre-existing shared loan](#group-two-phase) | 1 | 1 | A |
| [Drops of moved-out fields and false drop-flag branches](#group-drop-moves) | 5 | 5 | A |
| [Enum cleanup after partial moves or loss of the discriminant](#group-drop-enum) | 6 | 6 | A |
| [Local initialization mismatches at joins and exits](#group-join) | 8 | 8 | A |
| [Dropping an owner still containing an escaping mutable reborrow](#group-drop-reborrow) | 6 | 5 | A |
| [Drop checks retain fields that the destructor cannot use](#group-drop-liveness) | 6 | 6 | B |
| [Associated and opaque results invalidated by lifetimes they need not retain](#group-alias-liveness) | 7 | 5 | B |
| [Associated-type outlives facts not available in the required form](#group-outlives) | 5 | 5 | B |
| [Outlives relationships in generated closure signatures](#group-closure-bounds) | 4 | 3 | B |
| [Associated-type equality not recovered by normalization](#group-normalize) | 3 | 2 | B |
| [Overconstrained lifetime instantiations and proof arguments](#group-instantiation) | 4 | 4 | B |
| [Impossible paths still considered reachable](#group-unreachable) | 14 | 14 | B: 2, C: 12 |
| [Borrow or field information lost during access and lifetime ending](#group-loan-precision) | 4 | 4 | A |
| [Branch-dependent reborrows and cursor updates](#group-flow) | 8 | 5 | A |
| [Raw-pointer creation constrained by an enum refinement](#group-raw) | 1 | 1 | A |
| **Total** | **91** | **82** | |

## Useful starting points

These are investigation priorities, not promises of one-line fixes.

1. **Two-phase reservation:** [lint-no-err](#example-59) directly shows a shared
   loan ended before reservation, rather than at activation.
2. **Fake/shallow accesses:** [capture-enum-field](#example-23),
   [issue-51348](#example-19), and [bindings-runpass-2](#example-70) each show
   exactly which bookkeeping operation invalidates a borrow or demands the
   wrong variant. The Polonius [issue-68934](#example-66) hits the same mechanism.
3. **Promoted enum values:** [let-else-ref-bindings-pass](#example-49) illustrates
   the loss of a known `Some` variant without a complicated lifetime problem.
4. **A plain loop exit:** [break.rs](#example-44) hits `() <: MovedOut` in its
   first integer-only loop. It is a cleaner starting point than the iterator
   tests with the same diagnostic.
5. **Implicit bounds and proof arguments:** [projection-where-clause-trait](#example-68)
   has the needed bound visibly present on the translated trait;
   [issue-26448-2](#example-79) shows a `Sized` proof creating an unwanted
   equality between the vector element lifetime and `'a`.
6. **Drop precision:** compare [self-field-consume-with-drop-type](#example-21)
   with [borrowck-field-sensitivity-rpass](#example-18). One tries to end an
   escaping reborrow during owner drop; the other checks a flagged drop of a
   definitely moved-out field. They need different explanations despite both
   failing at drop.

The implementation points used to interpret the traces are
[borrow_check.rs](../charon/src/transform/add_missing_info/borrow_check.rs)
(`VisitBorrowckPlaces`, `prepare_place_for_access`, `take_borrow`,
`without_lifetimes`, `transition_to`, and `run_terminator`) and
[flow_type_check.rs](../charon/src/transform/add_missing_info/borrow_check/flow_type_check.rs)
(`check_drop_glue_call`, `prove_outlives_in_scope`, and proof/type comparison).
For example, fake reads are prepared as copies, shallow borrows become shared
borrows, and drop-flag refinement currently specializes `MaybeMovedOut` but
does not make a definitely-moved-out place acceptable to a drop.

To reproduce a particular trace, start with its linked `commands.json`,
add `--print-llbc` to the Charon options, and replace the old temporary
`--out-dir` with an existing scratch directory. Use the evaluated release
binary and set `CHARON_MIRI_SYSROOTS` to the `charon_sysroot` recorded in
`run.json`; otherwise the default local Miri sysroot may belong to the
unpatched toolchain.

<a id="group-fake"></a>

## Fake reads and shallow borrows treated as deep accesses

The checker prepares a `FakeRead` as a copy of the entire place and models a shallow borrow as a deep shared borrow. These are deliberately conservative approximations, but here they end loans or demand a valid field projection that rustc's bookkeeping operation does not require. The failing operation is not necessarily the source-level borrow.

<a id="example-19"></a>

### 19. `borrowck/issue-51348-multi-ref-mut-in-guard.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/issue-51348-multi-ref-mut-in-guard.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/issue-51348-multi-ref-mut-in-guard.rs`](../borrowck-evaluation/cases/borrowck/issue-51348-multi-ref-mut-in-guard.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/borrowck/issue-51348-multi-ref-mut-in-guard.rs/commands.json) |

The or-pattern creates a mutable borrow of a payload for `v`, then rustc makes a shallow borrow of the scrutinee for the guard. Charon treats that as a deep shared borrow, ends the payload loan, and changes `v` to bottom. The guard's `*v > 0` then fails. The trace directly shows the loan ending before `_3 = &'19 shallow (*x)`.

Diagnostic excerpts:

```text
cannot project a bottom
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// We used to ICE if you had a single match arm with multiple
// candidate patterns with `ref mut` identifiers used in the arm's
// guard.
//
// Also, this test expands on the original bug's example by actually
// trying to double check that we are matching against the right part
// of the input data based on which candidate pattern actually fired.

//@ run-pass

fn foo(x: &mut Result<(u32, u32), (u32, u32)>) -> u32 {
    match *x {
        Ok((ref mut v, _)) | Err((_, ref mut v))
            // Charon's failing Ok path; R abbreviates Result<(u32, u32), (u32, u32)>.
            // After binding v:
            // x: &'_0 mut (R | R::Ok { _0: (mut_loan '16 u32, u32), .. })
            // v: &'16 mut u32
            //
            // The guard reads v through another local, v_5 = &v.
            // After that borrow and the generated shallow borrow of x:
            // x: shared_loan '18 &'_0 mut (R | R::Ok { _0: (mut_loan '16 u32, u32), .. })
            // v: shared_loan '17 &'16 mut u32
            // v_5: &'17 &'16 mut u32
            //
            // Preparing the generated shallow borrow of *x ends '16:
            // x: shared_loan '18 &'_0 mut (R | R::Ok { _0: (u32, u32), .. })
            // v: shared_loan '17 ⊥
            // v_5: &'17 ⊥
            // ERROR: *v in the guard is lowered to **v_5, which projects through ⊥.
            if *v > 0 => { *v }
        _ => { 0 }
    }
}

fn main() {
    assert_eq!(foo(&mut Ok((3, 4))), 3);
    assert_eq!(foo(&mut Err((3, 4))), 4);
}
```

</details>

<a id="example-23"></a>

### 23. `closures/2229_closure_analysis/capture-enum-field.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/closures/2229_closure_analysis/capture-enum-field.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`closures/2229_closure_analysis/capture-enum-field.rs`](../borrowck-evaluation/cases/closures/2229_closure_analysis/capture-enum-field.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/closures/2229_closure_analysis/capture-enum-field.rs/commands.json) |

The red, green, and blue closures borrow different fields of a single-variant enum. Creating `green` emits `fake_read(color)`; Charon prepares it as a whole-value copy, ends red's field loan, and sets `red := bottom`. The next fake read similarly invalidates `green`. The first call fails when borrowing the now-bottom `red` closure. This is directly visible in the trace, not a failure to recognize the three fields as distinct.

Diagnostic excerpts:

```text
cannot use an uninitialized value
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ edition:2021
//@ run-pass

#[derive(Debug, PartialEq, Eq)]
pub enum Color {
    RGB(u8, u8, u8),
}

fn main() {
    let mut color = Color::RGB(0, 0, 0);
    let mut red = |v| {
        let Color::RGB(ref mut r, _, _) = color;
        *r = v;
    };
    // Red, Green, and Blue abbreviate the three generated closure type names.
    // color: Color::RGB { _0: mut_loan '63 u8, .. }
    // red: Red<'65> { _0: &'63 mut u8, .. }
    //
    // The generated fake_read(color) before constructing green ends '63 and '65:
    // color: Color::RGB { _0: u8, .. }
    // red: ⊥
    let mut green = |v| {
        let Color::RGB(_, ref mut g, _) = color;
        *g = v;
    };
    // color: Color::RGB { _0: u8, _1: mut_loan '66 u8, .. }
    // green: Green<'68> { _0: &'66 mut u8, .. }
    //
    // The next fake_read(color), before constructing blue, ends '66 and '68:
    // color: Color::RGB { _0: u8, _1: u8, .. }
    // green: ⊥
    let mut blue = |v| {
        let Color::RGB(_, _, ref mut b) = color;
        *b = v;
    };
    // color: Color::RGB { _0: u8, _1: u8, _2: mut_loan '69 u8, .. }
    // blue: Blue<'71> { _0: &'69 mut u8, .. }
    // red: ⊥
    // ERROR: the call first takes &mut red, but red is already ⊥.
    red(1);
    green(2);
    blue(3);
    assert_eq!(Color::RGB(1, 2, 3), color);
}
```

</details>

<a id="example-26"></a>

### 26. `closures/2229_closure_analysis/unresolvable-upvar-issue-87987.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/closures/2229_closure_analysis/unresolvable-upvar-issue-87987.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`closures/2229_closure_analysis/unresolvable-upvar-issue-87987.rs`](../borrowck-evaluation/cases/closures/2229_closure_analysis/unresolvable-upvar-issue-87987.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/closures/2229_closure_analysis/unresolvable-upvar-issue-87987.rs/commands.json) |

The nonbinding array patterns in the closures do not need to capture `arr`, so `mref = &mut arr` remains usable in Rust. Charon's bookkeeping reads of the captured-place candidates instead end that borrow, and the later formatting call fails while taking a reference to `mref`. This belongs with fake-read precision, not a requirement to allow two real mutable captures of the array.

Diagnostic excerpts:

```text
cannot use an uninitialized value
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! When a closure syntactically captures a place, but doesn't actually capture
//! it, make sure MIR building doesn't ICE when handling that place.
//!
//! Under the Rust 2021 disjoint capture rules, this sort of non-capture can
//! occur when a place is only inspected by infallible non-binding patterns.

// FIXME(#135985): On its own, this test should probably just be check-pass.
// But there are few/no other tests that use non-binding array patterns and
// invoke the later parts of the compiler, so building/running has some value.

//@ run-pass
//@ edition:2021

#[expect(dead_code)]
struct Props {
    field_1: u32,
    field_2: u32,
}

fn main() {
    // Test 1
    let props_2 = Props { field_1: 1, field_2: 1 };

    let _ = || {
        let _: Props = props_2;
    };

    // Test 2
    let mut arr = [1, 3, 4, 5];

    let mref = &mut arr;
    // arr: mut_loan '53 [i32; 4usize]
    // mref: &'53 mut [i32; 4usize]

    // These array patterns don't need to inspect the array, so the array
    // isn't captured.
    // Preparing the generated fake_read(arr) before constructing _c ends '53:
    // arr: [i32; 4usize]
    // mref: ⊥
    let _c = || match arr {
        [_, _, _, _] => println!("C"),
    };
    let _d = || match arr {
        [_, .., _] => println!("D"),
    };
    let _e = || match arr {
        [_, ..] => println!("E"),
    };

    // mref: ⊥
    // ERROR: formatting first takes &mref, which Charon rejects as uninitialized.
    println!("{:#?}", mref);
}
```

</details>

<a id="example-66"></a>

### 66. `nll/polonius/nll-problem-case-3-issue-68934.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-68934.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/polonius/nll-problem-case-3-issue-68934.rs.legacy`](../borrowck-evaluation/cases/nll/polonius/nll-problem-case-3-issue-68934.rs.legacy/charon.log) | reject | accept | accept | [commands](../borrowck-evaluation/cases/nll/polonius/nll-problem-case-3-issue-68934.rs.legacy/commands.json) |
| [`nll/polonius/nll-problem-case-3-issue-68934.rs.polonius`](../borrowck-evaluation/cases/nll/polonius/nll-problem-case-3-issue-68934.rs.polonius/charon.log) | reject | accept | accept | [commands](../borrowck-evaluation/cases/nll/polonius/nll-problem-case-3-issue-68934.rs.polonius/commands.json) |

Although this is named as a Polonius problem-case-3 test, the observed first failure is the shallow-borrow approximation. In `deep_fetch`, the guard binds a mutable reference into `ABranch`; the later shallow borrow of the scrutinee ends that field loan and changes `a_9` to bottom. The recursive call subsequently tries to reborrow through `a_9` and fails. Both revisions are accepted by Alpha and Legacy. Fixing this earlier blocker may reveal a separate flow-sensitive issue, so it is not yet evidence that a new flow algorithm is needed.

Diagnostic excerpts:

```text
cannot project a bottom
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
#![crate_type = "lib"]

// This is part of a collection of regression tests related to the NLL problem case 3 that was
// deferred from the implementation of the NLL RFC, and left to be implemented by polonius. They are
// from open issues, e.g. tagged fixed-by-polonius, to ensure that the polonius alpha analysis does
// handle them, as does the datalog implementation.

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] known-bug: #68934
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] check-pass
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

enum Either<A, B> {
    Left(A),
    Right(B),
}

enum Tree<'a, A, B> {
    ALeaf(A),
    BLeaf(B),
    ABranch(&'a mut Tree<'a, A, B>, A),
    BBranch(&'a mut Tree<'a, A, B>, B),
}

impl<'a, A: PartialOrd, B> Tree<'a, A, B> {
    fn deep_fetch(&mut self, value: Either<A, B>) -> Result<&mut Self, (&mut Self, Either<A, B>)> {
        match (self, value) {
            // Charon (legacy revision), while checking the guard:
            //   a_9: shared_loan '383 &'382 mut
            //          (&'435 mut Tree<'436, A, B> | &'a mut Tree<'a, A, B>)
            //   a_10: &'383 &'382 mut
            //           (&'435 mut Tree<'436, A, B> | &'a mut Tree<'a, A, B>)
            // The generated shallow borrow of the scrutinee (*_3._0) ends '382:
            //   a_9: shared_loan '383 ⊥
            //   a_10: &'383 ⊥
            // ERROR preparing the recursive call's receiver through *(*a_9):
            // cannot project a bottom. The failure precedes the call itself.
            (Tree::ABranch(ref mut a, ref v), Either::Left(vv)) if v > &vv => {
                a.deep_fetch(Either::Left(vv))
            }

            (this, _v) => Err((this, _v)),
        }
    }
}
```

</details>

<a id="example-70"></a>

### 70. `or-patterns/bindings-runpass-2.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/or-patterns/bindings-runpass-2.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`or-patterns/bindings-runpass-2.rs`](../borrowck-evaluation/cases/or-patterns/bindings-runpass-2.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/or-patterns/bindings-runpass-2.rs/commands.json) |

In `or_at`, the trace is on the `Err` path but rustc emits a shallow borrow of the `Ok` field as part of guard bookkeeping. Charon insists that this be a valid actual field access, so the active-variant check rejects it. This is not a failure to refine the scrutinee to `Err`: the trace has exactly that refinement. Shallow-borrow handling needs to distinguish the compiler's bookkeeping from a real borrow of the inactive field.

Diagnostic excerpts:

```text
to access an enum field, the right variant must be active
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

fn or_at(x: Result<u32, u32>) -> u32 {
    match x {
        Ok(x @ 4) | Err(x @ (6 | 8)) => x,
        Ok(x @ 1 | x @ 2) => x,
        // Charon while preparing this guard (x_1 is the scrutinee):
        //   x_1: Result<u32, u32>::Err { _0: shared_loan '6 u32, .. }
        //   x_14: &'6 u32
        // A shallow borrow of the whole scrutinee adds shared_loan '7 around x_1.
        // ERROR on the next generated shallow borrow:
        //   &'8 shallow (x_1 as Result::Ok)._0
        // The active variant is Err, not Ok. This is a generated guard borrow,
        // not a projection explicitly written in the source.
        Err(x @ (0..=10 | 30..=40)) if x % 2 == 0 => x + 100,
        Err(x @ 0..=40) => x + 200,
        _ => 500,
    }
}

fn main() {
    assert_eq!(or_at(Ok(1)), 1);
    assert_eq!(or_at(Ok(2)), 2);
    assert_eq!(or_at(Ok(3)), 500);
    assert_eq!(or_at(Ok(4)), 4);
    assert_eq!(or_at(Ok(5)), 500);
    assert_eq!(or_at(Ok(6)), 500);
    assert_eq!(or_at(Err(1)), 201);
    assert_eq!(or_at(Err(2)), 102);
    assert_eq!(or_at(Err(3)), 203);
    assert_eq!(or_at(Err(4)), 104);
    assert_eq!(or_at(Err(5)), 205);
    assert_eq!(or_at(Err(6)), 6);
    assert_eq!(or_at(Err(7)), 207);
    assert_eq!(or_at(Err(8)), 8);
    assert_eq!(or_at(Err(20)), 220);
    assert_eq!(or_at(Err(34)), 134);
    assert_eq!(or_at(Err(50)), 500);
}
```

</details>

<a id="group-promoted"></a>

## Known enum variants lost across promoted constants

The match tests one place, but the subsequent field borrow uses a reference obtained from a promoted constant. The constant's declared type does not carry its known variant, and the match refinement of the original place does not transfer to it. These are real field projections, unlike the shallow-borrow case above.

<a id="example-49"></a>

### 49. `let-else/let-else-ref-bindings-pass.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/let-else/let-else-ref-bindings-pass.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`let-else/let-else-ref-bindings-pass.rs`](../borrowck-evaluation/cases/let-else/let-else-ref-bindings-pass.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/let-else/let-else-ref-bindings-pass.rs/commands.json) |

The failing `ref_` binding tests an ordinary `Option`, then borrows the payload through `const {promoted_const}`. The trace gives that constant type `&'static Option<()>`, without a `Some` refinement. The subsequent `as Some` projection therefore fails even though the promoted value is known to be `Some(())`. The match's refinement belongs to a different place.

Diagnostic excerpts:

```text
to access an enum field, the right variant must be active
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass


#![allow(unused_variables)]

fn ref_() {
    let bytes: Vec<u8> = b"Hello"[..].to_vec();
    let some = Some(bytes);

    // Charon reads this through a promoted constant:
    //   _34: &'static Option<()>
    // The other temporary _10 is known to be Option<()>::Some { .. },
    // but _34's pointee has no active variant.
    // ERROR taking &'77 ((*_34) as Some)._0: the right variant must be active.
    let Some(ref a) = Some(()) else { return };

    // | ref | type annotation | & |
    // | --- | --------------- | - |
    // | x   | x               |   | error
    // | x   | x               | x | error
    // |     | x               |   | error
    // |     | x               | x | error
    // | x   |                 |   |
    let Some(ref a) = some else { return }; // OK
    let b: &[u8] = a;

    // | x   |                 | x |
    let Some(ref a) = &some else { return }; // OK
    let b: &[u8] = a;


    // |     |                 | x |
    let Some(a) = &some else { return }; // OK
    let b: &[u8] = a;

    let Some(a): Option<&[u8]> = some.as_deref() else { return }; // OK
    let b: &[u8] = a;
    let Some(ref  a): Option<&[u8]> = some.as_deref() else { return }; // OK
    let b: &[u8] = a;
}

fn ref_mut() {
    // This `ref mut` case had an ICE, see issue #89960
    let Some(ref mut a) = Some(()) else { return };

    let bytes: Vec<u8> = b"Hello"[..].to_vec();
    let mut some = Some(bytes);

    // | ref mut | type annotation | &mut |
    // | ------- | --------------- | ---- |
    // | x       | x               |      | error
    // | x       | x               | x    | error
    // |         | x               |      | error
    // |         | x               | x    | error
    // | x       |                 |      |
    let Some(ref mut a) = some else { return }; // OK
    let b: &mut [u8] = a;

    // | x       |                 | x    |
    let Some(ref mut a) = &mut some else { return }; // OK
    let b: &mut [u8] = a;

    // |         |                 | x    |
    let Some(a) = &mut some else { return }; // OK
    let b: &mut [u8] = a;

    let Some(a): Option<&mut [u8]> = some.as_deref_mut() else { return }; // OK
    let b: &mut [u8] = a;
    let Some(ref mut a): Option<&mut [u8]> = some.as_deref_mut() else { return }; // OK
    let b: &mut [u8] = a;
}

fn main() {
    ref_();
    ref_mut();
}
```

</details>

<a id="example-71"></a>

### 71. `or-patterns/consistent-bindings.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/or-patterns/consistent-bindings.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`or-patterns/consistent-bindings.rs`](../borrowck-evaluation/cases/or-patterns/consistent-bindings.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/or-patterns/consistent-bindings.rs/commands.json) |

The first reported field borrow is through a promoted reference to a constant `Result`. Charon knows the tested original place's variant but types the separately loaded promoted reference as the general enum. Accessing its `Ok` payload then fails. The failure precedes the need to understand every later or-pattern in this large source.

Diagnostic excerpts:

```text
to access an enum field, the right variant must be active
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// Check that or-patterns with consistent bindings across arms are allowed.

//@ edition:2018

//@ check-pass

fn main() {
    // One level:
    let (Ok(a) | Err(a)) = Ok(0);
    // Charon reads the reference pattern through a promoted constant:
    //   _35: &'static Result<i32, i32>
    // ERROR taking &'17 ((*_35) as Result::Ok)._0: the right variant
    // must be active. _35's type does not retain the constant's Ok variant.
    let (Ok(ref a) | Err(ref a)) = Ok(0);
    let (Ok(ref mut a) | Err(ref mut a)) = Ok(0);

    // Two levels:
    enum Tri<S, T, U> {
        V1(S),
        V2(T),
        V3(U),
    }
    use Tri::*;

    let (Ok((V1(a) | V2(a) | V3(a), b)) | Err(Ok((a, b)) | Err((a, b)))): Result<_, Result<_, _>> =
        Ok((V1(1), 1));

    let (Ok((V1(a) | V2(a) | V3(a), ref b)) | Err(Ok((a, ref b)) | Err((a, ref b)))): Result<
        _,
        Result<_, _>,
    > = Ok((V1(1), 1));

    // Three levels:
    let (
        a,
        Err((ref mut b, ref c, d))
        | Ok((
            Ok(V1((ref c, d)) | V2((d, ref c)) | V3((ref c, Ok((_, d)) | Err((d, _)))))
            | Err((ref c, d)),
            ref mut b,
        )),
    ): (_, Result<_, _>) = (1, Ok((Ok(V3((1, Ok::<_, (i32, i32)>((1, 1))))), 1)));
}
```

</details>

<a id="example-73"></a>

### 73. `or-patterns/issue-70413-no-unreachable-pat-and-guard.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/or-patterns/issue-70413-no-unreachable-pat-and-guard.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`or-patterns/issue-70413-no-unreachable-pat-and-guard.rs`](../borrowck-evaluation/cases/or-patterns/issue-70413-no-unreachable-pat-and-guard.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/or-patterns/issue-70413-no-unreachable-pat-and-guard.rs/commands.json) |

Here too, the first failing borrow uses a promoted constant, loaded as `&'static Option<(i32, i32)>`, and immediately projects the `Some` payload. No `Some` refinement is attached to that loaded reference, despite the known initializer. The guard/or-pattern retry logic may matter later, but the observed rejection is this missing promoted-value refinement.

Diagnostic excerpts:

```text
to access an enum field, the right variant must be active
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

#![deny(unreachable_patterns)]

fn main() {
    match (3, 42) {
        (a, _) | (_, a) if a > 10 => {}
        _ => unreachable!(),
    }

    // Charon reads the guard binding through a promoted constant:
    //   _31: &'static Option<(i32, i32)>
    // ERROR taking &'21 ((*_31) as Option::Some)._0._0:
    // the right variant must be active. The promoted reference's type
    // does not retain the Some variant.
    match Some((3, 42)) {
        Some((a, _)) | Some((_, a)) if a > 10 => {}
        _ => unreachable!(),
    }

    match Some((3, 42)) {
        Some((a, _) | (_, a)) if a > 10 => {}
        _ => unreachable!(),
    }
}
```

</details>

<a id="group-two-phase"></a>

## Two-phase reservation ends a pre-existing shared loan

Reservation must permit existing shared borrows until activation. In this example, access preparation ends the shared loan before constructing the reserved reference; the later argument evaluation consequently sees bottom.

<a id="example-59"></a>

### 59. `nll/lint-no-err.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/lint-no-err.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/lint-no-err.rs`](../borrowck-evaluation/cases/nll/lint-no-err.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/lint-no-err.rs/commands.json) |

After `prev = conflict.get()`, the trace has a shared loan of `conflict` and a live `prev`. Preparing the receiver reservation for `conflict.insert(*prev + *x)` ends that shared loan and sets `prev := bottom`, before constructing `reserved (... &mut Repro)`. Reading `*prev` for the argument then fails. The two-phase access-preparation path, not activation after argument evaluation, is the immediate culprit.

Diagnostic excerpts:

```text
cannot project a bottom
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

// mir borrowck previously incorrectly set `tainted_by_errors`
// when buffering lints, which resulted in ICE later on,
// see #94502.

struct Repro;
impl Repro {
    fn get(&self) -> &i32 {
        &3
    }

    fn insert(&mut self, _: i32) {}
}

fn main() {
    let x = &0;
    let mut conflict = Repro;
    let prev = conflict.get();
    // Charon before preparing insert's receiver:
    //   conflict: shared_loan '10 Repro { .. }
    //   prev: &'14 i32
    // Preparing the two-phase borrow ends '10 and '14, making prev: ⊥.
    // The reservation then has:
    //   conflict: two_phase_loan '21 (Repro | Repro { .. }) '15 Repro
    //   _6: reserved '21 (&'15 mut Repro)
    // ERROR evaluating *prev for the argument: cannot project a bottom.
    // This happens before the reserved borrow is activated.
    conflict.insert(*prev + *x);
}
```

</details>

<a id="group-drop-moves"></a>

## Drops of moved-out fields and false drop-flag branches

There are two related but distinct mechanisms here. Some cleanup paths execute a drop even though a detected drop flag protects a definitely moved-out place. Others call a whole-aggregate drop interface after moving a field out. The traces distinguish them; a single change to drop-flag detection would not address both.

<a id="example-18"></a>

### 18. `borrowck/borrowck-field-sensitivity-rpass.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/borrowck-field-sensitivity-rpass.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/borrowck-field-sensitivity-rpass.rs`](../borrowck-evaluation/cases/borrowck/borrowck-field-sensitivity-rpass.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/borrowck/borrowck-field-sensitivity-rpass.rs/commands.json) |

The failures are `move_after_assign_after_move` and `move_after_assign_after_fu_move`. On cleanup, the trace knows `x.b = MovedOut`, and `_8` is explicitly recognized as its drop flag, yet the `if _8` true branch is checked as if it could drop a `Box` there. Thus this instance is not simply a failure to detect the flag. The checker needs to handle the definitely-moved-out branch consistently with drop-flag refinement; weakening ordinary move checking would be wrong.

Diagnostic excerpts:

```text
∅ is not a subtype of Box<isize, Global>[{built_in impl MetaSized for isize}, {built_in impl Sized for Global}, impl_Allocator_for_Global]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
#![allow(unused_mut)]
#![allow(unused_variables)]
#![allow(dropping_copy_types)]

struct A { a: isize, b: Box<isize> }
struct B { a: Box<isize>, b: Box<isize> }

fn move_after_copy() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.a);
    drop(x.b);
}

fn move_after_fu_copy() {
    let x = A { a: 1, b: Box::new(2) };
    let _y = A { b: Box::new(3), .. x };
    drop(x.b);
}

fn fu_move_after_copy() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.a);
    let _y = A { a: 3, .. x };
}

fn fu_move_after_fu_copy() {
    let x = A { a: 1, b: Box::new(2) };
    let _y = A { b: Box::new(3), .. x };
    let _z = A { a: 4, .. x };
}

fn copy_after_move() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    drop(x.a);
}

fn copy_after_fu_move() {
    let x = A { a: 1, b: Box::new(2) };
    let y = A { a: 3, .. x };
    drop(x.a);
}

fn fu_copy_after_move() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    let _y = A { b: Box::new(3), .. x };
}

fn fu_copy_after_fu_move() {
    let x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    let _z = A { b: Box::new(3), .. x };
}

fn borrow_after_move() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    let p = &x.a;
    drop(*p);
}

fn borrow_after_fu_move() {
    let x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    let p = &x.a;
    drop(*p);
}

fn move_after_borrow() {
    let x = A { a: 1, b: Box::new(2) };
    let p = &x.a;
    drop(x.b);
    drop(*p);
}

fn fu_move_after_borrow() {
    let x = A { a: 1, b: Box::new(2) };
    let p = &x.a;
    let _y = A { a: 3, .. x };
    drop(*p);
}

fn mut_borrow_after_mut_borrow() {
    let mut x = A { a: 1, b: Box::new(2) };
    let p = &mut x.a;
    let q = &mut x.b;
    drop(*p);
    drop(**q);
}

fn move_after_move() {
    let x = B { a: Box::new(1), b: Box::new(2) };
    drop(x.a);
    drop(x.b);
}

fn move_after_fu_move() {
    let x = B { a: Box::new(1), b: Box::new(2) };
    let y = B { a: Box::new(3), .. x };
    drop(x.a);
}

fn fu_move_after_move() {
    let x = B { a: Box::new(1), b: Box::new(2) };
    drop(x.a);
    let z = B { a: Box::new(3), .. x };
    drop(z.b);
}

fn fu_move_after_fu_move() {
    let x = B { a: Box::new(1), b: Box::new(2) };
    let _y = B { b: Box::new(3), .. x };
    let _z = B { a: Box::new(4), .. x };
}

fn copy_after_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x = A { a: 3, b: Box::new(4) };
    drop(*x.b);
}

fn copy_after_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x = A { a: 3, b: Box::new(4) };
    drop(*x.b);
}

fn copy_after_field_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x.b = Box::new(3);
    drop(*x.b);
}

fn copy_after_field_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x.b = Box::new(3);
    drop(*x.b);
}

fn borrow_after_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x = A { a: 3, b: Box::new(4) };
    let p = &x.b;
    drop(**p);
}

fn borrow_after_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x = A { a: 3, b: Box::new(4) };
    let p = &x.b;
    drop(**p);
}

fn borrow_after_field_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x.b = Box::new(3);
    let p = &x.b;
    drop(**p);
}

fn borrow_after_field_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x.b = Box::new(3);
    let p = &x.b;
    drop(**p);
}

// Charon on this function's generated cleanup branch:
// x: A { b: ∅, .. }
// _8: bool, recognized as the drop flag for x.b.
// The true branch still tries to drop x.b as Box<isize, Global>.
// ERROR: ∅ <: Box<isize, Global>. This is a cleanup drop, not drop(x.b)'s argument move.
fn move_after_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = x.b;
    x = A { a: 3, b: Box::new(4) };
    drop(x.b);
}

// Charon on this function's generated cleanup branch:
// x: A { b: ∅, .. }; _8: bool (drop flag for x.b).
// ERROR: its true branch calls drop glue requiring Box<isize, Global>, but x.b is ∅.
fn move_after_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x = A { a: 3, b: Box::new(4) };
    drop(x.b);
}

fn move_after_field_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x.b = Box::new(3);
    drop(x.b);
}

fn move_after_field_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x.b = Box::new(3);
    drop(x.b);
}

fn copy_after_assign_after_uninit() {
    let mut x: A;
    x = A { a: 1, b: Box::new(2) };
    drop(x.a);
}

fn borrow_after_assign_after_uninit() {
    let mut x: A;
    x = A { a: 1, b: Box::new(2) };
    let p = &x.a;
    drop(*p);
}

fn move_after_assign_after_uninit() {
    let mut x: A;
    x = A { a: 1, b: Box::new(2) };
    drop(x.b);
}

fn main() {
    move_after_copy();
    move_after_fu_copy();
    fu_move_after_copy();
    fu_move_after_fu_copy();
    copy_after_move();
    copy_after_fu_move();
    fu_copy_after_move();
    fu_copy_after_fu_move();

    borrow_after_move();
    borrow_after_fu_move();
    move_after_borrow();
    fu_move_after_borrow();
    mut_borrow_after_mut_borrow();

    move_after_move();
    move_after_fu_move();
    fu_move_after_move();
    fu_move_after_fu_move();

    copy_after_assign_after_move();
    copy_after_assign_after_fu_move();
    copy_after_field_assign_after_move();
    copy_after_field_assign_after_fu_move();

    borrow_after_assign_after_move();
    borrow_after_assign_after_fu_move();
    borrow_after_field_assign_after_move();
    borrow_after_field_assign_after_fu_move();

    move_after_assign_after_move();
    move_after_assign_after_fu_move();
    move_after_field_assign_after_move();
    move_after_field_assign_after_fu_move();

    copy_after_assign_after_uninit();
    borrow_after_assign_after_uninit();
    move_after_assign_after_uninit();
}
```

</details>

<a id="example-24"></a>

### 24. `closures/2229_closure_analysis/migrations/insignificant_drop.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/closures/2229_closure_analysis/migrations/insignificant_drop.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`closures/2229_closure_analysis/migrations/insignificant_drop.rs`](../borrowck-evaluation/cases/closures/2229_closure_analysis/migrations/insignificant_drop.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/closures/2229_closure_analysis/migrations/insignificant_drop.rs/commands.json) |

The macro produces eleven failing generated `FnOnce::call_once` methods. Each moves the captured tuple's `Mutex<i32>` field into the return value, then calls drop glue on the partially moved closure environment. Charon's drop signature still requires that field to have type `Mutex<i32>`, so it rejects `MovedOut`. This is aggregate drop handling, not the migration lint or the significance of a particular destructor.

Diagnostic excerpts:

```text
∅ is not a subtype of Mutex<i32>[{built_in impl MetaSized for i32}]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
//@ run-rustfix

#![deny(rust_2021_incompatible_closure_captures)]
#![allow(unused)]

// Test cases for types that implement an insignificant drop (stlib defined)

macro_rules! test_insig_dtor_for_type {
    ($t: ty, $disambiguator: ident) => {
        mod $disambiguator {
            use std::collections::*;
            use std::rc::Rc;
            use std::sync::Mutex;

            fn test_for_type(t: $t) {
                let tup = (Mutex::new(0), t);

                // Charon in the generated FnOnce::call_once, e.g. the vec_i32 expansion:
                // _1: Closure { _0: (∅, Vec<i32, Global>), .. } after moving tup.0
                // _0 (return): Mutex<i32>
                // Closure abbreviates that expansion's generated closure type.
                // ERROR dropping _1: the captured tuple's first field is ∅, but drop requires Mutex<i32>.
                // The other reported macro expansions fail at this same moved field.
                let _c = || tup.0;
            }
        }
    };
}

test_insig_dtor_for_type!(i32, prim_i32);
test_insig_dtor_for_type!(Vec<i32>, vec_i32);
test_insig_dtor_for_type!(String, string);
test_insig_dtor_for_type!(Vec<String>, vec_string);
test_insig_dtor_for_type!(HashMap<String, String>, hash_map);
test_insig_dtor_for_type!(BTreeMap<String, i32>, btree_map);
test_insig_dtor_for_type!(LinkedList<String>, linked_list);
test_insig_dtor_for_type!(Rc<i32>, rc_i32);
test_insig_dtor_for_type!(Rc<String>, rc_string);
test_insig_dtor_for_type!(std::vec::IntoIter<String>, vec_into_iter);
test_insig_dtor_for_type!(btree_map::IntoIter<String, String>, btree_map_into_iter);
test_insig_dtor_for_type!(std::array::IntoIter<String, 5>, array_into_iter);

fn main() {}
```

</details>

<a id="example-25"></a>

### 25. `closures/2229_closure_analysis/run_pass/by_value.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/closures/2229_closure_analysis/run_pass/by_value.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`closures/2229_closure_analysis/run_pass/by_value.rs`](../borrowck-evaluation/cases/closures/2229_closure_analysis/run_pass/by_value.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/closures/2229_closure_analysis/run_pass/by_value.rs/commands.json) |

In `big_box`'s generated `FnOnce::call_once`, the closure moves the `[SomeLargeType; 32]` payload out of its captured box. Dropping the remaining closure environment later demands the array type where the trace has `MovedOut`. The observed blocker is the partially moved captured aggregate/box at drop, not the legal move out of the owned Box itself.

Diagnostic excerpts:

```text
∅ is not a subtype of [SomeLargeType; 32usize]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ edition:2021
//@ run-pass

// Test that ByValue captures compile successfully especially when the captures are
// dereferenced within the closure.

#[derive(Debug, Default)]
struct SomeLargeType;
struct MuchLargerType([SomeLargeType; 32]);

fn big_box() {
    let s = MuchLargerType(Default::default());
    let b = Box::new(s);
    let t = (b, 10);

    let c = || {
        // Charon in this closure's generated FnOnce::call_once, after this move:
        // _1: Closure<'_0> {
        //     _0: Box<MuchLargerType, Global> { 0: MuchLargerType { _0: ∅, .. }, .. }, .. }
        // Closure abbreviates the generated closure type.
        // p has the moved array; before storage_dead(p), its type is [SomeLargeType; 32usize].
        // ERROR at the later drop of _1: the old array field is ∅, not [SomeLargeType; 32usize].
        let p = t.0.0;
        println!("{} {:?}", t.1, p);
    };

    c();
}

fn main() {
    big_box();
}
```

</details>

<a id="example-31"></a>

### 31. `destructuring-assignment/tuple_destructure.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/destructuring-assignment/tuple_destructure.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`destructuring-assignment/tuple_destructure.rs`](../borrowck-evaluation/cases/destructuring-assignment/tuple_destructure.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/destructuring-assignment/tuple_destructure.rs/commands.json) |

In the non-Copy destructuring-assignment portion of `main`, a tuple temporary is moved into the assignment destinations. Later cleanup reaches a conditional drop of `_278` while the trace has `_278 = MovedOut`; its boolean is identified as a drop flag. As in the field-sensitivity test, this is a definitely-moved-out cleanup branch, not rejection of swapping initialized Strings in ordinary execution.

Diagnostic excerpts:

```text
∅ is not a subtype of String
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

fn main() {
    let (mut a, mut b);
    (a, b) = (0, 1);
    assert_eq!((a, b), (0, 1));
    (b, a) = (a, b);
    assert_eq!((a, b), (1, 0));
    (a, .., b) = (1, 2);
    assert_eq!((a, b), (1, 2));
    (.., a) = (1, 2);
    assert_eq!((a, b), (2, 2));
    (..) = (3, 4);
    assert_eq!((a, b), (2, 2));
    (b, ..) = (5, 6, 7);
    assert_eq!(b, 5);
    (a, _) = (8, 9);
    assert_eq!(a, 8);

    // Test for a non-Copy type (String):
    let (mut c, mut d);
    (c, d) = ("c".to_owned(), "d".to_owned());
    assert_eq!(c, "c");
    assert_eq!(d, "d");
    (d, c) = (c, d);
    assert_eq!(c, "d");
    assert_eq!(d, "c");

    // Test nesting/parentheses:
    ((a, b)) = (0, 1);
    assert_eq!((a, b), (0, 1));
    // Charon during this destructuring assignment:
    // _279: ((i32, i32), ∅) after moving its String field into _278.
    // _278: String, then ∅ after moving it onward.
    // _362: bool, the detected drop flag for _278.
    // ERROR on a generated cleanup branch: drop(_278) requires String, but _278 is ∅.
    (((a, b)), (c)) = ((2, 3), d);
    assert_eq!((a, b), (2, 3));
    assert_eq!(c, "c");
    ((a, .., b), .., (..)) = ((4, 5), ());
    assert_eq!((a, b), (4, 5));
}
```

</details>

<a id="example-43"></a>

### 43. `dropck/issue-54943-1.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/dropck/issue-54943-1.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`dropck/issue-54943-1.rs`](../borrowck-evaluation/cases/dropck/issue-54943-1.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/dropck/issue-54943-1.rs/commands.json) |

After the destructured String is moved into `foo`, cleanup reaches `drop a1` with `a1 = MovedOut`. The trace identifies `_13` as the relevant drop flag but still checks that true branch with the moved-out state. The signature lifetime/type annotation on the other tuple field is not the observed error here.

Diagnostic excerpts:

```text
∅ is not a subtype of String
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// This test is a minimal version of an ICE in the dropck-eyepatch tests
// found in the fix for #54943.

//@ check-pass

fn foo<T>(_t: T) {
}

fn main() {
    struct A<'a, B: 'a>(&'a B);
    let (a1, a2): (String, A<_>) = (String::from("auto"), A(&"this"));
    // Charon after moving the arguments:
    // a1: ∅; a2: ∅; _13: bool (drop flag for a1).
    // On a generated cleanup branch, if _13 is taken:
    // ERROR: drop(a1) requires String but a1 is still ∅.
    foo((a1, a2));
}
```

</details>

<a id="group-drop-enum"></a>

## Enum cleanup after partial moves or loss of the discriminant

Drop elaboration may inspect an enum's discriminant after a payload has been moved or after branches have performed different cleanup. Charon has sometimes already reduced the whole enum to bottom, or has a moved-out field that drop-flag refinement tries to project through. These need an account of which parts remain readable during cleanup, not permission to use moved values generally.

<a id="example-32"></a>

### 32. `drop/drop-order-comparisons-let-chains.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/drop/drop-order-comparisons-let-chains.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`drop/drop-order-comparisons-let-chains.rs`](../borrowck-evaluation/cases/drop/drop-order-comparisons-let-chains.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/drop/drop-order-comparisons-let-chains.rs/commands.json) |

Four let-chain functions fail when cleanup matches a `Result` temporary after its payload/branches have been processed. At the failing match, the trace already records the scrutinee (for example `_25`) as bottom. Rustc still needs its tag to choose the remaining cleanup. The immediate loss is discriminant information during cleanup, rather than the ordering assertions that the test ultimately makes.

Diagnostic excerpts:

```text
cannot read an uninitialized discriminant
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// See drop-order-comparisons.rs

//@ edition: 2024
//@ run-pass

// Charon at this function's failing generated cleanup match:
// _12: Result<LogDrop<'454>, LogDrop<'454>>::Ok { _0: ∅, .. }
// _v_14: LogDrop<'454>
// Another Result temporary _25 is weakened to ⊥ after storage_dead(_v_27).
// ERROR: cleanup then matches _25, whose discriminant is no longer readable.
fn t_if_let_chains_then() {
    let e = Events::new();
    _ = if e.ok(1).is_ok()
        && let true = e.ok(9).is_ok()
        && let Ok(_v) = e.ok(8)
        && let Ok(_) = e.ok(7)
        && let Ok(_) = e.ok(6).as_ref()
        && e.ok(2).is_ok()
        && let Ok(_v) = e.ok(5)
        && let Ok(_) = e.ok(4).as_ref() {
            e.mark(3);
        };
    e.assert(9);
}

// Charon at the corresponding cleanup in the guard version:
// _26: Result<LogDrop<'938>, LogDrop<'938>>::Ok { _0: ∅, .. }
// After storage_dead(_v_5): _26: ⊥.
// ERROR: the following cleanup match reads _26's discriminant.
fn t_guard_if_let_chains_then() {
    let e = Events::new();
    _ = match () {
        () if e.ok(1).is_ok()
            && let true = e.ok(9).is_ok()
            && let Ok(_v) = e.ok(8)
            && let Ok(_) = e.ok(7)
            && let Ok(_) = e.ok(6).as_ref()
            && e.ok(2).is_ok()
            && let Ok(_v) = e.ok(5)
            && let Ok(_) = e.ok(4).as_ref() => {
                e.mark(3);
            }
        _ => {}
    };
    e.assert(9);
}

// Charon in this version's cleanup:
// _12: Result<LogDrop<'429>, LogDrop<'429>>::Ok { _0: ∅, .. }
// _v_14: LogDrop<'429>
// After storage_dead(_v_27), the other Result temporary _25 becomes ⊥.
// ERROR: cleanup still matches _25.
fn t_if_let_chains_then_else() {
    let e = Events::new();
    _ = if e.ok(1).is_ok()
        && let true = e.ok(8).is_ok()
        && let Ok(_v) = e.ok(7)
        && let Ok(_) = e.ok(6)
        && let Ok(_) = e.ok(5).as_ref()
        && e.ok(2).is_ok()
        && let Ok(_v) = e.ok(4)
        && let Ok(_) = e.err(3) {} else {
            e.mark(9);
        };
    e.assert(9);
}

// Charon in this version's cleanup:
// _26: Result<LogDrop<'918>, LogDrop<'918>>::Ok { _0: ∅, .. }
// After storage_dead(_v_5): _26: ⊥.
// ERROR: cleanup still reads _26's discriminant.
fn t_guard_if_let_chains_then_else() {
    let e = Events::new();
    _ = match () {
       () if e.ok(1).is_ok()
            && let true = e.ok(8).is_ok()
            && let Ok(_v) = e.ok(7)
            && let Ok(_) = e.ok(6)
            && let Ok(_) = e.ok(5).as_ref()
            && e.ok(2).is_ok()
            && let Ok(_v) = e.ok(4)
            && let Ok(_) = e.err(3) => {}
        _ => {
            e.mark(9);
        }
    };
    e.assert(9);
}

fn main() {
    t_if_let_chains_then();
    t_guard_if_let_chains_then();
    t_if_let_chains_then_else();
    t_guard_if_let_chains_then_else();
}

// # Test scaffolding

use core::cell::RefCell;
use std::collections::HashSet;

/// A buffer to track the order of events.
///
/// First, numbered events are logged into this buffer.
///
/// Then, `assert` is called to verify that the correct number of
/// events were logged, and that they were logged in the expected
/// order.
struct Events(RefCell<Option<Vec<u64>>>);

impl Events {
    const fn new() -> Self {
        Self(RefCell::new(Some(Vec::new())))
    }
    #[track_caller]
    fn assert(&self, max: u64) {
        let buf = &self.0;
        let v1 = buf.borrow().as_ref().unwrap().clone();
        let mut v2 = buf.borrow().as_ref().unwrap().clone();
        *buf.borrow_mut() = None;
        v2.sort();
        let uniq_len = v2.iter().collect::<HashSet<_>>().len();
        // Check that the sequence is sorted.
        assert_eq!(v1, v2);
        // Check that there are no duplicates.
        assert_eq!(v2.len(), uniq_len);
        // Check that the length is the expected one.
        assert_eq!(max, uniq_len as u64);
        // Check that the last marker is the expected one.
        assert_eq!(v2.last().unwrap(), &max);
    }
    /// Return an `Ok` value that logs its drop.
    fn ok(&self, m: u64) -> Result<LogDrop<'_>, LogDrop<'_>> {
        Ok(LogDrop(self, m))
    }
    /// Return an `Err` value that logs its drop.
    fn err(&self, m: u64) -> Result<LogDrop<'_>, LogDrop<'_>> {
        Err(LogDrop(self, m))
    }
    /// Log an event.
    fn mark(&self, m: u64) {
        self.0.borrow_mut().as_mut().unwrap().push(m);
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        if self.0.borrow().is_some() {
            panic!("failed to call `Events::assert()`");
        }
    }
}

/// A type that logs its drop events.
struct LogDrop<'b>(&'b Events, u64);

impl<'b> Drop for LogDrop<'b> {
    fn drop(&mut self) {
        self.0.mark(self.1);
    }
}
```

</details>

<a id="example-36"></a>

### 36. `drop/issue-100276.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/drop/issue-100276.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`drop/issue-100276.rs`](../borrowck-evaluation/cases/drop/issue-100276.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/drop/issue-100276.rs/commands.json) |

The let-chain moves the `Ok` payload and inspects a temporary derived from it. After the branches merge, the trace has `entry_1 = bottom`; the cleanup code then matches `entry_1` to decide which part to drop and is rejected. This is a particularly small representative of losing an enum tag needed by drop elaboration.

Diagnostic excerpts:

```text
cannot read an uninitialized discriminant
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass
//@ compile-flags: -Z lint-mir -Z validate-mir
//@ edition: 2024

fn let_chains(entry: std::io::Result<std::fs::DirEntry>) {
    // Charon uses entry_1 for the argument and entry_2 for the moved Ok payload.
    // After the let-chain branches and cleanup merge:
    // entry_1: ⊥
    // _12: bool (a cleanup flag)
    // ERROR: the next generated match entry_1 attempts to read its discriminant.
    // This is after the source let-chain, not its initial Ok test.
    if let Ok(entry) = entry
        && let Some(s) = entry.file_name().to_str()
        && s.contains("")
    {}
}

fn main() {}
```

</details>

<a id="example-38"></a>

### 38. `drop/issue-90752.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/drop/issue-90752.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`drop/issue-90752.rs`](../borrowck-evaluation/cases/drop/issue-90752.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/drop/issue-90752.rs/commands.json) |

The safe-reference sibling gets through the write of `Some`. It later moves a payload and fails when cleanup reads the enum discriminant. Unlike the raw-pointer version, its observed error is `cannot read an uninitialized discriminant`; the first write is not the reported blocker.

Diagnostic excerpts:

```text
cannot read an uninitialized discriminant
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

use std::cell::RefCell;

struct S<'a>(i32, &'a RefCell<Vec<i32>>);

impl<'a> Drop for S<'a> {
    fn drop(&mut self) {
        self.1.borrow_mut().push(self.0);
    }
}

fn test(drops: &RefCell<Vec<i32>>) {
    let mut foo = None;
    match foo {
        None => (),
        _ => return,
    }

    *(&mut foo) = Some((S(0, drops), S(1, drops))); // Both S(0) and S(1) should be dropped

    // Charon after these match arms, at the following generated cleanup:
    // foo: ⊥
    // _11: bool; _12: bool; _13: bool
    // ERROR: cleanup performs another match foo and cannot read a discriminant from ⊥.
    // The earlier write through &mut foo has already succeeded.
    match foo {
        Some((_x, _)) => {}
        _ => {}
    }
}

fn main() {
    let drops = RefCell::new(Vec::new());
    test(&drops);
    assert_eq!(*drops.borrow(), &[0, 1]);
}
```

</details>

<a id="example-53"></a>

### 53. `match/match-field-reassign.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/match/match-field-reassign.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`match/match-field-reassign.rs`](../borrowck-evaluation/cases/match/match-field-reassign.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/match/match-field-reassign.rs/commands.json) |

The source takes a String out of an `Option` field and replaces that field. The failing operation is a cleanup match on `s.o`, whose discriminant Charon considers uninitialized. The observed limitation is preservation of the tag/partial initialization through move, replacement, and unwind cleanup, not the legality of the replacement itself.

Diagnostic excerpts:

```text
cannot read an uninitialized discriminant
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! Regression test for <https://github.com/rust-lang/rust/issues/19367>.
//!
//! Make sure we don't reuse the same alloca when matching
//! on field of struct or tuple which we reassign in the match body.

//@ run-pass

#![allow(unused_assignments)]

struct S {
    o: Option<String>
}

fn main() {
    let mut a = (0, Some("right".to_string()));
    let b = match a.1 {
        Some(v) => {
            a.1 = Some("wrong".to_string());
            v
        }
        None => String::new()
    };
    println!("{}", b);
    assert_eq!(b, "right");


    let mut s = S{ o: Some("right".to_string()) };
    // Charon, on the generated cleanup path for this match:
    //   s: S { o: ⊥, .. }
    //   v_46: ⊥
    // ERROR when cleanup executes match s.o: cannot read an uninitialized
    // discriminant. This is not the initial source-level match below.
    let b = match s.o {
        Some(v) => {
            s.o = Some("wrong".to_string());
            v
        }
        None => String::new(),
    };
    println!("{}", b);
    assert_eq!(b, "right");
}
```

</details>

<a id="example-54"></a>

### 54. `moves/match-move-same-binding-15571.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/moves/match-move-same-binding-15571.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`moves/match-move-same-binding-15571.rs`](../borrowck-evaluation/cases/moves/match-move-same-binding-15571.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/moves/match-move-same-binding-15571.rs/commands.json) |

Several variants of `Some(x) => foo = Some(x)` fail. The trace reaches a drop-flag branch after moves/joins and tries to project through a moved-out value. This differs slightly from the other enum-cleanup examples, which report an uninitialized tag, but concerns the same interaction between partial enum state and generated cleanup. It is not simply a prohibition on moving a payload and putting it back.

Diagnostic excerpts:

```text
cannot project a moved-out value
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! Regression test for https://github.com/rust-lang/rust/issues/15571

//@ run-pass

// Charon, after foo is consumed by unwrap, on a cleanup path:
//   foo: ∅
//   _21: bool   (generated drop flag)
// ERROR at if copy _21 { match foo { ... } }: cannot project a moved-out
// value. The same failure occurs in match_on_arg and match_on_binding
// with foo: ∅ and drop flags _20 and _22 respectively.
// In the closure's generated FnOnce::call_once:
//   _1: {closure} { _0: ∅, .. }   (the captured foo)
//   _21: bool
// The failing cleanup tests _21 before matching _1._0.
fn match_on_local() {
    let mut foo: Option<Box<_>> = Some(Box::new(5));
    match foo {
        None => {},
        Some(x) => {
            foo = Some(x);
        }
    }
    println!("'{}'", foo.unwrap());
}

fn match_on_arg(mut foo: Option<Box<i32>>) {
    match foo {
        None => {}
        Some(x) => {
            foo = Some(x);
        }
    }
    println!("'{}'", foo.unwrap());
}

fn match_on_binding() {
    match Some(Box::new(7)) {
        mut foo => {
            match foo {
                None => {},
                Some(x) => {
                    foo = Some(x);
                }
            }
            println!("'{}'", foo.unwrap());
        }
    }
}

fn match_on_upvar() {
    let mut foo: Option<Box<_>> = Some(Box::new(8));
    let f = move|| {
        match foo {
            None => {},
            Some(x) => {
                foo = Some(x);
            }
        }
        println!("'{}'", foo.unwrap());
    };
    f();
}

fn main() {
    match_on_local();
    match_on_arg(Some(Box::new(6)));
    match_on_binding();
    match_on_upvar();
}
```

</details>

<a id="example-82"></a>

### 82. `rfcs/rfc-0107-bind-by-move-pattern-guards/bind-by-move-no-guards.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/rfcs/rfc-0107-bind-by-move-pattern-guards/bind-by-move-no-guards.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`rfcs/rfc-0107-bind-by-move-pattern-guards/bind-by-move-no-guards.rs`](../borrowck-evaluation/cases/rfcs/rfc-0107-bind-by-move-pattern-guards/bind-by-move-no-guards.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/rfcs/rfc-0107-bind-by-move-pattern-guards/bind-by-move-no-guards.rs/commands.json) |

The guarded match moves the `Receiver` payload on the successful path and leaves cleanup for the other paths. Later generated cleanup matches the original `Option`, but Charon's state no longer has a readable discriminant. The first observed error is this cleanup match, not the channel operation or the guard's borrow itself.

Diagnostic excerpts:

```text
cannot read an uninitialized discriminant
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// Adaptation of existing ui test (from way back in
// rust-lang/rust#2329), that starts passing with this feature in
// place.

//@ run-pass

use std::sync::mpsc::channel;

fn main() {
    let (tx, rx) = channel();
    let x = Some(rx);
    tx.send(false).unwrap();
    tx.send(false).unwrap();
    // Charon, on a generated cleanup path after this match:
    //   x: shared_loan '70 ⊥
    //   z_13: ⊥; z_14: ⊥; z_18: ⊥
    //   _23: bool; _24: bool; _25: bool   (generated drop flags)
    // ERROR when cleanup executes match x: cannot read an uninitialized
    // discriminant. This is the later drop-elaboration match, not the
    // initial source-level match below.
    match x {
        Some(z) if z.recv().unwrap() => { panic!() },
        Some(z) => { assert!(!z.recv().unwrap()); },
        None => panic!()
    }
}
```

</details>

<a id="group-join"></a>

## Local initialization mismatches at joins and exits

These examples fail on transitions between states: most report `() <: MovedOut`, and one reports the opposite kind of mismatch for the return local on unwind. They do not demonstrate a difficult source-level lifetime conflict. The exact join/pruning defect is not established for every file; the common, directly observed symptom is incompatible initialization states for locals at a control-flow transition.

<a id="example-2"></a>

### 2. `associated-types/assoc-type-in-strategy-pattern-iterator.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/associated-types/assoc-type-in-strategy-pattern-iterator.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`associated-types/assoc-type-in-strategy-pattern-iterator.rs`](../borrowck-evaluation/cases/associated-types/assoc-type-in-strategy-pattern-iterator.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/associated-types/assoc-type-in-strategy-pattern-iterator.rs/commands.json) |

The error is in `Subpaths<S>::next`, around a transition into the match on `opt_path` in its loop. The trace is comparing a unit-typed local with a target state where it is moved out. Nothing in this diagnostic points to the associated type `S::P` being unsupported; investigate loop/local-state convergence first.

Diagnostic excerpts:

```text
() is not a subtype of ∅
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ build-pass

// Regression test for https://github.com/rust-lang/rust/issues/20797

use std::default::Default;
use std::io;
use std::fs;
use std::path::PathBuf;

pub trait PathExtensions {
    fn is_dir(&self) -> bool { false }
}

impl PathExtensions for PathBuf {}

/// A strategy for acquiring more subpaths to walk.
pub trait Strategy {
    type P: PathExtensions;
    /// Gets additional subpaths from a given path.
    fn get_more(&self, item: &Self::P) -> io::Result<Vec<Self::P>>;
    /// Determine whether a path should be walked further.
    /// This is run against each item from `get_more()`.
    fn prune(&self, p: &Self::P) -> bool;
}

/// The basic fully-recursive strategy. Nothing is pruned.
#[derive(Copy, Clone, Default)]
pub struct Recursive;

impl Strategy for Recursive {
    type P = PathBuf;
    fn get_more(&self, p: &PathBuf) -> io::Result<Vec<PathBuf>> {
        Ok(fs::read_dir(p).unwrap().map(|s| s.unwrap().path()).collect())
    }

    fn prune(&self, _: &PathBuf) -> bool { false }
}

/// A directory walker of `P` using strategy `S`.
pub struct Subpaths<S: Strategy> {
    stack: Vec<S::P>,
    strategy: S,
}

impl<S: Strategy> Subpaths<S> {
    /// Creates a directory walker with a root path and strategy.
    pub fn new(p: &S::P, strategy: S) -> io::Result<Subpaths<S>> {
        let stack = strategy.get_more(p)?;
        Ok(Subpaths { stack: stack, strategy: strategy })
    }
}

impl<S: Default + Strategy> Subpaths<S> {
    /// Creates a directory walker with a root path and a default strategy.
    pub fn walk(p: &S::P) -> io::Result<Subpaths<S>> {
        Subpaths::new(p, Default::default())
    }
}

impl<S: Default + Strategy> Default for Subpaths<S> {
    fn default() -> Subpaths<S> {
        Subpaths { stack: Vec::new(), strategy: Default::default() }
    }
}

impl<S: Strategy> Iterator for Subpaths<S> {
    type Item = S::P;
    fn next (&mut self) -> Option<S::P> {
        let mut opt_path = self.stack.pop();
        while opt_path.is_some() && self.strategy.prune(opt_path.as_ref().unwrap()) {
            opt_path = self.stack.pop();
        }
        // Charon at the failing transition out of the loop:
        // self: &'_0 mut (Subpaths<S> | Subpaths<S> {
        //     stack: mut_loan '114 Vec<TraitClause1::P, Global>,
        //     strategy: shared_loan '39 S, .. })
        // opt_path: shared_loan '34 Option<TraitClause1::P>
        // ERROR: the transition compares () <: ∅ for a local.
        // The trace does not name that local; these are the recorded surrounding types,
        // not evidence of a failed comparison of S::P itself.
        match opt_path {
            Some(path) => {
                if path.is_dir() {
                    let result = self.strategy.get_more(&path);
                    match result {
                        Ok(dirs) => { self.stack.extend(dirs); },
                        Err(..) => { }
                    }
                }
                Some(path)
            }
            None => None,
        }
    }
}

fn _foo() {
    let _walker: Subpaths<Recursive> = Subpaths::walk(&PathBuf::from("/home")).unwrap();
}

fn main() {}
```

</details>

<a id="example-10"></a>

### 10. `binding/shadow.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/binding/shadow.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`binding/shadow.rs`](../borrowck-evaluation/cases/binding/shadow.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/binding/shadow.rs/commands.json) |

In `foo`, the `t::some` arm contains a `for` loop even though the constructed scrutinee is `t::none`. Charon still checks that arm, as intended, but its outgoing state hits `() <: MovedOut`. The observed problem is a local-state transition after the loop, not the variable shadowing that the original test is about.

Diagnostic excerpts:

```text
() is not a subtype of ∅
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

#![allow(non_camel_case_types)]
#![allow(dead_code)]
fn foo(c: Vec<isize> ) {
    let a: isize = 5;
    let mut b: Vec<isize> = Vec::new();


    match t::none::<isize> {
        t::some::<isize>(_) => {
            // Charon at the transition leaving this loop/arm:
            // iter: Iter<'135, isize>, before storage_dead(iter)
            // a (LLBC a_2): isize; b: Vec<isize, Global>
            // The scrutinee temporary _4 is weakened to t<isize>.
            // ERROR: a local is compared as () <: ∅; the diagnostic does not name it.
            // This is the trace's state-transition failure, not a type error in b.push(a).
            for _i in &c {
                println!("{}", a);
                let a = 17;
                b.push(a);
            }
        }
        _ => { }
    }
}

enum t<T> { none, some(T), }

pub fn main() { let x = 10; let x = x + 20; assert_eq!(x, 30); foo(Vec::new()); }
```

</details>

<a id="example-17"></a>

### 17. `borrowck/borrow-in-match-with-format-string.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/borrow-in-match-with-format-string.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/borrow-in-match-with-format-string.rs`](../borrowck-evaluation/cases/borrowck/borrow-in-match-with-format-string.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/borrowck/borrow-in-match-with-format-string.rs/commands.json) |

The error is in `GitConnect::git_upload_pack`, after the iterator/formatting loop, not the small earlier `foo` example. The trace has already assigned a return `Result` and then reports `() <: MovedOut` at a state transition near the loop's end. This is another local initialization/join mismatch; the formatting macro is not itself identified as the root cause.

Diagnostic excerpts:

```text
() is not a subtype of ∅
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
// Test for https://github.com/rust-lang/rust/issues/21400 extracted from
// stackoverflow.com/questions/28031155/is-my-borrow-checker-drunk/28031580

fn main() {
    let mut t = Test;
    assert_eq!(t.method1("one"), Ok(1));
    assert_eq!(t.method2("two"), Ok(2));
    assert_eq!(t.test(), Ok(2));
}

struct Test;

impl Test {
    fn method1(&mut self, _arg: &str) -> Result<usize, &str> {
        Ok(1)
    }

    fn method2(self: &mut Test, _arg: &str) -> Result<usize, &str> {
        Ok(2)
    }

    fn test(self: &mut Test) -> Result<usize, &str> {
        let s = format!("abcde");
        // (Originally, this invocation of method2 was saying that `s`
        // does not live long enough.)
        let data = match self.method2(&*s) {
            Ok(r) => r,
            Err(e) => return Err(e)
        };
        Ok(data)
    }
}

// Below is a closer match for the original test that was failing to compile

pub struct GitConnect;

impl GitConnect {
    fn command(self: &mut GitConnect, _s: &str) -> Result<Vec<Vec<u8>>, &str> {
        unimplemented!()
    }

    pub fn git_upload_pack(self: &mut GitConnect) -> Result<String, &str> {
        let c = format!("git-upload-pack");

        let mut out = String::new();
        let data = self.command(&c)?;

        for line in data.iter() {
            out.push_str(&format!("{:?}", line));
        }

        // Charon at the failing exit transition:
        // Return local _0 is checked against Result<String, &'589 str>.
        // The graph records '_0: '589 to relate its error lifetime to the signature.
        // ERROR: a local is then compared as () <: ∅.
        // The trace does not identify that unit local; it is not reporting a mismatch
        // between the String payload and the return type.
        Ok(out)
    }
}
```

</details>

<a id="example-34"></a>

### 34. `drop/drop_order_let_chain.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/drop/drop_order_let_chain.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`drop/drop_order_let_chain.rs`](../borrowck-evaluation/cases/drop/drop_order_let_chain.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/drop/drop_order_let_chain.rs/commands.json) |

The reported failure is in `DropOrderCollector::while_`, the chained `while let` case. A control-flow transition around the loop compares unit with `MovedOut`. This is a loop-state/local initialization problem before the test can establish the intended drop-order behavior; the other let-chain functions are not the reported failures.

Diagnostic excerpts:

```text
() is not a subtype of ∅
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
//@ compile-flags: -Z validate-mir
//@ edition: 2024

use std::cell::RefCell;
use std::convert::TryInto;

#[derive(Default)]
struct DropOrderCollector(RefCell<Vec<u32>>);

struct LoudDrop<'a>(&'a DropOrderCollector, u32);

impl Drop for LoudDrop<'_> {
    fn drop(&mut self) {
        println!("{}", self.1);
        self.0.0.borrow_mut().push(self.1);
    }
}

impl DropOrderCollector {
    fn option_loud_drop(&self, n: u32) -> Option<LoudDrop<'_>> {
        Some(LoudDrop(self, n))
    }

    fn print(&self, n: u32) {
        println!("{}", n);
        self.0.borrow_mut().push(n)
    }

    fn let_chain(&self) {
        // take the "then" branch
        if self.option_loud_drop(1).is_some() // 1
            && self.option_loud_drop(2).is_some() // 2
            && let Some(_d) = self.option_loud_drop(4) { // 4
            self.print(3); // 3
        }

        // take the "else" branch
        if self.option_loud_drop(5).is_some() // 1
            && self.option_loud_drop(6).is_some() // 2
            && let None = self.option_loud_drop(7) { // 4
            unreachable!();
        } else {
            self.print(8); // 3
        }

        // let exprs interspersed
        if self.option_loud_drop(9).is_some() // 1
            && let Some(_d) = self.option_loud_drop(13) // 5
            && self.option_loud_drop(10).is_some() // 2
            && let Some(_e) = self.option_loud_drop(12) { // 4
            self.print(11); // 3
        }

        // let exprs first
        if let Some(_d) = self.option_loud_drop(18) // 5
            && let Some(_e) = self.option_loud_drop(17) // 4
            && self.option_loud_drop(14).is_some() // 1
            && self.option_loud_drop(15).is_some() { // 2
                self.print(16); // 3
            }

        // let exprs last
        if self.option_loud_drop(19).is_some() // 1
            && self.option_loud_drop(20).is_some() // 2
            && let Some(_d) = self.option_loud_drop(23) // 5
            && let Some(_e) = self.option_loud_drop(22) { // 4
                self.print(21); // 3
        }
    }

    // Charon at the failing transition in while_:
    // _d: LoudDrop<'261>
    // v is weakened to Option<LoudDrop<'50>>::Some { _0: ∅, .. }.
    // ERROR before the generated drop of _d: a local is compared as () <: ∅.
    // The trace does not name that unit local; it does show that v's payload was moved out.
    fn while_(&self) {
        let mut v = self.option_loud_drop(4);
        while let Some(_d) = v
            && self.option_loud_drop(1).is_some()
            && self.option_loud_drop(2).is_some() {
            self.print(3);
            v = None;
        }
    }

    fn assert_sorted(self) {
        assert!(
            self.0
                .into_inner()
                .into_iter()
                .enumerate()
                .all(|(idx, item)| idx + 1 == item.try_into().unwrap())
        );
    }
}

fn main() {
    println!("-- let chain --");
    let collector = DropOrderCollector::default();
    collector.let_chain();
    collector.assert_sorted();

    println!("-- while --");
    let collector = DropOrderCollector::default();
    collector.while_();
    collector.assert_sorted();
}
```

</details>

<a id="example-44"></a>

### 44. `for-loop-while/break.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/for-loop-while/break.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`for-loop-while/break.rs`](../borrowck-evaluation/cases/for-loop-while/break.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/for-loop-while/break.rs/commands.json) |

The first reported failure is at `break` in the initial integer-only `while` loop, after a unit temporary is assigned. The transition to the loop exit expects that local to be moved out. This is a particularly useful small starting point for the `() <: MovedOut` family: the failure happens before any iterator borrowing is needed.

Diagnostic excerpts:

```text
() is not a subtype of ∅
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

pub fn main() {
    let mut i = 0;
    // Charon on this loop's break edge:
    // _2 is assigned const (), so _2: () immediately before break.
    // ERROR in the exit-state transition: () <: ∅.
    // The diagnostic does not name the compared local; _2 is the last recorded assignment,
    // not a confirmed identification of which local causes the comparison.
    while i < 20 { i += 1; if i == 10 { break; } }
    assert_eq!(i, 10);
    loop { i += 1; if i == 20 { break; } }
    assert_eq!(i, 20);
    let xs = [1, 2, 3, 4, 5, 6];
    for x in &xs {
        if *x == 3 { break; } assert!(*x <= 3);
    }
    i = 0;
    while i < 10 { i += 1; if i % 2 == 0 { continue; } assert!(i % 2 != 0); }
    i = 0;
    loop {
        i += 1; if i % 2 == 0 { continue; } assert!(i % 2 != 0);
        if i >= 10 { break; }
    }
    let ys = vec![1, 2, 3, 4, 5, 6];
    for x in &ys {
        if *x % 2 == 0 { continue; }
        assert!(*x % 2 != 0);
    }
}
```

</details>

<a id="example-46"></a>

### 46. `for-loop-while/foreach-external-iterators-hashmap-break-restart.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/for-loop-while/foreach-external-iterators-hashmap-break-restart.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`for-loop-while/foreach-external-iterators-hashmap-break-restart.rs`](../borrowck-evaluation/cases/for-loop-while/foreach-external-iterators-hashmap-break-restart.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/for-loop-while/foreach-external-iterators-hashmap-break-restart.rs/commands.json) |

The test breaks out of one `iter.by_ref()` loop and resumes iteration later. Charon reports `() <: MovedOut` in `main`, at a local-state transition. The observed obstacle is the loop/break initialization-state machinery; it does not yet establish that resuming the HashMap iterator is beyond the borrow model's precision.

Diagnostic excerpts:

```text
() is not a subtype of ∅
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

use std::collections::HashMap;

// This is a fancy one: it uses an external iterator established
// outside the loop, breaks, then _picks back up_ and continues
// iterating with it.

pub fn main() {
    let mut h = HashMap::new();
    let kvs = [(1, 10), (2, 20), (3, 30)];
    for &(k,v) in &kvs {
        h.insert(k,v);
    }
    let mut x = 0;
    let mut y = 0;

    let mut i = h.iter();

    // Charon on the generated None/exit branch of this loop:
    // i: mut_loan '242 std::collections::hash::map::Iter<'655, i32, i32>
    // The next() result _30: Option<(&'378 i32, &'378 i32)>::None { .. }
    // The unit temporary _25 is assigned (), then the transition fails with () <: ∅.
    // The diagnostic does not identify the local being compared; these are the nearby
    // recorded states, not a claim that the iterator's element type is mismatched.
    for (&k,&v) in i.by_ref() {
        x += k;
        y += v;
        break;
    }

    for (&k,&v) in i {
        x += k;
        y += v;
    }

    assert_eq!(x, 6);
    assert_eq!(y, 60);
}
```

</details>

<a id="example-50"></a>

### 50. `liveness/var-defined-after-early-return.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/liveness/var-defined-after-early-return.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`liveness/var-defined-after-early-return.rs`](../borrowck-evaluation/cases/liveness/var-defined-after-early-return.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/liveness/var-defined-after-early-return.rs/commands.json) |

The source returns early on `if true`, but Charon also checks the later iterator path. The error appears at `unwind_continue`: a return/state slot is `MovedOut` where the target requires `Result<u8, io::Error>`. This needs investigation of panic/return-state handling and joins; treating the filename as evidence of an ordinary uninitialized-source-local bug would be misleading.

Diagnostic excerpts:

```text
∅ is not a subtype of Result<u8, core::io::error::Error>[{built_in impl Sized for u8}, {built_in impl Sized for core::io::error::Error}]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! Regression test for <https://github.com/rust-lang/rust/issues/24533>.
//@ run-pass

#![allow(unused_must_use)]
use std::slice::Iter;
use std::io::{Error, ErrorKind, Result};
use std::vec::*;

fn foo(it: &mut Iter<u8>) -> Result<u8> {
    Ok(*it.next().unwrap())
}

fn bar() -> Result<u8> {
    let data: Vec<u8> = Vec::new();

    if true {
        return Err(Error::new(ErrorKind::NotFound, "msg"));
    }

    let mut it = data.iter();
    // Charon, on the generated unwind path from this call:
    //   return slot _0: ∅
    //   it: (mut_loan '266 Iter<'278, u8>)?
    //   _11: (&'266 mut (Iter<'278, u8> | mut_loan '268 ⊥))?
    // ERROR at unwind_continue: ∅ is not a subtype of Result<u8, Error>.
    // This is a cleanup/return-slot check, not an error reading data or it.
    foo(&mut it)
}

fn main() {
    bar();
}
```

</details>

<a id="example-72"></a>

### 72. `or-patterns/if-let-while-let.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/or-patterns/if-let-while-let.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`or-patterns/if-let-while-let.rs`](../borrowck-evaluation/cases/or-patterns/if-let-while-let.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/or-patterns/if-let-while-let.rs/commands.json) |

The failing path is in `main` around the loop with an or-pattern and mutable bindings. A state transition into cleanup, near dropping `w`, tries to compare unit with `MovedOut`. This is the same local initialization-state symptom as the simpler `break.rs` test, not an active-variant error or an unsupported-or-pattern diagnostic.

Diagnostic excerpts:

```text
() is not a subtype of ∅
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// Check that or patterns are lowered correctly in `if let` and `while let` expressions.
//@ run-pass

fn main() {
    let mut opt = Some(3);
    let mut w = Vec::new();
    // Charon, at a failed state comparison on this loop's cleanup path:
    //   opt: mut_loan '173 Option<i32>
    //   w: mut_loan '174 Vec<i32>
    // ERROR: () is not a subtype of ∅, immediately before the printed
    // drop of w. The diagnostic does not identify which local supplies
    // the () and ∅; these are the recorded opt/w types, not a guess
    // that either one is the local in that comparison.
    while let Some(ref mut val @ (3 | 4 | 6)) = opt {
        w.push(*val);
        *val += 1;
    }
    assert_eq!(w, [3, 4]);
    if let &(None | Some(6 | 7)) = &opt {
        unreachable!();
    }
    if let Some(x @ (4 | 5 | 6)) = opt {
        assert_eq!(x, 5);
    } else {
        unreachable!();
    }
}
```

</details>

<a id="group-drop-reborrow"></a>

## Dropping an owner still containing an escaping mutable reborrow

The owner contains a mutable reference from which a longer-lived reference has been reborrowed. Dropping the owner need not access the reborrowed referent, but Charon's whole-value drop check tries to end its loan, sometimes requiring a signature lifetime to end. Several files named after assignment or cursor iteration actually fail here.

<a id="example-20"></a>

### 20. `borrowck/issue-62007-assign-box.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/issue-62007-assign-box.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/issue-62007-assign-box.rs`](../borrowck-evaluation/cases/borrowck/issue-62007-assign-box.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/borrowck/issue-62007-assign-box.rs/commands.json) |

The list traversal itself gets far enough to collect references to node fields. The failure is dropping `list: Box<&mut List<T>>`: preparing/checking that drop tries to end the signature lifetime of the references being returned. Dropping a box containing a reference need not invalidate the reference's referent. This is the same blocker as the boxed variants of `assignment-kills-loans`, not proof that reassignment through `*list` is unsupported.

Diagnostic excerpts:

```text
cannot end lifetime '_0 which comes from the function signature
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

// Issue #62007: assigning over a deref projection of a box (in this
// case, `*list = n;`) should be able to kill all borrows of `*list`,
// so that `*list` can be borrowed on the next iteration through the
// loop.

#![allow(dead_code)]

struct List<T> {
    value: T,
    next: Option<Box<List<T>>>,
}

fn to_refs<T>(mut list: Box<&mut List<T>>) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.value);
        if let Some(n) = list.next.as_mut() {
            *list = n;
        } else {
            // Charon, earlier after borrowing list.value:
            // list: Box<&'_0 mut List<T>, Global> {
            //     0: &'212 mut (List<T> | List<T> { value: mut_loan '103 T, .. }), .. }
            // At return, the constructed _0: Vec<&'227 mut T, Global>.
            // The following drop of list instantiates Box<&'182 mut List<T>, Global>.
            // ERROR: that drop tries to end the signature lifetime '_0; constructing _0 succeeded.
            return result;
        }
    }
}

fn main() {}
```

</details>

<a id="example-21"></a>

### 21. `borrowck/self-field-consume-with-drop-type.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/self-field-consume-with-drop-type.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/self-field-consume-with-drop-type.rs`](../borrowck-evaluation/cases/borrowck/self-field-consume-with-drop-type.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/borrowck/self-field-consume-with-drop-type.rs/commands.json) |

Despite the source spelling `self.field`, MIR returns a reborrow of that mutable reference. The trace leaves a mutable loan inside `self.field`, then rejects the whole-`MyStruct` drop because ending that loan would end `'a`. Only the unrelated `WithDrop` field needs destructive cleanup. This is about the drop interface accepting a retained reborrow, not a moved-out payload.

Diagnostic excerpts:

```text
cannot end lifetime 'a which comes from the function signature
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! Regression test for https://github.com/rust-lang/rust/issues/47703
//@ check-pass

struct MyStruct<'a> {
    field: &'a mut (),
    field2: WithDrop
}

struct WithDrop;

impl Drop for WithDrop {
    fn drop(&mut self) {}
}

impl<'a> MyStruct<'a> {
    // Charon inside consume, after reborrowing self.field:
    // self: MyStruct<'a> { field: &'a mut (() | mut_loan '7 ()), .. }
    // The intermediate _2: &'7 mut (() | mut_loan '8 ())
    // The return _0: &'8 mut ()
    // The trace records 'a: '8, '7: '8, and 'a: '7.
    // ERROR at the following drop of self: it tries to end signature lifetime 'a.
    // The failing operation is not the return-reference construction.
    fn consume(self) -> &'a mut () { self.field }
}

fn main() {}
```

</details>

<a id="example-22"></a>

### 22. `borrowck/tuple-field-move-with-drop-borrow.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/tuple-field-move-with-drop-borrow.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/tuple-field-move-with-drop-borrow.rs`](../borrowck-evaluation/cases/borrowck/tuple-field-move-with-drop-borrow.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/borrowck/tuple-field-move-with-drop-borrow.rs/commands.json) |

The tuple version of the previous example: returning `x.0` creates a reborrow, while `x.1` has a destructor. Charon's tuple drop check requires ending the escaping loan in `x.0`, which would end the signature lifetime. The trace fails at the tuple drop, after constructing the return reference.

Diagnostic excerpts:

```text
cannot end lifetime '_0 which comes from the function signature
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! Regression test for https://github.com/rust-lang/rust/issues/47703
//@ check-pass

struct WithDrop;

impl Drop for WithDrop {
    fn drop(&mut self) {}
}

// Charon inside consume:
// x: (&'_0 mut (() | mut_loan '16 ()), WithDrop)
// Intermediate _2: &'16 mut (() | mut_loan '17 ())
// Return _0: &'17 mut ()
// The tuple-drop call instantiates its first field as &'30 mut ().
// ERROR at that drop: cannot end the signature lifetime '_0.
fn consume(x: (&mut (), WithDrop)) -> &mut () { x.0 }

fn main() {}
```

</details>

<a id="example-56"></a>

### 56. `nll/issue-45696-long-live-borrows-in-boxes.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/issue-45696-long-live-borrows-in-boxes.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/issue-45696-long-live-borrows-in-boxes.rs`](../borrowck-evaluation/cases/nll/issue-45696-long-live-borrows-in-boxes.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/issue-45696-long-live-borrows-in-boxes.rs/commands.json) |

The failing `return_borrow_from_dropped_box_*` and related functions return references obtained through a Box or nested tuple/Box. At owner cleanup, Charon tries to end a signature lifetime. The trace places the error at the drop call, after forming the returned borrow. This is a large collection of variants of the same overly strong owner-drop requirement; the filename alone would suggest a more general lifetime-flow failure.

Diagnostic excerpts:

```text
cannot end lifetime '_0 which comes from the function signature
cannot end lifetime 'a which comes from the function signature
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// rust-lang/rust#45696: This test is checking that we can return
// mutable borrows owned by boxes even when the boxes are dropped.

//@ run-pass

// This function shows quite directly what is going on: We have a
// reborrow of contents within the box.
// Charon, after constructing the returned reborrow:
//   x: Box<&'_0 mut u32> { 0: &'_0 mut (u32 | mut_loan '23 u32), .. }
//   return slot _0: &'25 mut u32
// ERROR in the implicit drop of x, instantiated for Box<&'35 mut u32>:
// cannot end signature lifetime '_0. The failure precedes return.
fn return_borrow_from_dropped_box_1(x: Box<&mut u32>) -> &mut u32 { &mut **x }

// This function is the way you'll probably see this in practice (the
// reborrow is now implicit).
// Charon records the analogous implicit reborrow:
//   x: Box<&'_0 mut u32> { 0: &'_0 mut (u32 | mut_loan '22 u32), .. }
//   return slot _0: &'23 mut u32
// ERROR dropping x as Box<&'33 mut u32>: cannot end signature '_0.
fn return_borrow_from_dropped_box_2(x: Box<&mut u32>) -> &mut u32 { *x }

// For the remaining tests we just add some fields or other
// indirection to ensure that the compiler isn't just special-casing
// the above `Box<&mut T>` as the only type that would work.

// Here we add a tuple of indirection between the box and the
// reference.
type BoxedTup<'a, 'b> = Box<(&'a mut u32, &'b mut u32)>;

fn return_borrow_of_field_from_dropped_box_1<'a>(x: BoxedTup<'a, '_>) -> &'a mut u32 {
    // Charon after the reborrow:
    //   x: Box<(&'a mut u32, &'_1 mut u32)> {
    //        0: (&'a mut (u32 | mut_loan '116 u32), &'_1 mut u32), .. }
    //   return slot _0: &'118 mut u32
    // ERROR in the implicit Box drop: cannot end signature lifetime 'a.
    &mut *x.0
}

fn return_borrow_of_field_from_dropped_box_2<'a>(x: BoxedTup<'a, '_>) -> &'a mut u32 {
    // Charon after the implicit reborrow:
    //   x: Box<(&'a mut u32, &'_1 mut u32)> {
    //        0: (&'a mut (u32 | mut_loan '115 u32), &'_1 mut u32), .. }
    //   return slot _0: &'116 mut u32
    // ERROR in the implicit Box drop: cannot end signature lifetime 'a.
    x.0
}

fn return_borrow_from_dropped_tupled_box_1<'a>(x: (BoxedTup<'a, '_>, &mut u32)) -> &'a mut u32 {
    // Charon after the reborrow:
    //   x: (Box<(&'a mut u32, &'_1 mut u32)> {
    //         0: (&'a mut (u32 | mut_loan '379 u32), &'_1 mut u32), .. },
    //       &'_2 mut u32)
    //   return slot _0: &'381 mut u32
    // ERROR in the implicit tuple drop: cannot end signature lifetime 'a.
    &mut *(x.0).0
}

fn return_borrow_from_dropped_tupled_box_2<'a>(x: (BoxedTup<'a, '_>, &mut u32)) -> &'a mut u32 {
    // Charon records the same tuple/Box shape as above, with
    //   x.0.0.0: &'a mut (u32 | mut_loan '378 u32)
    //   return slot _0: &'379 mut u32
    // Here the middle .0 denotes the Box's built-in field.
    // ERROR in the implicit tuple drop: cannot end signature lifetime 'a.
    (x.0).0
}

fn basic_tests() {
    let mut x = 2;
    let mut y = 3;
    let mut z = 4;
    *return_borrow_from_dropped_box_1(Box::new(&mut x)) += 10;
    assert_eq!((x, y, z), (12, 3, 4));
    *return_borrow_from_dropped_box_2(Box::new(&mut x)) += 10;
    assert_eq!((x, y, z), (22, 3, 4));
    *return_borrow_of_field_from_dropped_box_1(Box::new((&mut x, &mut y))) += 10;
    assert_eq!((x, y, z), (32, 3, 4));
    *return_borrow_of_field_from_dropped_box_2(Box::new((&mut x, &mut y))) += 10;
    assert_eq!((x, y, z), (42, 3, 4));
    *return_borrow_from_dropped_tupled_box_1((Box::new((&mut x, &mut y)), &mut z)) += 10;
    assert_eq!((x, y, z), (52, 3, 4));
    *return_borrow_from_dropped_tupled_box_2((Box::new((&mut x, &mut y)), &mut z)) += 10;
    assert_eq!((x, y, z), (62, 3, 4));
}

// These scribbling tests have been transcribed from
// issue-45696-scribble-on-boxed-borrow.rs
//
// In the context of that file, these tests are meant to show cases
// that should be *accepted* by the compiler, so here we are actually
// checking that the code we get when they are compiled matches our
// expectations.

struct Scribble<'a>(&'a mut u32);

impl<'a> Drop for Scribble<'a> { fn drop(&mut self) { *self.0 = 42; } }

// this is okay, in both AST-borrowck and NLL: The `Scribble` here *has*
// to strictly outlive `'a`
fn borrowed_scribble<'a>(s: &'a mut Scribble) -> &'a mut u32 {
    &mut *s.0
}

// this, by analogy to previous case, is also okay.
fn boxed_borrowed_scribble<'a>(s: Box<&'a mut Scribble>) -> &'a mut u32 {
    // Charon after the reborrow:
    //   s: Box<&'a mut Scribble<'_1>> {
    //        0: &'a mut (Scribble<'_1> |
    //             Scribble<'_1> { _0: &'_1 mut (u32 | mut_loan '51 u32), .. }), .. }
    //   return slot _0: &'53 mut u32
    // ERROR dropping s as Box<&'75 mut Scribble<'76>>: cannot end 'a.
    &mut *(*s).0
}

// this, by analogy to previous case, is also okay.
fn boxed_boxed_borrowed_scribble<'a>(s: Box<Box<&'a mut Scribble>>) -> &'a mut u32 {
    // Charon records the analogous state inside two Box fields:
    //   inner reference: &'a mut (Scribble<'_1> |
    //                     Scribble<'_1> { _0: &'_1 mut (u32 | mut_loan '186 u32), .. })
    //   return slot _0: &'188 mut u32
    // ERROR dropping s as Box<Box<&'270 mut Scribble<'271>>>: cannot end 'a.
    &mut *(**s).0
}

fn scribbling_tests() {
    let mut x = 1;
    {
        let mut long_lived = Scribble(&mut x);
        *borrowed_scribble(&mut long_lived) += 10;
        assert_eq!(*long_lived.0, 11);
        // (Scribble dtor runs here, after `&mut`-borrow above ends)
    }
    assert_eq!(x, 42);
    x = 1;
    {
        let mut long_lived = Scribble(&mut x);
        *boxed_borrowed_scribble(Box::new(&mut long_lived)) += 10;
        assert_eq!(*long_lived.0, 11);
        // (Scribble dtor runs here, after `&mut`-borrow above ends)
    }
    assert_eq!(x, 42);
    x = 1;
    {
        let mut long_lived = Scribble(&mut x);
        *boxed_boxed_borrowed_scribble(Box::new(Box::new(&mut long_lived))) += 10;
        assert_eq!(*long_lived.0, 11);
        // (Scribble dtor runs here, after `&mut`-borrow above ends)
    }
    assert_eq!(x, 42);
}

fn main() {
    basic_tests();
    scribbling_tests();
}
```

</details>

<a id="example-60"></a>

### 60. `nll/polonius/assignment-kills-loans.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/assignment-kills-loans.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/polonius/assignment-kills-loans.rs.polonius`](../borrowck-evaluation/cases/nll/polonius/assignment-kills-loans.rs.polonius/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/polonius/assignment-kills-loans.rs.polonius/commands.json) |
| [`nll/polonius/assignment-kills-loans.rs.polonius_next`](../borrowck-evaluation/cases/nll/polonius/assignment-kills-loans.rs.polonius_next/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/polonius/assignment-kills-loans.rs.polonius_next/commands.json) |

The errors are in the boxed/deref-projection variants: `assignment_to_deref_projection`, `assignment_to_deref_field_projection`, and `assignment_through_projection_chain`. At cleanup, the Box or containing tuple still holds a reference with escaping reborrows; the drop tries to end the signature lifetime. The unboxed assignment variants are not the reported failures. Both named revisions are accepted by all three comparison modes.

Diagnostic excerpts:

```text
cannot end lifetime '_0 which comes from the function signature
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
#![allow(dead_code)]

// This tests the various kinds of assignments there are. Polonius used to generate `killed`
// facts only on simple assignments, but not projections, incorrectly causing errors to be emitted
// for code accepted by NLL. They are all variations from example code in the NLL RFC.

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: polonius_next polonius
//@ check-pass
//@ [polonius_next] compile-flags: -Z polonius=next
//@ [polonius] compile-flags: -Z polonius

struct List<T> {
    value: T,
    next: Option<Box<List<T>>>,
}

// Assignment to a local: the `list` assignment should clear the existing
// borrows of `list.value` and `list.next`
fn assignment_to_local<T>(mut list: &mut List<T>) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.value);
        if let Some(n) = list.next.as_mut() {
            list = n;
        } else {
            return result;
        }
    }
}

// Assignment to a deref projection: the `*list` assignment should clear the existing
// borrows of `list.value` and `list.next`
// Charon (polonius revision), on the return-result path:
//   list: Box<&'_0 mut List<T>> {
//     0: &'212 mut (List<T> | List<T> {
//       value: mut_loan '103 T,
//       next: mut_loan '155 Option<Box<List<T>>>, .. }), .. }
//   return slot _0: Vec<&'227 mut T>
// ERROR in the implicit drop of list, instantiated for
// Box<&'182 mut List<T>>: cannot end signature lifetime '_0.
// The failure is after constructing the return value.
fn assignment_to_deref_projection<T>(mut list: Box<&mut List<T>>) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.value);
        if let Some(n) = list.next.as_mut() {
            *list = n;
        } else {
            return result;
        }
    }
}

// Assignment to a field projection: the `list.0` assignment should clear the existing
// borrows of `list.0.value` and `list.0.next`
fn assignment_to_field_projection<T>(mut list: (&mut List<T>,)) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.0.value);
        if let Some(n) = list.0.next.as_mut() {
            list.0 = n;
        } else {
            return result;
        }
    }
}

// Assignment to a deref field projection: the `*list.0` assignment should clear the existing
// borrows of `list.0.value` and `list.0.next`
// Charon fails at the corresponding implicit tuple drop, instantiated
// for (Box<&'207 mut List<T>>,). It records '235: '207 before the
// ERROR: cannot end signature lifetime '_0.
fn assignment_to_deref_field_projection<T>(mut list: (Box<&mut List<T>>,)) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.0.value);
        if let Some(n) = list.0.next.as_mut() {
            *list.0 = n;
        } else {
            return result;
        }
    }
}

// Similar to `assignment_to_deref_field_projection` but through a longer projection chain
// Charon fails at the corresponding nested-tuple drop, whose Box is
// instantiated as Box<&'279 mut List<T>>. It records '307: '279 before
// the ERROR: cannot end signature lifetime '_0.
// The local-only and non-Box tuple versions above do not have this error.
fn assignment_through_projection_chain<T>(
    mut list: (((((Box<&mut List<T>>,),),),),),
) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut ((((list.0).0).0).0).0.value);
        if let Some(n) = ((((list.0).0).0).0).0.next.as_mut() {
            *((((list.0).0).0).0).0 = n;
        } else {
            return result;
        }
    }
}

fn main() {
}
```

</details>

<a id="group-drop-liveness"></a>

## Drop checks retain fields that the destructor cannot use

The examples rely on `#[may_dangle]`, `ManuallyDrop`, or an empty array. Charon's lifetime-ending/type-subtyping machinery still requires the affected field type at the drop call. Supporting this precisely is not the same as ignoring all lifetime constraints on drops: owned fields with an actual destructor still matter.

<a id="example-35"></a>

### 35. `drop/dropck-eyepatch-manuallydrop.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/drop/dropck-eyepatch-manuallydrop.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`drop/dropck-eyepatch-manuallydrop.rs`](../borrowck-evaluation/cases/drop/dropck-eyepatch-manuallydrop.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/drop/dropck-eyepatch-manuallydrop.rs/commands.json) |

The type `S<T>` uses `#[may_dangle]` and stores its value in `ManuallyDrop<T>`. Once the referenced object dies, Charon bottoms the affected field, but the later `S` drop requires a `ManuallyDrop<NonTrivialDrop<...>>`. The field is not automatically dropped and the destructor is not allowed to observe the dangling parameter. The whole-value input check is stricter than that contract.

Diagnostic excerpts:

```text
⊥ is not a subtype of ManuallyDrop<NonTrivialDrop<'103>>[{built_in impl Sized for NonTrivialDrop<'103>}::ImpliedClause0]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass
//! This test checks that dropck knows that ManuallyDrop does not drop its field.
#![feature(dropck_eyepatch)]

use std::mem::ManuallyDrop;

struct S<T>(ManuallyDrop<T>);

unsafe impl<#[may_dangle] T> Drop for S<T> {
    fn drop(&mut self) {}
}

struct NonTrivialDrop<'a>(&'a str);
impl<'a> Drop for NonTrivialDrop<'a> {
    fn drop(&mut self) {}
}

fn main() {
    let s = String::from("string");
    let _t = S(ManuallyDrop::new(NonTrivialDrop(&s)));
    // Charon after constructing _t:
    // _t: S<NonTrivialDrop<'64>> { _0: ManuallyDrop<NonTrivialDrop<'3>>, .. }
    // Ending the borrow for this move of s changes it to:
    // _t: S<⊥> { _0: ⊥, .. }
    // ERROR at _t's implicit drop: its field must be ManuallyDrop<NonTrivialDrop<'103>>,
    // but the recorded field is ⊥.
    drop(s);
}
```

</details>

<a id="example-39"></a>

### 39. `dropck/dropck-empty-array.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/dropck/dropck-empty-array.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`dropck/dropck-empty-array.rs`](../borrowck-evaluation/cases/dropck/dropck-empty-array.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/dropck/dropck-empty-array.rs/commands.json) |

Only `array_zero_in_tuple` is reported. The tuple contains `[Struct<'a>; 0]` and a String; dropping the tuple must drop the String but there are no `Struct` elements. Charon nevertheless compares an invalidated element type against `Struct<'a>` during tuple drop. This calls for length-zero precision in the drop/type handling, not extending the referent's lifetime.

Diagnostic excerpts:

```text
⊥ is not a subtype of Struct<'307>
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

#![allow(dead_code, unused_variables, unused_assignments)]

struct Struct<'s>(&'s str);

impl<'s> Drop for Struct<'s> {
    fn drop(&mut self) {}
}

fn to_array_zero<T>(_: T) -> [T; 0] {
    []
}

pub fn array_zero_in_tuple() {
    let mut x = ([], String::new());
    {
        let s = String::from("temporary");
        let p = Struct(&s);
        // Charon after this assignment:
        // x: ([Struct<'226>; 0usize], String)
        // Ending the borrow during cleanup of s changes x to ([⊥; 0usize], String).
        // ERROR at the later tuple drop: ⊥ <: Struct<'307>, despite the array length being zero.
        x.0 = to_array_zero(p);
    }
}

fn main() {}
```

</details>

<a id="example-40"></a>

### 40. `dropck/issue-24805-dropck-itemless.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/dropck/issue-24805-dropck-itemless.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`dropck/issue-24805-dropck-itemless.rs`](../borrowck-evaluation/cases/dropck/issue-24805-dropck-itemless.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/dropck/issue-24805-dropck-itemless.rs/commands.json) |

The four marker-bound variants use `#[may_dangle] T` and a destructor that does not read the parameter. Dropping the earlier referent leaves the later wrapper invalid according to Charon's type model. Its drop either rejects bottom or tries to end a lifetime frozen for the current operation. Marker bounds like `Sized` and `Send` do not themselves justify needing the reference at that drop; the drop contract/field liveness is the relevant distinction.

Diagnostic excerpts:

```text
⊥ is not a subtype of D_Send<&'53 D_Send<i32>[{built_in impl Sized for i32}, {built_in impl Send for i32}]>[{built_in impl Sized for &'53 D_Send<i32>[{built_in impl Sized for i32}, {built_in impl Send for i32}]}, {impl Send for &'_0 T}<'62, D_Se… [type shortened]
cannot end lifetime '38 required by the current operation
cannot end lifetime '56 required by the current operation
⊥ is not a subtype of D_UserDefined<&'53 D_UserDefined<i32>[{built_in impl Sized for i32}, impl_UserDefined_for_i32]>[{built_in impl Sized for &'53 D_UserDefined<i32>[{built_in impl Sized for i32}, impl_UserDefined_for_i32]}, {impl UserDefined f… [type shortened]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

// Check that item-less traits do not cause dropck to inject extra
// region constraints.

#![allow(non_camel_case_types)]

#![feature(dropck_eyepatch)]

trait UserDefined { }

impl UserDefined for i32 { }
impl<'a, T> UserDefined for &'a T { }

// e.g., `impl_drop!(Send, D_Send)` expands to:
//   ```rust
//   struct D_Send<T:Send>(T);
//   impl<T:Send> Drop for D_Send<T> { fn drop(&mut self) { } }
//   ```
macro_rules! impl_drop {
    ($Bound:ident, $Id:ident) => {
        struct $Id<T: $Bound>(#[allow(dead_code)] T);
        unsafe impl <#[may_dangle] T: $Bound> Drop for $Id<T> {
            fn drop(&mut self) { }
        }
    }
}

impl_drop!{Send,         D_Send}
impl_drop!{Sized,        D_Sized}

// See note below regarding Issue 24895
// impl_drop!{Copy,         D_Copy}

impl_drop!{Sync,         D_Sync}
impl_drop!{UserDefined,  D_UserDefined}

macro_rules! body {
    ($id:ident) => { {
        // `_d` and `d1` are assigned the *same* lifetime by region inference ...
        let (_d, d1);

        d1 = $id(1);
        // ... we store a reference to `d1` within `_d` ...
        _d = $id(&d1);

        // Charon's generated cleanup after d1's drop, by macro expansion:
        // D_Send: _d: ⊥; required drop type: D_Send<&'53 D_Send<i32>>.
        // D_UserDefined: _d: ⊥; required: D_UserDefined<&'53 D_UserDefined<i32>>.
        // D_Sized: _d: D_Sized<⊥> { _0: ⊥, .. }; its drop instantiates &'38 D_Sized<i32>.
        // D_Sync: _d: D_Sync<⊥> { _0: ⊥, .. }; its drop instantiates &'56 D_Sync<i32>.
        // ERROR: the first two reject ⊥; the other two try to end '38/'56,
        // which are required by the current drop operation.
        // ... a *conservative* dropck will thus complain, because it
        // thinks Drop of _d could access the already dropped `d1`.
    } }
}

fn f_send() { body!(D_Send) }
fn f_sized() { body!(D_Sized) }
fn f_sync() { body!(D_Sync) }

// Issue 24895: Copy: Clone implies `impl<T:Copy> Drop for ...` can
// access a user-defined clone() method, which causes this test case
// to fail.
//
// If 24895 is resolved by removing the `Copy: Clone` relationship,
// then this definition and the call below should be uncommented. If
// it is resolved by deciding to keep the `Copy: Clone` relationship,
// then this comment and the associated bits of code can all be
// removed.

// fn f_copy() { body!(D_Copy) }

fn f_userdefined() { body!(D_UserDefined) }

fn main() {
    f_send();
    f_sized();
    // See note above regarding Issue 24895.
    // f_copy();
    f_sync();
    f_userdefined();
}
```

</details>

<a id="example-41"></a>

### 41. `dropck/issue-28498-ugeh-with-lifetime-param.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/dropck/issue-28498-ugeh-with-lifetime-param.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`dropck/issue-28498-ugeh-with-lifetime-param.rs`](../borrowck-evaluation/cases/dropck/issue-28498-ugeh-with-lifetime-param.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/dropck/issue-28498-ugeh-with-lifetime-param.rs/commands.json) |

The custom destructor promises not to inspect the `#[may_dangle] 'a` field and only uses other data. After the referenced `ScribbleOnDrop` has been dropped, Charon records `foo1` as bottom and rejects its subsequent drop as not having type `Foo<'a>`. It is the dangling-but-unobserved field that needs more precise treatment.

Diagnostic excerpts:

```text
⊥ is not a subtype of Foo<'247>
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

// Demonstrate the use of the unguarded escape hatch with a lifetime param
// to assert that destructor will not access any dead data.
//
// Compare with ui/span/issue28498-reject-lifetime-param.rs

#![feature(dropck_eyepatch)]

#[derive(Debug)]
struct ScribbleOnDrop(String);

impl Drop for ScribbleOnDrop {
    fn drop(&mut self) {
        self.0 = format!("DROPPED");
    }
}

struct Foo<'a>(u32, &'a ScribbleOnDrop);

unsafe impl<#[may_dangle] 'a> Drop for Foo<'a> {
    fn drop(&mut self) {
        // Use of `may_dangle` is sound, because destructor never accesses `self.1`.
        println!("Dropping Foo({}, _)", self.0);
    }
}

fn main() {
    let (last_dropped, foo0);
    let (foo1, first_dropped);

    last_dropped = ScribbleOnDrop(format!("last"));
    first_dropped = ScribbleOnDrop(format!("first"));
    foo0 = Foo(0, &last_dropped);
    // Charon after constructing foo1:
    // foo1: Foo<'132> { _1: &'131 ScribbleOnDrop { .. }, .. }
    // After first_dropped's cleanup, foo1 becomes ⊥.
    // ERROR at foo1's implicit drop: ⊥ <: Foo<'247>.
    // This occurs after the println below, not during construction or formatting.
    foo1 = Foo(1, &first_dropped);

    println!("foo0.1: {:?} foo1.1: {:?}", foo0.1, foo1.1);
}
```

</details>

<a id="example-42"></a>

### 42. `dropck/issue-28498-ugeh-with-trait-bound.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/dropck/issue-28498-ugeh-with-trait-bound.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`dropck/issue-28498-ugeh-with-trait-bound.rs`](../borrowck-evaluation/cases/dropck/issue-28498-ugeh-with-trait-bound.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/dropck/issue-28498-ugeh-with-trait-bound.rs/commands.json) |

This is the generic `#[may_dangle] T: Debug` version. The destructor still does not use the dangling parameter, but Charon rejects the bottomed `Foo<&ScribbleOnDrop>` at drop. The `Debug` proof complicates the printed type without changing the observed drop-liveness issue.

Diagnostic excerpts:

```text
⊥ is not a subtype of Foo<&'353 ScribbleOnDrop>[{built_in impl Sized for &'353 ScribbleOnDrop}, {impl Debug for &'_0 T}<'362, ScribbleOnDrop>[impl_Debug_for_ScribbleOnDrop]]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

// Demonstrate the use of the unguarded escape hatch with a trait bound
// to assert that destructor will not access any dead data.
//
// Compare with ui/span/issue28498-reject-trait-bound.rs

#![feature(dropck_eyepatch)]

use std::fmt;

#[derive(Debug)]
struct ScribbleOnDrop(String);

impl Drop for ScribbleOnDrop {
    fn drop(&mut self) {
        self.0 = format!("DROPPED");
    }
}

struct Foo<T: fmt::Debug>(u32, T);

unsafe impl<#[may_dangle] T: fmt::Debug> Drop for Foo<T> {
    fn drop(&mut self) {
        // Use of `may_dangle` is sound, because destructor never accesses
        // the `Debug::fmt` method of `T`, despite having it available.
        println!("Dropping Foo({}, _)", self.0);
    }
}

fn main() {
    let (last_dropped, foo0);
    let (foo1, first_dropped);

    last_dropped = ScribbleOnDrop(format!("last"));
    first_dropped = ScribbleOnDrop(format!("first"));
    foo0 = Foo(0, &last_dropped);
    // Charon after constructing foo1:
    // foo1: Foo<&'214 ScribbleOnDrop> { _1: &'213 ScribbleOnDrop { .. }, .. }
    // After first_dropped's cleanup, foo1 becomes ⊥.
    // ERROR at its implicit drop: ⊥ <: Foo<&'353 ScribbleOnDrop>.
    // The printed Debug proof is omitted here; its argument lifetime does not restore foo1.
    foo1 = Foo(1, &first_dropped);

    println!("foo0.1: {:?} foo1.1: {:?}", foo0.1, foo1.1);
}
```

</details>

<a id="example-55"></a>

### 55. `nll/drop-may-dangle.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/drop-may-dangle.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/drop-may-dangle.rs`](../borrowck-evaluation/cases/nll/drop-may-dangle.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/drop-may-dangle.rs/commands.json) |

The `WrapMayDangle` destructor promises not to observe its type parameter. Charon permits the intervening mutation by ending the borrow, but then requires the old reference field to be usable at the wrapper's drop and rejects bottom. The distinction to preserve is “cannot use this reference” versus “may still run a destructor that does not use it”.

Diagnostic excerpts:

```text
⊥ is not a subtype of &'62 usize
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// Basic test for liveness constraints: the region (`R1`) that appears
// in the type of `p` includes the points after `&v[0]` up to (but not
// including) the call to `use_x`. The `else` branch is not included.

//@ check-pass

#![allow(warnings)]
#![feature(dropck_eyepatch)]

fn use_x(_: usize) -> bool { true }

fn main() {
    let mut v = [1, 2, 3];
    let p: WrapMayDangle<& /* R4 */ usize> = WrapMayDangle { value: &v[0] };
    if true {
        // `p` will get dropped at end of this block. However, because of
        // the `#[may_dangle]` attribute, we do not need to consider R4
        // live after this point.
        use_x(*p.value);
    } else {
        v[0] += 1;
        use_x(22);
    }

    // Charon, after this write and before the implicit drop of p:
    //   p: WrapMayDangle<⊥>
    // (The earlier state also explicitly records value: ⊥.)
    // The drop is instantiated for WrapMayDangle<&'62 usize>.
    // ERROR: ⊥ is not a subtype of &'62 usize; #[may_dangle] has not
    // made this instantiation accept the dead reference.
    v[0] += 1;
}

struct WrapMayDangle<T> {
    value: T
}

unsafe impl<#[may_dangle] T> Drop for WrapMayDangle<T> {
    fn drop(&mut self) { }
}
```

</details>

<a id="group-alias-liveness"></a>

## Associated and opaque results invalidated by lifetimes they need not retain

An associated/opaque type can outlive a lifetime appearing in its spelling: for example, `T::Assoc<'a>: 'static` need not contain a borrow for `'a`. Charon's `without_lifetimes` traversal invalidates types mentioning an ended lifetime, even where an outlives bound allows the value to remain usable. This family comprises seven revisions of five sources; Legacy crashes on all seven in the saved comparison.

<a id="example-11"></a>

### 11. `borrowck/alias-liveness/gat-outlives.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/alias-liveness/gat-outlives.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/alias-liveness/gat-outlives.rs.edition2024`](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-outlives.rs.edition2024/charon.log) | accept | accept | crash | [commands](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-outlives.rs.edition2024/commands.json) |
| [`borrowck/alias-liveness/gat-outlives.rs.polonius_alpha`](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-outlives.rs.polonius_alpha/charon.log) | accept | accept | crash | [commands](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-outlives.rs.polonius_alpha/commands.json) |

In `Updater::run`, `changes` has type `Self::Changes<'a, 'b>: 'a`: it need not keep the borrow of `cluster` for `'b` alive. Charon ends that borrow when `cluster` is updated and turns `changes` into bottom. The final drop then requires the associated type and fails. Both listed revisions have this mechanism.

Diagnostic excerpts:

```text
⊥ is not a subtype of TraitClause0::Changes<'19, '20>
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ revisions: edition2024 polonius_alpha
//@ ignore-compare-mode-polonius (explicit revisions)
//@ check-pass

// Tests that liveness for regions in associated types considers outlives bounds.


trait Updater {
    // Because `'b` isn't known to outlive `'a`, then we know that
    // `Self::Changes<'a, 'b>` should not need to consider `'b` to be live.
    type Changes<'a, 'b>: 'a
    where
        Self: 'a;
    fn changes<'a, 'b>(&'a self, _value: &'b u8) -> Self::Changes<'a, 'b>;
    fn run(&self) {
        let mut cluster = 0u8;
        let changes = self.changes(&cluster);
        // Charon (edition2024 trace), after changes():
        // changes: TraitClause0::Changes<'15, '16>
        // Preparing this write ends '11 and '16:
        // cluster: u8
        // changes: ⊥
        // ERROR at the implicit drop of changes: ⊥ <: TraitClause0::Changes<'19, '20>.
        // The value was invalidated before drop, despite the associated type's outlives bound.
        cluster = 1;
        let _ = changes;
    }
}

fn main() {}
```

</details>

<a id="example-12"></a>

### 12. `borrowck/alias-liveness/gat-static-unnormalized.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/alias-liveness/gat-static-unnormalized.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/alias-liveness/gat-static-unnormalized.rs.next`](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-static-unnormalized.rs.next/charon.log) | accept | accept | crash | [commands](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-static-unnormalized.rs.next/commands.json) |
| [`borrowck/alias-liveness/gat-static-unnormalized.rs.old`](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-static-unnormalized.rs.old/charon.log) | accept | accept | crash | [commands](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-static-unnormalized.rs.old/commands.json) |

The `Id::SelfType` equality makes the higher-ranked bound say that `T::Assoc<'a>` is `'static`. Nevertheless, ending the mutable borrow of `t` invalidates the associated result. `overlapping_mut` fails when implicitly dropping it; `live_past_borrow` fails while moving it to explicit `drop`. The direct-bound sibling below fails too, so this is not solely a normalization problem.

Diagnostic excerpts:

```text
⊥ is not a subtype of TraitClause1::Assoc<'20>
cannot use an uninitialized value
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ revisions: old next
//@[next] compile-flags: -Znext-solver
//@ ignore-compare-mode-next-solver (explicit revisions)
//@ check-pass

// Regression test for #158461. Outlives clauses from the parameter environment
// need to be normalized before alias liveness analysis can match them.

trait Id {
    type SelfType;
}

impl<T> Id for T {
    type SelfType = T;
}

trait Foo {
    type Assoc<'a>
    where
        Self: 'a;

    fn assoc(&mut self) -> Self::Assoc<'_>;
}

// The normalized `'static` bound allows this value's borrow to end immediately.
fn overlapping_mut<T>(mut t: T)
where
    T: Foo,
    for<'a> <T::Assoc<'a> as Id>::SelfType: 'static,
{
    let a = t.assoc();
    // Charon (next revision): a initially has type TraitClause1::Assoc<'8>.
    // Preparing this second receiver borrow changes a to ⊥.
    // b subsequently has type TraitClause1::Assoc<'12>.
    // At the failing implicit drop of a: a: ⊥; required: TraitClause1::Assoc<'20>.
    // The normalized 'static bound has not preserved a through lifetime ending.
    let b = t.assoc();
}

// This is a distinct liveness path: the owner can be moved while the projected
// value remains live.
fn live_past_borrow<T>(mut t: T)
where
    T: Foo,
    for<'a> <T::Assoc<'a> as Id>::SelfType: 'static,
{
    let x = t.assoc();
    drop(t);
    // Charon: x was TraitClause1::Assoc<'7>.
    // After preparing/executing drop(t): t: ∅; x: ⊥.
    // ERROR: the move of x into the drop argument is rejected as uninitialized.
    drop(x);
}

fn main() {}
```

</details>

<a id="example-13"></a>

### 13. `borrowck/alias-liveness/gat-static.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/alias-liveness/gat-static.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/alias-liveness/gat-static.rs`](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-static.rs/charon.log) | accept | accept | crash | [commands](../borrowck-evaluation/cases/borrowck/alias-liveness/gat-static.rs/commands.json) |

The direct bound `for<'a> T::Assoc<'a>: 'static` permits the returned value to remain live independently of the receiver borrow. Charon bottoms it when that borrow ends. The two failing functions exercise another mutable borrow and use after the receiver's scope, respectively.

Diagnostic excerpts:

```text
⊥ is not a subtype of TraitClause1::Assoc<'20>
cannot use an uninitialized value
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

trait Foo {
    type Assoc<'a>
    where
        Self: 'a;

    fn assoc(&mut self) -> Self::Assoc<'_>;
}

fn overlapping_mut<T>(mut t: T)
where
    T: Foo,
    for<'a> T::Assoc<'a>: 'static,
{
    let a = t.assoc();
    // Charon: a initially has type TraitClause1::Assoc<'8>.
    // Preparing this second receiver borrow changes a to ⊥.
    // b subsequently has type TraitClause1::Assoc<'12>.
    // At the failing implicit drop of a: a: ⊥; required: TraitClause1::Assoc<'20>.
    let b = t.assoc();
}

fn live_past_borrow<T>(mut t: T)
where
    T: Foo,
    for<'a> T::Assoc<'a>: 'static {
    let x = t.assoc();
    drop(t);
    // Charon: x was TraitClause1::Assoc<'7>.
    // After preparing/executing drop(t): t: ∅; x: ⊥.
    // ERROR: moving x into the drop argument is rejected as uninitialized.
    drop(x);
}

fn main() {}
```

</details>

<a id="example-14"></a>

### 14. `borrowck/alias-liveness/rpitit-static.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/alias-liveness/rpitit-static.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/alias-liveness/rpitit-static.rs`](../borrowck-evaluation/cases/borrowck/alias-liveness/rpitit-static.rs/charon.log) | accept | accept | crash | [commands](../borrowck-evaluation/cases/borrowck/alias-liveness/rpitit-static.rs/commands.json) |

The trait method returns `impl Sized + 'static`. The generated opaque associated type still mentions the receiver lifetime, and Charon invalidates it when that lifetime ends. The trace fails on moving/dropping the result, despite the explicit `'static` guarantee.

Diagnostic excerpts:

```text
cannot use an uninitialized value
⊥ is not a subtype of TraitClause1::rpitit_ty<'20>
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

trait Foo {
    fn rpitit(&mut self) -> impl Sized + 'static;
}

fn live_past_borrow<T: Foo>(mut t: T) {
    let x = t.rpitit();
    drop(t);
    // Charon: x was TraitClause1::rpitit_ty<'7>, the generated opaque result type.
    // After preparing/executing drop(t): t: ∅; x: ⊥.
    // ERROR: the argument move reads x as ⊥, despite the result's 'static bound.
    drop(x);
}

fn overlapping_mut<T: Foo>(mut t: T) {
    let a = t.rpitit();
    // Charon: a: TraitClause1::rpitit_ty<'8> before this receiver borrow.
    // Preparing it changes a to ⊥; b is then TraitClause1::rpitit_ty<'12>.
    // ERROR at a's implicit drop: ⊥ <: TraitClause1::rpitit_ty<'20>.
    let b = t.rpitit();
}

fn main() {}
```

</details>

<a id="example-15"></a>

### 15. `borrowck/alias-liveness/rtn-static.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/alias-liveness/rtn-static.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/alias-liveness/rtn-static.rs`](../borrowck-evaluation/cases/borrowck/alias-liveness/rtn-static.rs/charon.log) | accept | accept | crash | [commands](../borrowck-evaluation/cases/borrowck/alias-liveness/rtn-static.rs/commands.json) |

This expresses the same independent-result guarantee through return-type notation, `Foo<borrow(..): 'static>`. Charon ends the receiver lifetime and invalidates the generated `borrow_ty`; explicit use and implicit drop then fail. The spelling differs from RPITIT, but the observed lifetime-ending behavior is the same.

Diagnostic excerpts:

```text
cannot use an uninitialized value
⊥ is not a subtype of TraitClause1::borrow_ty<'20>
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

#![feature(return_type_notation)]

trait Foo {
    fn borrow(&mut self) -> impl Sized + '_;
}

fn live_past_borrow<T: Foo<borrow(..): 'static>>(mut t: T) {
    let x = t.borrow();
    drop(t);
    // Charon: x was TraitClause1::borrow_ty<'7>.
    // After preparing/executing drop(t): t: ∅; x: ⊥.
    // ERROR: moving x into the drop argument reads an uninitialized value.
    drop(x);
}

// Test that the `'_` item bound in `borrow` does not cause us to
// overlook the `'static` RTN bound.
// Charon in this function (the two x bindings are x_2 and x_4):
// x_2: TraitClause1::borrow_ty<'8> after the first call, then ⊥ on the next borrow.
// x_4: TraitClause1::borrow_ty<'12> after the second call.
// ERROR at the implicit drop of x_2: ⊥ <: TraitClause1::borrow_ty<'20>.
fn overlapping_mut<T: Foo<borrow(..): 'static>>(mut t: T) {
    let x = t.borrow();
    let x = t.borrow();
}

fn main() {}
```

</details>

<a id="group-outlives"></a>

## Associated-type outlives facts not available in the required form

The missing facts come from different places: the fields of a borrowed ADT, a trait's own bounds, projection-outlives reasoning, or a projection whose arguments have been equated in the region graph. They all reach the same “undeclared outlives relation” check, but should not be mistaken for one missing explicit where-clause.

<a id="example-3"></a>

### 3. `associated-types/associated-type-projection-alias-in-field.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/associated-types/associated-type-projection-alias-in-field.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`associated-types/associated-type-projection-alias-in-field.rs`](../borrowck-evaluation/cases/associated-types/associated-type-projection-alias-in-field.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/associated-types/associated-type-projection-alias-in-field.rs/commands.json) |

In `get_info(&self)`, accessing `self.raw.info` works, but returning its borrow introduces `D::Buffer: 'self_borrow`. The enclosing borrowed `BufferHandle` contains that associated type through `Handle`, so the required fact comes from the borrowed aggregate's structure. The trace's signature assumptions do not supply that projection-outlives fact. This is an implied-outlives limitation, not a conflict between two mutable borrows.

Diagnostic excerpts:

```text
undeclared outlives relation TraitClause2::Buffer: '_0
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! Regression test for <https://github.com/rust-lang/rust/issues/22356>.

//@ check-pass
#![allow(type_alias_bounds)]


use std::marker::PhantomData;

pub struct Handle<T, I>(T, I);

impl<T, I> Handle<T, I> {
    pub fn get_info(&self) -> &I {
        let Handle(_, ref info) = *self;
        info
    }
}

pub struct BufferHandle<D: Device, T> {
    raw: RawBufferHandle<D>,
    _marker: PhantomData<T>,
}

impl<D: Device, T> BufferHandle<D, T> {
    pub fn get_info(&self) -> &String {
        // Charon:
        // self: &'_0 BufferHandle<D, T>
        // The returned reborrow (_0): &'12 String, then checked against &'_0 String.
        // TraitClause2::Buffer denotes D::Buffer in raw's Handle type.
        // ERROR at return: the graph now requires TraitClause2::Buffer: '_0.
        // The signature has D: '_0 and T: '_0, but not that associated-type bound.
        self.raw.get_info()
    }
}

pub type RawBufferHandle<D: Device> = Handle<<D as Device>::Buffer, String>;

pub trait Device {
    type Buffer;
}

fn main() {}
```

</details>

<a id="example-47"></a>

### 47. `generic-associated-types/issue-81487.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/generic-associated-types/issue-81487.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`generic-associated-types/issue-81487.rs`](../borrowck-evaluation/cases/generic-associated-types/issue-81487.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/generic-associated-types/issue-81487.rs/commands.json) |

The signature already contains `T::Ref<'a>: 'a`. Construction of `RefRef` uses a fresh `'11`, related both ways to `'a`, but records an obligation for the separately spelled `T::Ref<'11>`. Signature compatibility then rejects `T::Ref<'11>: 'a`. This points to missing congruence/canonicalization of associated types under equal region arguments, rather than merely forgetting to collect the input's implied bound.

Diagnostic excerpts:

```text
undeclared outlives relation TraitClause1::Ref<'11>: 'a
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ build-pass

trait Trait {
    type Ref<'a>;
}

impl Trait for () {
    type Ref<'a> = &'a i8;
}

struct RefRef<'a, T: Trait>(&'a <T as Trait>::Ref<'a>);

fn wrap<'a, T: Trait>(reff: &'a <T as Trait>::Ref<'a>) -> RefRef<'a, T> {
    // Charon:
    // reff: &'a TraitClause1::Ref<'a>
    // The reborrow _2: &'10 TraitClause1::Ref<'a>
    // Constructed return _0: RefRef<'11, T> { _0: &'10 TraitClause1::Ref<'a>, .. }
    // The graph equates '11 and 'a; _0 is checked against RefRef<'a, T>.
    // ERROR at return: TraitClause1::Ref<'11>: 'a is considered undeclared,
    // although the signature contains TraitClause1::Ref<'a>: 'a.
    RefRef(reff)
}

fn main() {}
```

</details>

<a id="example-68"></a>

### 68. `nll/ty-outlives/projection-where-clause-trait.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/ty-outlives/projection-where-clause-trait.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/ty-outlives/projection-where-clause-trait.rs`](../borrowck-evaluation/cases/nll/ty-outlives/projection-where-clause-trait.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/ty-outlives/projection-where-clause-trait.rs/commands.json) |

The translated trait itself explicitly contains `Self::Output: 'a`, and `foo` has `T: MyTrait<'a>`. Nonetheless, calling `bar::<T::Output>` adds that relation to the body's graph, and signature compatibility rejects it as undeclared at return. The needed fact is available on the trait declaration; the missing connection is between that implied bound and the assumptions used to validate the function's graph. This is not a need to add a stronger bound to the Rust source.

Diagnostic excerpts:

```text
undeclared outlives relation TraitClause1::Output: 'a
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// Test that we are able to establish that `<T as
// MyTrait<'a>>::Output: 'a` outlives `'a` (because the trait says
// so).
//
//@ check-pass

trait MyTrait<'a> {
    type Output: 'a;
}

fn foo<'a, T>() -> &'a ()
where
    T: MyTrait<'a>,
{
    // Charon gives the returned reborrow type &'22 (), then checks it as
    //   return slot _0: &'a ()
    // ERROR at return: undeclared TraitClause1::Output: 'a.
    // Here TraitClause1::Output is <T as MyTrait<'a>>::Output.
    // The required bound comes from bar; the return value's type itself
    // has successfully been checked against &'a ().
    bar::<T::Output>()
}

fn bar<'a, T>() -> &'a ()
where
    T: 'a,
{
    &()
}

fn main() {}
```

</details>

<a id="example-80"></a>

### 80. `regions/regions-implied-bounds-projection-gap-2.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/regions/regions-implied-bounds-projection-gap-2.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`regions/regions-implied-bounds-projection-gap-2.rs`](../borrowck-evaluation/cases/regions/regions-implied-bounds-projection-gap-2.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/regions/regions-implied-bounds-projection-gap-2.rs/commands.json) |

Rustc uses the projection-outlives rule described by the source comment: knowing `T: 'x` in this setting suffices for `T::Foo: 'x`. Charon treats the projection's LUB separately and records the latter relation as a new requirement when checking `wf::<&'x T::Foo>()`. The initial assumptions contain only `T: 'x`, so validation rejects it. This needs projection-outlives reasoning rather than normalization to a concrete associated type.

Diagnostic excerpts:

```text
undeclared outlives relation TraitClause1::Foo: 'x
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// Along with the other tests in this series, illustrates the
// "projection gap": in this test, we know that `T: 'x`, and that is
// enough to conclude that `T::Foo: 'x`.

//@ check-pass
#![allow(dead_code)]
#![allow(unused_variables)]

trait Trait1<'x> {
    type Foo;
}

// calling this fn should trigger a check that the type argument
// supplied is well-formed.
fn wf<T>() { }

fn func<'x, T:Trait1<'x>>(t: &'x T)
{
    // Charon:
    //   t: &'x T
    // Before the call it records
    //   set 'x <= 'lub<TraitClause1::Foo>
    //   set TraitClause1::Foo: 'x
    // ERROR: undeclared TraitClause1::Foo: 'x.
    // The reference type used as wf's argument requires the associated
    // type to outlive 'x; the signature's T: 'x does not discharge it here.
    wf::<&'x T::Foo>();
}


fn main() { }
```

</details>

<a id="example-81"></a>

### 81. `regions/regions-issue-22246.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/regions/regions-issue-22246.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`regions/regions-issue-22246.rs`](../borrowck-evaluation/cases/regions/regions-issue-22246.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/regions/regions-issue-22246.rs/commands.json) |

Borrowing `Foo<B>` should supply what is needed to borrow its `owned: B::Owned` field. The translated function's explicit outlives assumptions contain `B: '_0`, but not `B::Owned: '_0`. Calling the field's `Borrow::borrow` method and returning its result introduces the latter relation, which is rejected at return. This is another small borrowed-ADT/associated-field implied-bound example.

Diagnostic excerpts:

```text
undeclared outlives relation TraitClause1::Owned: '_0
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
#![allow(unused_imports)]
// Regression test for issue #22246 -- we should be able to deduce
// that `&'a B::Owned` implies that `B::Owned : 'a`.


#![allow(dead_code)]

use std::ops::Deref;

pub trait ToOwned: Sized {
    type Owned: Borrow<Self>;
    fn to_owned(&self) -> Self::Owned;
}

pub trait Borrow<Borrowed> {
    fn borrow(&self) -> &Borrowed;
}

pub struct Foo<B:ToOwned> {
    owned: B::Owned
}

fn foo<B:ToOwned>(this: &Foo<B>) -> &B {
    // Charon:
    //   this: &'_0 Foo<B>
    //   _3: &'7 TraitClause1::Owned   (receiver for borrow)
    //   _2: &'9 B                   (call result)
    //   return slot _0: &'10 B, then checked as &'_0 B
    // ERROR at return: undeclared TraitClause1::Owned: '_0.
    // TraitClause1::Owned is <B as ToOwned>::Owned; the failing obligation
    // concerns the field used as receiver, not the final reference's type.
    this.owned.borrow()
}

fn main() { }
```

</details>

<a id="group-closure-bounds"></a>

## Outlives relationships in generated closure signatures

These fail while checking generated `Fn*` methods. The surrounding source supplies relationships through captured types or outer generic bounds, but the generated method's separate region parameters and its assumptions do not support the relation Charon ultimately needs. The traces establish the failing obligation; whether each fix belongs in closure translation, implied-outlives collection, or proof comparison still needs isolation.

<a id="example-27"></a>

### 27. `closures/issue-102089-multiple-opaque-cast.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/closures/issue-102089-multiple-opaque-cast.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`closures/issue-102089-multiple-opaque-cast.rs`](../borrowck-evaluation/cases/closures/issue-102089-multiple-opaque-cast.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/closures/issue-102089-multiple-opaque-cast.rs/commands.json) |

The failing body is the generated `FnOnce::call_once` for the destructuring closure, at the drop of captured `a: T`. It requires `T: 'a`, a relationship supplied by the original `Example<'a, T>` containing `&'a T`. The separate closure parameters/assumptions no longer suffice for that check. The trace confirms the missing relationship but does not alone distinguish missing implied bounds from overly strong equality constraints introduced during instantiation.

Diagnostic excerpts:

```text
undeclared outlives relation T: 'a
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ edition:2021
//@ check-pass

pub struct Example<'a, T> {
  a: T,
  b: &'a T,
}

impl<'a, T> Example<'a, T> {
  pub fn error_trying_to_destructure_self_in_closure(self) {
    let closure = || {
      // Charon in the generated FnOnce::call_once, after this destructuring:
      // a: T
      // b: &'_3 T
      // The trace adds '_3: 'a when checking the b binding.
      // At the implicit drop of a it records T: '28.
      // ERROR: signature checking requires T: 'a, which is not established
      // by this generated method's assumptions. a itself still has type T.
      let Self { a, b } = self;
    };
  }
}

fn main() {}
```

</details>

<a id="example-29"></a>

### 29. `closures/region-obligations-closure-and-projection.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/closures/region-obligations-closure-and-projection.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`closures/region-obligations-closure-and-projection.rs`](../borrowck-evaluation/cases/closures/region-obligations-closure-and-projection.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/closures/region-obligations-closure-and-projection.rs/commands.json) |

The nested closure returns a copied `Foo(&k1)`, where `Foo<'a, T>` requires `T: 'a`. The generated closure checker introduces an outlives obligation for the captured closure type and also reports a relation between separately numbered capture lifetimes. Those relationships are not accepted by signature compatibility. Likely work is in closure capture/proof lifetime alignment; this is not evidence that copying a shared reference is unsafe.

Diagnostic excerpts:

```text
undeclared outlives relation region_obligations_closure_and_projection::copy_ex::{closure}<'_4>: '_0
undeclared outlives relation '_4: '_3
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! Regression test for https://github.com/rust-lang/rust/issues/46069

//@ run-pass
use std::iter::{Fuse, Cloned};
use std::slice::Iter;

struct Foo<'a, T: 'a>(#[allow(dead_code)] &'a T);
impl<'a, T: 'a> Copy for Foo<'a, T> {}
impl<'a, T: 'a> Clone for Foo<'a, T> {
    fn clone(&self) -> Self { *self }
}

fn copy_ex() {
    let s = 2;
    let k1 = || s;
    let upvar = Foo(&k1);
    // Charon in k's generated Fn::call; K1 abbreviates k1's closure type:
    // The copy of upvar gives _0: Foo<'_3, K1<'_4>>.
    // The method checks that return against Foo<'_0, K1<'_1>>.
    // ERROR at return: the graph requires the undeclared K1<'_4>: '_0.
    // These are the generated method's lifetime IDs, not copy_ex's body-region IDs.
    let k = || upvar;
    k();
}

fn main() {
    let _f: *mut <Fuse<Cloned<Iter<u8>>> as Iterator>::Item = std::ptr::null_mut();

    copy_ex();
}
```

</details>

<a id="example-57"></a>

### 57. `nll/issue-53119.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/issue-53119.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/issue-53119.rs.current`](../borrowck-evaluation/cases/nll/issue-53119.rs.current/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/issue-53119.rs.current/commands.json) |
| [`nll/issue-53119.rs.next`](../borrowck-evaluation/cases/nll/issue-53119.rs.next/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/issue-53119.rs.next/commands.json) |

The failure is in the generated `FnMut::call_mut` for `|| self.next()`. Calling `next` from there produces `Id: '_3`, which the closure signature does not justify. The outer iterator has the necessary relationships through `TypeFieldIterator<'a, T>`, `Deref<Target = Type<Id, T>>`, and `Id: 'a`; their connection to the separately numbered capture lifetime is the part to investigate. Both solver revisions fail this way.

Diagnostic excerpts:

```text
undeclared outlives relation Id: '_3
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass
//@ revisions: current next
//@ ignore-compare-mode-next-solver (explicit revisions)
//@[next] compile-flags: -Znext-solver

use std::ops::Deref;

pub struct TypeFieldIterator<'a, T: 'a> {
    _t: &'a T,
}

pub struct Type<Id, T> {
    _types: Vec<(Id, T)>,
}

impl<'a, Id: 'a, T> Iterator for TypeFieldIterator<'a, T>
where T: Deref<Target = Type<Id, T>> {
    type Item = &'a (Id, T);

    fn next(&mut self) -> Option<&'a (Id, T)> {
        // Charon (current revision), inside generated FnMut::call_mut:
        //   captured receiver: &'_3 mut (&'_4 mut TypeFieldIterator<'_5, T> |
        //                        &'_4 mut (TypeFieldIterator<'_5, T> |
        //                          mut_loan '62 TypeFieldIterator<'83, T>))
        //   argument _3: &'62 mut TypeFieldIterator<'83, T>
        // After relating '69 to '62 and equating '65 with '83,
        // ERROR calling next<'65, '69, Id, T>: undeclared Id: '_3.
        // This is a missing bound in the generated closure method, not
        // a failure to construct the Option returned by the outer next.
        || self.next();
        None
    }
}

fn main() { }
```

</details>

<a id="group-normalize"></a>

## Associated-type equality not recovered by normalization

The checker sees an associated projection where the source's trait bounds determine a concrete type. These are type/proof-normalization failures before a useful borrow conflict is reached, not evidence that flow-sensitive lifetime propagation is missing.

<a id="example-5"></a>

### 5. `associated-types/issue-24204.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/associated-types/issue-24204.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`associated-types/issue-24204.rs`](../borrowck-evaluation/cases/associated-types/issue-24204.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/associated-types/issue-24204.rs/commands.json) |

At `T::new(b)`, the result is left as `TraitClause2::O`, while the function promises `T`. The bounds determine that output through `MultiDispatch<Self::B, O = Self>` and `T::B = i32`. Charon does not recover the same equality after using the concrete `i32` proof. This is an associated-type/proof normalization mismatch at the call.

Diagnostic excerpts:

```text
TraitClause2::O is not a subtype of T
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

#![allow(dead_code)]

trait MultiDispatch<T> {
    type O;
}

trait Trait: Sized {
    type A: MultiDispatch<Self::B, O = Self>;
    type B;

    fn new<U>(u: U) -> <Self::A as MultiDispatch<U>>::O
    where
        Self::A: MultiDispatch<U>;
}

fn test<T: Trait<B = i32>>(b: i32) -> T
where
    T::A: MultiDispatch<i32>,
{
    // Charon at this call:
    // b: i32
    // Computed result: TraitClause2::O, where TraitClause2 proves T::A: MultiDispatch<i32>.
    // Required result: T
    // ERROR: TraitClause2::O is not a subtype of T; the equality is not recovered.
    T::new(b)
}

fn main() {}
```

</details>

<a id="example-6"></a>

### 6. `associated-types/normalize-supertrait-projection-in-dyn-61083.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/associated-types/normalize-supertrait-projection-in-dyn-61083.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`associated-types/normalize-supertrait-projection-in-dyn-61083.rs.current`](../borrowck-evaluation/cases/associated-types/normalize-supertrait-projection-in-dyn-61083.rs.current/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/associated-types/normalize-supertrait-projection-in-dyn-61083.rs.current/commands.json) |
| [`associated-types/normalize-supertrait-projection-in-dyn-61083.rs.next`](../borrowck-evaluation/cases/associated-types/normalize-supertrait-projection-in-dyn-61083.rs.next/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/associated-types/normalize-supertrait-projection-in-dyn-61083.rs.next/commands.json) |

Both `b` (a `dyn Bar<IntoIter<u32>>`) and `c` (`impl Bar<IntoIter<u32>>`) fail when passed to `a`, which requires `Foo<u32>`. Charon retains a supertrait projection ending in `::Item` instead of recognizing `IntoIter<u32>::Item = u32`. The `c` diagnostic additionally prints `missing(TraitClauseBound(1, 1))`; this warrants checking the translated proof/binder as well as normalization. Both solver revisions are covered.

Diagnostic excerpts:

```text
Bar<(dyn Bar<alloc::vec::into_iter::IntoIter<u32, Global>[{built_in impl Sized for u32}, {built_in impl Sized for Global}, impl_Allocator_for_Global]> + '21), alloc::vec::into_iter::IntoIter<u32, Global>[{built_in impl Sized for u32}, {built_in … [type shortened]
missing(TraitClauseBound(1, 1))::ImpliedClause3::Item is not a subtype of u32
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//! Regression test for <https://github.com/rust-lang/rust/issues/61083>.
//!
//! An associated type projection in a supertrait bound (`Bar<T>: Foo<T::Item>`)
//! failed to normalize when the `Bar` bound was reached through a trait object,
//! so passing the object to a function expecting `Foo<u32>` was rejected.

//@ revisions: current next
//@ ignore-compare-mode-next-solver (explicit revisions)
//@[next] compile-flags: -Znext-solver
//@ check-pass

trait Foo<T> {}

trait Bar<T: Iterator>: Foo<T::Item> {}

fn a(_x: &(impl Foo<u32> + ?Sized)) {}

// The `dyn` form is the one that used to fail to normalize `T::Item` to `u32`.
fn b(y: &dyn Bar<std::vec::IntoIter<u32>>) {
    // Charon (current revision); I abbreviates alloc::vec::into_iter::IntoIter<u32, Global>.
    // The reborrow passed as _2: &'8 (dyn Bar<I> + '_0).
    // The Foo proof supplies the argument type
    // Bar<(dyn Bar<I> + '21), I>::ImpliedClause3::Item.
    // ERROR: that projection is not a subtype of the required u32.
    a(y)
}

// The equivalent `impl Trait` form always compiled; keep it so both paths stay pinned.
fn c(y: &(impl Bar<std::vec::IntoIter<u32>> + ?Sized)) {
    // Charon calls the impl-Trait parameter T0:
    // The reborrow passed as _2: &'3 T0.
    // The Foo proof supplies missing(TraitClauseBound(1, 1))::ImpliedClause3::Item.
    // ERROR: that projection is not a subtype of u32.
    // This is the literal missing(...) expression printed in the trace.
    a(y)
}

fn main() {}
```

</details>

<a id="group-instantiation"></a>

## Overconstrained lifetime instantiations and proof arguments

These four cases acquire relationships between otherwise unrelated lifetimes. They have different mechanisms: higher-ranked associated projections, repeated uses of a function item, an associated constant, and a reused marker-trait proof. Keep those distinctions when choosing a fix; accepting rustc's result is not by itself a justification for a general lifetime-erasure rule.

<a id="example-1"></a>

### 1. `associated-type-bounds/traits-assoc-anonymized.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/associated-type-bounds/traits-assoc-anonymized.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`associated-type-bounds/traits-assoc-anonymized.rs`](../borrowck-evaluation/cases/associated-type-bounds/traits-assoc-anonymized.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/associated-type-bounds/traits-assoc-anonymized.rs/commands.json) |

In `fmt_index`, the higher-ranked `Q: QueryDb<'d>` proof is instantiated for the anonymous lifetimes in `DynDb` and `Group`. Just before `group_storage(db)`, the trace equates the receiver's `'_0` with the independent projection lifetime `'_2`; signature compatibility then rejects that new relation. This is not a missing requirement that `self` outlive `db` in the Rust source. The likely issue is how the repeated associated projections/proofs are instantiated and compared. The exact comparison responsible still needs isolation.

Diagnostic excerpts:

```text
undeclared outlives relation '_0: '_2
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

pub struct LookupInternedStorage;

impl<Q> QueryStorageOps<Q> for LookupInternedStorage
where
    Q: Query,
    for<'d> Q: QueryDb<'d>,
{
    fn fmt_index(&self, db: &<Q as QueryDb<'_>>::DynDb) {
        // Charon at entry:
        // self: &'_0 LookupInternedStorage
        // db: &'_1 TraitClause2<'_2>::DynDb
        // Here TraitClause2 is the for<'d> Q: QueryDb<'d> proof.
        // The reborrow passed to group_storage (_4): &'26 TraitClause2<'_2>::DynDb
        // Checking the call records '_0: '_2 and '_2: '_0.
        // ERROR: the signature does not declare '_0: '_2; this relates the receiver
        // lifetime to the independent lifetime in db's associated type.
        <<Q as QueryDb<'_>>::DynDb as HasQueryGroup<Q::Group>>::group_storage(db);
    }
}

pub trait HasQueryGroup<G> {
    fn group_storage(&self);
}

pub trait QueryStorageOps<Q>
where
    Q: Query,
{
    fn fmt_index(&self, db: &<Q as QueryDb<'_>>::DynDb);
}

pub trait QueryDb<'d> {
    type DynDb: HasQueryGroup<Self::Group> + 'd;
    type Group;
}

pub trait Query: for<'d> QueryDb<'d> {}

fn main() {}
```

</details>

<a id="example-4"></a>

### 4. `associated-types/cache/project-fn-ret-contravariant.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/associated-types/cache/project-fn-ret-contravariant.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`associated-types/cache/project-fn-ret-contravariant.rs.oneuse`](../borrowck-evaluation/cases/associated-types/cache/project-fn-ret-contravariant.rs.oneuse/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/associated-types/cache/project-fn-ret-contravariant.rs.oneuse/commands.json) |

Only revision `oneuse` is in this selection. It stores `foo` once in `f`, then passes `f` to `bar` twice, with independently borrowed arguments. Charon accumulates `'a: 'b` and rejects the return; rustc accepts the two uses with distinct compatible function-item instantiations. Investigate function-item/projection subtyping and the reuse of its inferred lifetime, not the `transmute` revisions also present in the source. This is not an argument for declaring every function item `'static`.

Diagnostic excerpts:

```text
undeclared outlives relation 'a: 'b
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
#![feature(unboxed_closures)]

// Test for projection cache. We should be able to project distinct
// lifetimes from `foo` as we reinstantiate it multiple times, but not
// if we do it just once. In this variant, the region `'a` is used in
// an contravariant position, which affects the results.

//@ revisions: ok oneuse transmute krisskross
//@[ok] check-pass
//@[oneuse] check-pass

#![allow(dead_code, unused_variables)]

fn foo<'a>() -> &'a u32 { loop { } }

fn bar<T>(t: T, x: T::Output) -> T::Output
    where T: FnOnce<()>
{
    t()
}

#[cfg(ok)] // two instantiations: OK
fn baz<'a,'b>(x: &'a u32, y: &'b u32) -> (&'a u32, &'b u32) {
    let a = bar(foo, x);
    let b = bar(foo, y);
    (a, b)
}

#[cfg(oneuse)] // one instantiation: OK (surprisingly)
fn baz<'a,'b>(x: &'a u32, y: &'b u32) -> (&'a u32, &'b u32) {
    // Charon in revision oneuse (not the other cfg branches):
    // f is inferred as the function-item type foo<'26>, not a function pointer.
    // After the calls: a: &'58 u32; b: &'90 u32; f remains foo<'26>.
    // The tuple built for return: (&'103 u32, &'104 u32).
    // It is checked against (&'a u32, &'b u32).
    // ERROR at return: the accumulated graph requires the undeclared 'a: 'b.
    let f /* : fn() -> &'static u32 */ = foo; // <-- inferred type annotated
    let a = bar(f, x); // this is considered ok because fn args are contravariant...
    let b = bar(f, y); // ...and hence we infer T to distinct values in each call.
    (a, b)
}

#[cfg(transmute)] // one instantiations: BAD
fn baz<'a,'b>(x: &'a u32) -> &'static u32 {
   bar(foo, x) //[transmute]~ ERROR lifetime may not live long enough
}

#[cfg(krisskross)] // two instantiations, mixing and matching: BAD
fn transmute<'a,'b>(x: &'a u32, y: &'b u32) -> (&'a u32, &'b u32) {
   let a = bar(foo, y);
   let b = bar(foo, x);
   (a, b) //[krisskross]~ ERROR lifetime may not live long enough
   //[krisskross]~^ ERROR lifetime may not live long enough
}

fn main() { }
```

</details>

<a id="example-69"></a>

### 69. `nll/user-annotations/type-annotation-with-hrtb.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/user-annotations/type-annotation-with-hrtb.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/user-annotations/type-annotation-with-hrtb.rs`](../borrowck-evaluation/cases/nll/user-annotations/type-annotation-with-hrtb.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/user-annotations/type-annotation-with-hrtb.rs/commands.json) |

The tuple impl's associated constant forwards `T::S`, whose result is already `&'static str`, under a proof `T: Trait<&'a ()>`. Before the constant load, the trace adds `'static <= 'a` (meaning `'a: 'static`), then rejects it at return. The result's static lifetime does not require all generic arguments of the selected trait proof to be static. The constant/static-region handling or its proof instantiation is overconstraining this use; the other two impls are not reported.

Diagnostic excerpts:

```text
undeclared outlives relation 'a: 'static
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// Regression test for issue #69490

//@ check-pass

pub trait Trait<T> {
    const S: &'static str;
}

impl<T> Trait<()> for T
where
    T: for<'a> Trait<&'a ()>,
{
    // Use of `T::S` here caused an ICE
    const S: &'static str = T::S;
}

// Some similar cases that didn't ICE:

// Charon fails in this impl's associated-constant body:
//   set 'static <= 'a   (i.e. 'a: 'static)
//   return slot _0: &'static str
// ERROR at return: undeclared 'a: 'static.
// The body has imposed this constraint before reading TraitClause1::S;
// the type of the returned string is already &'static str.
impl<'a, T> Trait<()> for (T,)
where
    T: Trait<&'a ()>,
{
    const S: &'static str = T::S;
}

impl<T> Trait<()> for [T; 1]
where
    T: Trait<for<'a> fn(&'a ())>,
{
    const S: &'static str = T::S;
}

fn main() {}
```

</details>

<a id="example-79"></a>

### 79. `regions/issue-26448-2.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/regions/issue-26448-2.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`regions/issue-26448-2.rs.next`](../borrowck-evaluation/cases/regions/issue-26448-2.rs.next/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/regions/issue-26448-2.rs.next/commands.json) |

The trace calls `Vec::new<&'0 str>` using `TraitClause1::ImpliedClause0`, the `Sized` proof inherited from `&'a str: Into<T>`. Checking that reused proof equates `'0` with `'a`. The vector is then assigned to the `Vec<&'static str>` field of `Bar`, forcing `'a: 'static`. This gives a concrete source of the accidental coupling: the element's marker-trait proof, not a real connection between `Bar::items` and `Bar::inner`.

Diagnostic excerpts:

```text
undeclared outlives relation 'a: 'static
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ revisions: current next
//@ [next] compile-flags: -Znext-solver
//@ ignore-compare-mode-next-solver (explicit revisions)
//@ check-pass

pub struct Bar<T> {
    items: Vec<&'static str>,
    inner: T,
}

pub trait IntoBar<T> {
    fn into_bar(self) -> Bar<T>;
}

impl<'a, T> IntoBar<T> for &'a str where &'a str: Into<T> {
    fn into_bar(self) -> Bar<T> {
        Bar {
            // Charon (next revision):
            //   self: &'a str
            //   _2: Vec<&'0 str>
            // This Vec::new uses TraitClause1::ImpliedClause0 as the Sized proof
            // for &'0 str, inherited from the clause &'a str: Into<T>.
            // Checking that proof equates '0 with 'a.
            // Constructing Bar then records '0: 'static for its items field:
            //   return slot _0: Bar<T> { items: Vec<&'0 str>, .. }
            // ERROR at return: undeclared 'a: 'static.
            items: Vec::new(),
            inner: self.into(),
        }
    }
}

fn main() {}
```

</details>

<a id="group-unreachable"></a>

## Impossible paths still considered reachable

Classification: C except the 2 cases that involve impossible predicates, which are B instead.

These report `reached an unreachable block`. Charon tracks enum variants and some reachability information, but does not track general boolean/range/slice-length facts, equality of two discriminants, or all uninhabitedness/impossible-bound facts. Rustc inserts UB for paths ruled out using those facts. The remedy is to recognize the relevant impossibility, not to stop checking unreachable branches or to accept reachable UB indiscriminately.

<a id="example-7"></a>

### 7. `binding/empty-types-in-patterns.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/binding/empty-types-in-patterns.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`binding/empty-types-in-patterns.rs`](../borrowck-evaluation/cases/binding/empty-types-in-patterns.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/binding/empty-types-in-patterns.rs/commands.json) |

The trace reaches UB in `foo`, whose argument is `!`, and in `bar` on a nonempty slice of `!`. Those paths cannot carry inhabited values. Charon does not establish that fact before rejecting the generated unreachable terminator. The empty-slice case is of course inhabited and must remain distinguishable.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
//@ edition: 2024

#![feature(exhaustive_patterns)]
#![allow(unreachable_patterns)]
#![allow(unreachable_code)]
#![allow(unused_variables)]

#[allow(dead_code)]
fn foo(z: !) {
    let x: Result<!, !> = Ok(z);

    let Ok(_y) = x;
    // Charon on the generated failing alternative:
    // z: !
    // x (LLBC x_2): Result<!, !>::Ok { .. }
    // _y (LLBC _y_4): !
    // ERROR: the Err pattern's fallback reaches undefined_behavior with this state.
    // The trace has not classified the path as unreachable despite the ! values.
    let Err(_y) = x;

    let x = [z; 1];

    match x {};
    match x {
        [q] => q,
    };
}

// Charon in bar's failing generated fallback:
// nevers: &'_0 [!]
// The length tests produce usize and bool, not a refinement excluding this path.
// ERROR: undefined_behavior is still considered reachable.
// This occurs in the lowered slice tests, not on a borrow of a slice element.
fn bar(nevers: &[!]) {
    match nevers {
        &[] => (),
    };

    match nevers {
        &[] => (),
        &[_] => (),
        &[_, _, _, ..] => (),
    };
}

fn main() {
    let x: Result<u32, !> = Ok(123);
    let Ok(y) = x;

    assert_eq!(123, y);

    match x {
        Ok(y) => y,
    };

    match x {
        Ok(y) => y,
        Err(e) => match e {},
    };

    let x: Result<u32, &!> = Ok(123);
    match x {
        Ok(y) => y,
        Err(_) => unimplemented!(),
    };

    bar(&[]);
}
```

</details>

<a id="example-8"></a>

### 8. `binding/exhaustive-bool-match-sanity.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/binding/exhaustive-bool-match-sanity.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`binding/exhaustive-bool-match-sanity.rs`](../borrowck-evaluation/cases/binding/exhaustive-bool-match-sanity.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/binding/exhaustive-bool-match-sanity.rs/commands.json) |

The exhaustive boolean-pair match in `foo` is lowered to successive tests. Charon can explore combinations inconsistent with earlier tests, reaching the compiler's exhaustive-match fallback. The missing information is boolean values/correlations across tests, not an omitted source arm.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
// Issue #33540
// We previously used to generate a 3-armed boolean `SwitchInt` in the
// MIR of the function `foo` below. #33583 changed rustc to
// generate an `If` terminator instead. This test is to just ensure
// sanity in that we generate an if-else chain giving the correct
// results.

fn foo(x: bool, y: bool) -> u32 {
    // Charon at the generated exhaustive-match fallback:
    // x: bool; y: bool; tuple temporary _3: (bool, bool)
    // The final test still branches on copy _3._0 without a known boolean value.
    // ERROR: the false branch reaches undefined_behavior.
    // The source has no missing arm; its boolean facts are absent from these types.
    match (x, y) {
        (false, _) => 0,
        (_, false) => 1,
        (true, true) => 2
    }
}

fn main() {
    assert_eq!(foo(false, true), 0);
    assert_eq!(foo(false, false), 0);
    assert_eq!(foo(true, false), 1);
    assert_eq!(foo(true, true), 2);
}
```

</details>

<a id="example-9"></a>

### 9. `binding/match-vec-alternatives.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/binding/match-vec-alternatives.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`binding/match-vec-alternatives.rs`](../borrowck-evaluation/cases/binding/match-vec-alternatives.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/binding/match-vec-alternatives.rs/commands.json) |

The errors occur in `match_vecs_cons` and `match_vecs_snoc`. Their slice alternatives cover all length combinations, but Charon does not retain the length-test facts needed to rule out the generated fallback. The much larger source also contains other slice patterns; this explains the observed first failures, not a claim that fixing them makes every function pass.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

fn match_vecs<'a, T>(l1: &'a [T], l2: &'a [T]) -> &'static str {
    match (l1, l2) {
        (&[], &[]) => "both empty",
        (&[], &[..]) | (&[..], &[]) => "one empty",
        (&[..], &[..]) => "both non-empty"
    }
}

// Charon in match_vecs_cons's generated fallback:
// l1: &'a [T]; l2: &'a [T]; tuple temporary _3: (&'a [T], &'a [T])
// The types still carry no information about the tested lengths.
// ERROR: the path reaches undefined_behavior after fake_read(_3).
fn match_vecs_cons<'a, T>(l1: &'a [T], l2: &'a [T]) -> &'static str {
    match (l1, l2) {
        (&[], &[]) => "both empty",
        (&[], &[_, ..]) | (&[_, ..], &[]) => "one empty",
        (&[_, ..], &[_, ..]) => "both non-empty"
    }
}

// Charon in match_vecs_snoc's generated fallback has the same recorded types:
// l1: &'a [T]; l2: &'a [T]; _3: (&'a [T], &'a [T])
// ERROR: the slice-length alternatives again leave a path to undefined_behavior.
fn match_vecs_snoc<'a, T>(l1: &'a [T], l2: &'a [T]) -> &'static str {
    match (l1, l2) {
        (&[], &[]) => "both empty",
        (&[], &[.., _]) | (&[.., _], &[]) => "one empty",
        (&[.., _], &[.., _]) => "both non-empty"
    }
}

fn match_nested_vecs_cons<'a, T>(l1: Option<&'a [T]>, l2: Result<&'a [T], ()>) -> &'static str {
    match (l1, l2) {
        (Some(&[]), Ok(&[])) => "Some(empty), Ok(empty)",
        (Some(&[_, ..]), Ok(_)) | (Some(&[_, ..]), Err(())) => "Some(non-empty), any",
        (None, Ok(&[])) | (None, Err(())) | (None, Ok(&[_])) => "None, Ok(less than one element)",
        (None, Ok(&[_, _, ..])) => "None, Ok(at least two elements)",
        _ => "other"
    }
}

fn match_nested_vecs_snoc<'a, T>(l1: Option<&'a [T]>, l2: Result<&'a [T], ()>) -> &'static str {
    match (l1, l2) {
        (Some(&[]), Ok(&[])) => "Some(empty), Ok(empty)",
        (Some(&[.., _]), Ok(_)) | (Some(&[.., _]), Err(())) => "Some(non-empty), any",
        (None, Ok(&[])) | (None, Err(())) | (None, Ok(&[_])) => "None, Ok(less than one element)",
        (None, Ok(&[.., _, _])) => "None, Ok(at least two elements)",
        _ => "other"
    }
}

fn main() {
    assert_eq!(match_vecs(&[1, 2], &[2, 3]), "both non-empty");
    assert_eq!(match_vecs(&[], &[1, 2, 3, 4]), "one empty");
    assert_eq!(match_vecs::<usize>(&[], &[]), "both empty");
    assert_eq!(match_vecs(&[1, 2, 3], &[]), "one empty");

    assert_eq!(match_vecs_cons(&[1, 2], &[2, 3]), "both non-empty");
    assert_eq!(match_vecs_cons(&[], &[1, 2, 3, 4]), "one empty");
    assert_eq!(match_vecs_cons::<usize>(&[], &[]), "both empty");
    assert_eq!(match_vecs_cons(&[1, 2, 3], &[]), "one empty");

    assert_eq!(match_vecs_snoc(&[1, 2], &[2, 3]), "both non-empty");
    assert_eq!(match_vecs_snoc(&[], &[1, 2, 3, 4]), "one empty");
    assert_eq!(match_vecs_snoc::<usize>(&[], &[]), "both empty");
    assert_eq!(match_vecs_snoc(&[1, 2, 3], &[]), "one empty");

    assert_eq!(match_nested_vecs_cons(None, Ok::<&[_], ()>(&[4_usize, 2_usize])),
               "None, Ok(at least two elements)");
    assert_eq!(match_nested_vecs_cons::<usize>(None, Err(())), "None, Ok(less than one element)");
    assert_eq!(match_nested_vecs_cons::<bool>(Some::<&[_]>(&[]), Ok::<&[_], ()>(&[])),
               "Some(empty), Ok(empty)");
    assert_eq!(match_nested_vecs_cons(Some::<&[_]>(&[1]), Err(())), "Some(non-empty), any");
    assert_eq!(match_nested_vecs_cons(Some::<&[_]>(&[(42, ())]), Ok::<&[_], ()>(&[(1, ())])),
               "Some(non-empty), any");

    assert_eq!(match_nested_vecs_snoc(None, Ok::<&[_], ()>(&[4_usize, 2_usize])),
               "None, Ok(at least two elements)");
    assert_eq!(match_nested_vecs_snoc::<usize>(None, Err(())), "None, Ok(less than one element)");
    assert_eq!(match_nested_vecs_snoc::<bool>(Some::<&[_]>(&[]), Ok::<&[_], ()>(&[])),
               "Some(empty), Ok(empty)");
    assert_eq!(match_nested_vecs_snoc(Some::<&[_]>(&[1]), Err(())), "Some(non-empty), any");
    assert_eq!(match_nested_vecs_snoc(Some::<&[_]>(&[(42, ())]), Ok::<&[_], ()>(&[(1, ())])),
               "Some(non-empty), any");
}
```

</details>

<a id="example-28"></a>

### 28. `closures/or-patterns-issue-137467.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/closures/or-patterns-issue-137467.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`closures/or-patterns-issue-137467.rs`](../borrowck-evaluation/cases/closures/or-patterns-issue-137467.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/closures/or-patterns-issue-137467.rs/commands.json) |

Only the closure in `match_slice` is reported. Its alternatives distinguish `[]` from `[_, ..]`, so the residual path is impossible. Charon does not carry that slice-length information through the generated tests and reaches UB. The other enum/tuple or-pattern examples in this file are not the reported failure.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ edition:2024
//@ check-pass

const X: u32 = 0;

fn match_literal(x: (u32, u32, u32)) {
    let _ = || {
        let ((0, a, _) | (_, _, a)) = x;
        a
    };
}

fn match_range(x: (u32, u32, u32)) {
    let _ = || {
        let ((0..5, a, _) | (_, _, a)) = x;
        a
    };
}

fn match_const(x: (u32, u32, u32)) {
    let _ = || {
        let ((X, a, _) | (_, _, a)) = x;
        a
    };
}

// related testcase reported in #138973
fn without_bindings(x: u32) {
    let _ = || {
        let (0 | _) = x;
    };
}

enum Choice { A, B }

fn match_unit_variant(x: (Choice, u32, u32)) {
    let _ = || {
        let ((Choice::A, a, _) | (Choice::B, _, a)) = x;
        a
    };
}

enum TEnum {
    A(u32),
    B(u32),
}

enum SEnum {
    A { a: u32 },
    B { a: u32 },
}

fn match_tuple_enum(x: TEnum) {
    let _ = || {
        let (TEnum::A(a) | TEnum::B(a)) = x;
        a
    };
}

fn match_struct_enum(x: SEnum) {
    let _ = || {
        let (SEnum::A { a } | SEnum::B { a }) = x;
        a
    };
}

enum TSingle {
    A(u32, u32),
}

enum SSingle {
    A { a: u32, b: u32 },
}

struct TStruct(u32, u32);
struct SStruct { a: u32, b: u32 }

fn match_slice(x: (&[u32], u32, u32)) {
    let _ = || {
        // Charon in the generated Fn::call:
        // Receiver _1: &'_3 SliceClosure<'_0, '_1, '_2>
        // SliceClosure abbreviates match_slice's closure type.
        // Slice-pointer temporaries _5 and _10: *const [u32].
        // The generated length comparison _8 has type bool, with no known truth value.
        // ERROR: its false branch reaches undefined_behavior, though [] and [_, ..] cover the slice.
        let (([], a, _) | ([_, ..], _, a)) = x;
        a
    };
}

// Original testcase, for completeness
enum Camera {
    Normal { base_transform: i32 },
    Volume { transform: i32 },
}

fn draw_ui(camera: &mut Camera) {
    || {
        let (Camera::Normal {
            base_transform: _transform,
        }
        | Camera::Volume {
            transform: _transform,
        }) = camera;
    };
}

fn draw_ui2(camera: &mut Camera) {
    || {
        let (Camera::Normal {
            base_transform: _,
        }
        | Camera::Volume {
            transform: _,
        }) = camera;
    };
}

fn main() {}
```

</details>

<a id="example-30"></a>

### 30. `coercion/fake-sized-ptr-cast.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/coercion/fake-sized-ptr-cast.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`coercion/fake-sized-ptr-cast.rs`](../borrowck-evaluation/cases/coercion/fake-sized-ptr-cast.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/coercion/fake-sized-ptr-cast.rs/commands.json) |

The function has an impossible `Sized` bound on a trait object. Its translated body is already `undefined_behavior`, and Charon still treats entry as reachable. The error therefore occurs before the pointer-cast precision that the filename suggests. This requires reasoning about the impossible assumptions or preserving the compiler's unreachable classification, not accepting arbitrary raw-pointer casts.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// Make sure borrowck doesn't ICE because it thinks a pointer cast is a metadata-preserving
// wide-to-wide ptr cast when it's actually (falsely) a wide-to-thin ptr cast due to an
// impossible dyn sized bound.

//@ check-pass

trait Trait<T> {}

fn func<'a>(x: *const (dyn Trait<()> + 'a))
where
    dyn Trait<u8> + 'a: Sized,
{
    // Charon's translated func already contains UB instead of this cast:
    // x (LLBC _1): *const (dyn Trait<()> + 'a)
    // _0: ()
    // ERROR: undefined_behavior is considered reachable under the impossible Sized bound.
    // There is no inferred cast-result type to annotate: the trace never executes a cast.
    let _x: *const dyn Trait<u8> = x as _;
}

fn main() {}
```

</details>

<a id="example-33"></a>

### 33. `drop/drop-uninhabited-enum.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/drop/drop-uninhabited-enum.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`drop/drop-uninhabited-enum.rs`](../borrowck-evaluation/cases/drop/drop-uninhabited-enum.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/drop/drop-uninhabited-enum.rs/commands.json) |

The failing body is the generated drop glue for the empty enum `Foo`. It consists of UB because an inhabited `Foo` cannot reach it; Charon does not derive that impossibility from the argument type. The ordinary `main` is not trying to construct or drop an actual empty-enum value.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
#![allow(dead_code)]
#![allow(unused_variables)]

// Charon in the generated drop_glue for Foo, not the user-written Drop::drop:
// Argument _1: &'_0 mut (⊥ | Foo)
// Return _0: ()
// The entire translated drop-glue body then reaches undefined_behavior.
// ERROR: the path is not marked unreachable despite Foo having no variants.
enum Foo { }

impl Drop for Foo {
    fn drop(&mut self) { }
}

fn foo(x: Foo) { }

fn main() { }
```

</details>

<a id="example-48"></a>

### 48. `late-bound-lifetimes/predicate-is-global.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/late-bound-lifetimes/predicate-is-global.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`late-bound-lifetimes/predicate-is-global.rs`](../borrowck-evaluation/cases/late-bound-lifetimes/predicate-is-global.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/late-bound-lifetimes/predicate-is-global.rs/commands.json) |

Both `do_it` bodies are translated to UB under bounds that cannot be satisfied by the concrete types in the example. Charon starts them as reachable and rejects that terminator. Treat this as an impossible-predicate/unreachable-body issue, not a general license to assume arbitrary generic bounds are satisfiable or unsatisfiable.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

trait Foo {
    type Assoc;

    fn do_it(_: &Self::Assoc)
    where
        for<'a> Self: Baz<'a>;
}

trait Baz<'a>: Foo {}

impl Foo for () {
    type Assoc = Inherent;

    // Ensure that the `for<'a> Self: Baz<'a>` predicate, which has
    // a supertrait `for<'a> Self: Foo`, does not cause us to fail
    // to normalize `Self::Assoc`.
    fn do_it(x: &Self::Assoc)
    where
        for<'a> Self: Baz<'a>,
    {
        // Charon replaces this method body with UB under its impossible bound.
        // x (LLBC _1): &'_0 Inherent
        // _0: ()
        // ERROR: the following undefined_behavior is still considered reachable.
        // There is no call to inherent in this translated body.
        x.inherent();
    }
}

struct Inherent;
impl Inherent {
    fn inherent(&self) {}
}

// This trivial bound doesn't hold, but the unused lifetime tripped up that check after #117589, and
// showed up in its crater results (in `soa-derive 0.13.0`).
// Charon for this free function:
// The signature contains for<'a> (Inherent: Clone).
// Its only inferred value is _0: (), followed by undefined_behavior.
// ERROR: the impossible bound has not made the body unreachable.
fn do_it()
where
    for<'a> Inherent: Clone,
{
}

fn main() {}
```

</details>

<a id="example-51"></a>

### 51. `match/issue-42679.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/match/issue-42679.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`match/issue-42679.rs`](../borrowck-evaluation/cases/match/issue-42679.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/match/issue-42679.rs/commands.json) |

The failing function is the derived `PartialEq<Test>::eq`, not the source's explicit `unreachable!()` panic. Derived equality first compares discriminants, then matches the pair; mixed-variant arms are impossible once equality is known. Charon does not preserve that relation and reaches the generated UB arm.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
#![feature(deref_patterns)]

// Charon fails inside the generated PartialEq::eq, not in main:
//   self: &'_0 Test; other: &'_1 Test
//   __self_discr: isize; __arg1_discr: isize
// After the discriminants compare equal, a nested match still explores
//   _10: (&'_0 Test::Bar { .. }, &'_1 Test::Foo { .. })
// (and the reverse pairing). The joined fallback has
//   _10: (&'_0 Test, &'_1 Test)
// ERROR: reached an unreachable block; the types do not record that
// the two discriminants compared equal.
#[derive(Debug, PartialEq)]
enum Test {
    Foo(usize),
    Bar(isize),
}

fn main() {
    let a = Box::new(Test::Foo(10));
    let b = Box::new(Test::Bar(-20));
    match (a, b) {
        (_, deref!(Test::Foo(_))) => unreachable!(),
        (deref!(Test::Foo(x)), b) => {
            assert_eq!(x, 10);
            assert_eq!(b, Box::new(Test::Bar(-20)));
        }
        _ => unreachable!(),
    }
}
```

</details>

<a id="example-52"></a>

### 52. `match/issue-72680.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/match/issue-72680.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`match/issue-72680.rs`](../borrowck-evaluation/cases/match/issue-72680.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/match/issue-72680.rs/commands.json) |

Functions `g` and `h` match boolean tuples containing repeated occurrences of `x`. The source patterns are exhaustive over the possible tuples, but the lowered tests require remembering boolean values and their correlations. Charon explores an inconsistent combination and reaches the fallback UB.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

fn main() {
    assert!(f("", 0));
    assert!(f("a", 1));
    assert!(f("b", 1));

    assert!(!f("", 1));
    assert!(!f("a", 0));
    assert!(!f("b", 0));

    assert!(!f("asdf", 32));

    ////

    assert!(!g(true, true, true));
    assert!(!g(false, true, true));
    assert!(!g(true, false, true));
    assert!(!g(false, false, true));
    assert!(!g(true, true, false));

    assert!(g(false, true, false));
    assert!(g(true, false, false));
    assert!(g(false, false, false));

    ////

    assert!(!h(true, true, true));
    assert!(!h(false, true, true));
    assert!(!h(true, false, true));
    assert!(!h(false, false, true));
    assert!(!h(true, true, false));

    assert!(h(false, true, false));
    assert!(h(true, false, false));
    assert!(h(false, false, false));
}

fn f(s: &str, num: usize) -> bool {
    match (s, num) {
        ("", 0) | ("a" | "b", 1) => true,

        _ => false,
    }
}

fn g(x: bool, y: bool, z: bool) -> bool {
    // Charon, at the generated unreachable fallback:
    //   x: bool; y: bool; z: bool
    //   _4: (bool, bool, bool, bool)
    // ERROR: reached an unreachable block. The type of _4 does not retain
    // that its first and third fields are copies of the same x.
    match (x, y, x, z) {
        (true | false, false, true, false) => true,
        (false, true | false, true | false, false) => true,
        (true | false, true | false, true | false, true) => false,
        (true, true | false, true | false, false) => false,
    }
}

fn h(x: bool, y: bool, z: bool) -> bool {
    // Charon reaches the same error with the nested tuple:
    //   x: bool; y: bool; z: bool
    //   _4: (bool, (bool, (bool, (bool,))))
    // These types likewise do not record the repeated x.
    match (x, (y, (x, (z,)))) {
        (true | false, (false, (true, (false,)))) => true,
        (false, (true | false, (true | false, (false,)))) => true,
        (true | false, (true | false, (true | false, (true,)))) => false,
        (true, (true | false, (true | false, (false,)))) => false,
    }
}
```

</details>

<a id="example-58"></a>

### 58. `nll/issue-57960.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/issue-57960.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/issue-57960.rs`](../borrowck-evaluation/cases/nll/issue-57960.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/issue-57960.rs/commands.json) |

The `digits` function covers `0..=9`, `10..=99`, and `100..=255` for a `u8`. The fallback is impossible, but Charon lacks the integer-range facts needed to prove it after lowering. This is a small example of the range-analysis family, with no lifetime puzzle in the source.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

#![allow(dead_code)]

trait Range {
    const FIRST: u8;
    const LAST: u8;
}

struct OneDigit;
impl Range for OneDigit {
    const FIRST: u8 = 0;
    const LAST: u8 = 9;
}

struct TwoDigits;
impl Range for TwoDigits {
    const FIRST: u8 = 10;
    const LAST: u8 = 99;
}

struct ThreeDigits;
impl Range for ThreeDigits {
    const FIRST: u8 = 100;
    const LAST: u8 = 255;
}

fn digits(x: u8) -> u32 {
    // Charon, at the generated fallback after the range comparisons:
    //   x: u8
    // ERROR: reached an unreachable block. The state does not record
    // that the preceding failed range tests leave no possible u8 value.
    match x {
        OneDigit::FIRST..=OneDigit::LAST => 1,
        TwoDigits::FIRST..=TwoDigits::LAST => 2,
        ThreeDigits::FIRST..=ThreeDigits::LAST => 3,
    }
}

fn main() {
    assert_eq!(digits(100), 3);
}
```

</details>

<a id="example-67"></a>

### 67. `nll/rc-loop.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/rc-loop.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/rc-loop.rs`](../borrowck-evaluation/cases/nll/rc-loop.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/nll/rc-loop.rs/commands.json) |

The error is in the derived `PartialEq<Foo>::eq`, not the Rc-list iteration. Its trace considers `Next/Base` and `Base/Next` pairs even after the discriminants compared equal. Those pairs lead to generated UB, and Charon lacks the equality fact needed to mark them unreachable.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

// A test for something that NLL enables. It sometimes happens that
// the `while let` pattern makes some borrows from a variable (in this
// case, `x`) that you need in order to compute the next value for
// `x`.  The lexical checker makes this very painful. The NLL checker
// does not.

use std::rc::Rc;

// Charon fails inside generated PartialEq::eq, not find_base:
//   self: &'_0 Foo; other: &'_1 Foo
//   __self_discr: isize; __arg1_discr: isize
// Even after comparing the discriminants equal, it explores
//   _10: (&'_0 Foo::Next { .. }, &'_1 Foo::Base { .. })
// The fallback state has _10: (&'_0 Foo, &'_1 Foo).
// ERROR: reached an unreachable block. Equality of the discriminants
// is not recorded in these types.
#[derive(Debug, PartialEq, Eq)]
enum Foo {
    Base(usize),
    Next(Rc<Foo>),
}

fn find_base(mut x: Rc<Foo>) -> Rc<Foo> {
    while let Foo::Next(n) = &*x {
        x = n.clone();
    }
    x
}

fn main() {
    let chain = Rc::new(Foo::Next(Rc::new(Foo::Base(44))));
    let base = find_base(chain);
    assert_eq!(&*base, &Foo::Base(44));
}
```

</details>

<a id="example-75"></a>

### 75. `pattern/issue-110508.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/pattern/issue-110508.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`pattern/issue-110508.rs`](../borrowck-evaluation/cases/pattern/issue-110508.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/pattern/issue-110508.rs/commands.json) |

The failing body is the derived `PartialEq<Foo>::eq`. As in `rc-loop`, a preceding discriminant equality is not carried into the pair-of-variants match, so mixed variants reach UB. This is not a failure in the source constant-pattern match itself.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

#![deny(dead_code)]

// Charon fails in generated PartialEq::eq:
//   self: &'_0 Foo; other: &'_1 Foo
//   __self_discr: isize; __arg1_discr: isize
// After the discriminants compare equal, it still explores
//   _10: (&'_0 Foo::FooB { .. }, &'_1 Foo::FooA { .. })
// and joins to _10: (&'_0 Foo, &'_1 Foo).
// ERROR at the generated unreachable fallback. The source matches
// in main are not the failing body.
#[derive(PartialEq, Eq)]
pub enum Foo {
    FooA(()),
    FooB(Vec<()>),
}

impl Foo {
    const A1: Foo = Foo::FooA(());
    const A2: Foo = Self::FooA(());
    const A3: Self = Foo::FooA(());
    const A4: Self = Self::FooA(());
    const A5: u32 = 1;
}

fn main() {
    let foo = Foo::FooA(());

    match foo {
        Foo::A1 => {},
        _ => {},
    }

    match foo {
        Foo::A2 => {},
        _ => {},
    }

    match foo {
        Foo::A3 => {},
        _ => {},
    }

    match foo {
        Foo::A4 => {},
        _ => {},
    }

    match 3 {
        Foo::A5..5 => {}
        _ => {}
    }
}
```

</details>

<a id="example-76"></a>

### 76. `pattern/issue-117626.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/pattern/issue-117626.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`pattern/issue-117626.rs`](../borrowck-evaluation/cases/pattern/issue-117626.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/pattern/issue-117626.rs/commands.json) |

Again, the failure is in generated `PartialEq<Foo>::eq`, on the impossible mixed-variant branch after equal discriminants. The structural constant pattern in the source triggers generation/use of that equality implementation, but does not itself need a different lifetime rule.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

#[derive(PartialEq)]
struct NonMatchable;

impl Eq for NonMatchable {}

// Charon fails in generated PartialEq::eq for Foo:
//   self: &'_0 Foo; other: &'_1 Foo
//   __self_discr: isize; __arg1_discr: isize
// After the discriminants compare equal, it still explores
//   _10: (&'_0 Foo::B { .. }, &'_1 Foo::A { .. })
// and joins to _10: (&'_0 Foo, &'_1 Foo).
// ERROR at the generated unreachable fallback, not main's CONST match.
#[derive(PartialEq, Eq)]
enum Foo {
    A(NonMatchable),
    B(*const u8),
}

const CONST: Foo = Foo::B(std::ptr::null());

fn main() {
    match CONST {
        CONST => 0,
        _ => 1,
    };
}
```

</details>

<a id="example-78"></a>

### 78. `pattern/usefulness/integer-ranges/issue-117648-overlapping_range_endpoints-false-positive.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/pattern/usefulness/integer-ranges/issue-117648-overlapping_range_endpoints-false-positive.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`pattern/usefulness/integer-ranges/issue-117648-overlapping_range_endpoints-false-positive.rs`](../borrowck-evaluation/cases/pattern/usefulness/integer-ranges/issue-117648-overlapping_range_endpoints-false-positive.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/pattern/usefulness/integer-ranges/issue-117648-overlapping_range_endpoints-false-positive.rs/commands.json) |

The signed-integer tuple patterns cover the domain, but Charon does not retain the conjunctions of range tests needed to exclude the residual paths. The resulting UB is a match-exhaustiveness artifact. The overlapping-range lint named by the file is not the diagnostic emitted by Charon.

Diagnostic excerpts:

```text
reached an unreachable block
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass
fn main() {
    // Charon, at the generated fallback:
    //   _1: (i8, i8)
    // ERROR: reached an unreachable block. The tuple type contains neither
    // the literal values nor the range exclusions from previous tests.
    match (0i8, 0i8) {
        (0, _) => {}
        (..=-1, ..=0) => {}
        (1.., 0..) => {}
        (1.., ..=-1) | (..=-1, 1..) => {}
    }
}
```

</details>

<a id="group-loan-precision"></a>

## Borrow or field information lost during access and lifetime ending

These four files expose different precision limits around array fields, shared Box borrows, or ending nested mutable reborrows during cleanup. The entry-specific traces are more informative than their shared “bottom” diagnostics. No single fix is established for this group.

<a id="example-16"></a>

### 16. `borrowck/array-disjoint-borrows-issue-135671.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/borrowck/array-disjoint-borrows-issue-135671.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`borrowck/array-disjoint-borrows-issue-135671.rs`](../borrowck-evaluation/cases/borrowck/array-disjoint-borrows-issue-135671.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/borrowck/array-disjoint-borrows-issue-135671.rs/commands.json) |

The source borrows disjoint fields of array/slice elements: even if two indices alias, `.0` and `.1` do not. In `one`, creating the second borrow invalidates `a`, so the later `*a = 0` fails; the other functions fail when passing the borrows to `swap`. The likely limitation is folding an index override back into the array element type without preserving field-disjoint loans across the two accesses.

Diagnostic excerpts:

```text
cannot project a bottom
cannot use an uninitialized value
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// This is a regression test for issue #135671 where a MIR refactor about arrays and their lengths
// unexpectedly caused borrowck errors for disjoint borrows of array elements, for which we had no
// tests. This is a collection of a few code samples from that issue.

//@ check-pass

struct Test {
    a: i32,
    b: i32,
}

fn one() {
    let inputs: &mut [_] = &mut [Test { a: 0, b: 0 }];
    let a = &mut inputs[0].a;
    // Charon before the next indexed borrow: a: &'13 mut i32.
    // Folding the previous index override changes a to ⊥.
    // After borrowing b:
    // inputs: &'11 mut ([Test] | [Test] { [s3]: Test { b: mut_loan '14 i32, .. } })
    // b: &'14 mut i32; a: ⊥
    // ERROR at *a = 0 below: cannot project through ⊥.
    // [s3] is the index name printed by Charon, not a source integer index.
    let b = &mut inputs[0].b;

    *a = 0;
    *b = 1;
}

fn two() {
    let slice = &mut [(0, 0)][..];
    // Charon: the first argument (_8) was reserved '30 (&'17 mut i32).
    // Accessing the second indexed field changes _8 to ⊥.
    // The second argument (_14): reserved '31 (&'19 mut i32).
    // ERROR: swap's argument move reads _8 as ⊥.
    std::mem::swap(&mut slice[0].0, &mut slice[0].1);
}

fn three(a: &mut [(i32, i32)], i: usize, j: usize) -> (&mut i32, &mut i32) {
    // Charon: the first reborrow (_4) was &'21 mut i32, then becomes ⊥.
    // After the second indexed borrow:
    // a: &'_0 mut ([(i32, i32)] | [(i32, i32)] { [s11]: (i32, mut_loan '22 i32) })
    // The second reborrow (_10): &'23 mut i32.
    // ERROR constructing the tuple: moving _4 reads ⊥.
    (&mut a[i].0, &mut a[j].1)
}

fn main() {}
```

</details>

<a id="example-45"></a>

### 45. `for-loop-while/for-loop-panic.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/for-loop-while/for-loop-panic.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`for-loop-while/for-loop-panic.rs`](../borrowck-evaluation/cases/for-loop-while/for-loop-panic.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/for-loop-while/for-loop-panic.rs/commands.json) |

The failure is on unwind cleanup, while ending a reborrow of the slice iterator. The trace contains a current mutable-reference type whose promised referent is `Iter` but whose current referent has become bottom. At `unwind_continue`, local cleanup tries to reconcile them and rejects `bottom <: Iter`. This points to cleanup order/restoration of a nested reborrow, not a need for the Vec to outlive the function.

Diagnostic excerpts:

```text
⊥ is not a subtype of Iter<'87, isize>[{built_in impl Sized for isize}]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass


// Charon on the loop's unwind cleanup:
// x: ⊥
// iter: (mut_loan '28 Iter<'87, isize>)?
// _7: (&'28 mut (Iter<'87, isize> | mut_loan '30 ⊥))?
// After storage_dead(_7), ERROR at unwind_continue: ⊥ <: Iter<'87, isize>.
// The current referent is bottom, while its promised type still requires the iterator.
pub fn main() { let x: Vec<isize> = Vec::new(); for _ in &x { panic!("moop"); } }
```

</details>

<a id="example-74"></a>

### 74. `pattern/bindings-after-at/borrowck-pat-at-and-box-pass.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/pattern/bindings-after-at/borrowck-pat-at-and-box-pass.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`pattern/bindings-after-at/borrowck-pat-at-and-box-pass.rs`](../borrowck-evaluation/cases/pattern/bindings-after-at/borrowck-pat-at-and-box-pass.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/pattern/bindings-after-at/borrowck-pat-at-and-box-pass.rs/commands.json) |

Both `main` and `f4` exercise a shared reference to a Box and a shared reference to its pointee. Copying/passing the outer shared reference to `drop(a)` strips the pointee's shared loan, ends that lifetime, and bottoms `b`; the later `drop(b)` then fails. The trace establishes this over-eager loan ending while converting the outer reference's type. Dropping a copy of a shared reference does not destroy the Box or its pointee.

Diagnostic excerpts:

```text
cannot use an uninitialized value
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ check-pass

// Test `@` patterns combined with `deref!` patterns.

#![allow(dropping_references)]
#![allow(dropping_copy_types)]

#![feature(deref_patterns)]

#[derive(Copy, Clone)]
struct C;

fn c() -> C { C }

struct NC;

fn nc() -> NC { NC }

fn main() {
    let ref a @ deref!(b) = Box::new(C); // OK; the type is `Copy`.
    drop(b);
    drop(b);
    drop(a);

    let ref a @ deref!(b) = Box::new(c()); // OK; the type is `Copy`.
    drop(b);
    drop(b);
    drop(a);

    fn f3(ref a @ deref!(b): Box<C>) { // OK; the type is `Copy`.
        drop(b);
        drop(b);
        drop(a);
    }
    match Box::new(c()) {
        ref a @ deref!(b) => { // OK; the type is `Copy`.
            drop(b);
            drop(b);
            drop(a);
        }
    }

    // Charon after binding a and b:
    //   a_32: &'112 Box<NC> { 0: shared_loan '111 NC, .. }
    //   b_33: &'111 NC
    // Copying a for drop(a) weakens its type to
    //   a_32: &'112 Box<NC> { 0: NC, .. }
    // and ends '111, leaving b_33: ⊥.
    // ERROR copying b for drop(b): cannot use an uninitialized value.
    let ref a @ deref!(ref b) = Box::new(NC); // OK.
    drop(a);
    drop(b);

    // Charon shows the same failure in f4:
    //   a: &'7 Box<NC> { 0: shared_loan '6 NC, .. }; b: &'6 NC
    // After preparing drop(a), '6 ends:
    //   a: &'7 Box<NC> { 0: NC, .. }; b: ⊥
    // ERROR copying b for drop(b).
    fn f4(ref a @ deref!(ref b): Box<NC>) { // OK.
        drop(a);
        drop(b)
    }

    match Box::new(nc()) {
        ref a @ deref!(ref b) => { // OK.
            drop(a);
            drop(b);
        }
    }

    match Box::new([Ok(c()), Err(nc()), Ok(c())]) {
        deref!([Ok(a), ref xs @ .., Err(ref b)]) => {
            let _: C = a;
            let _: &[Result<C, NC>; 1] = xs;
            let _: &NC = b;
        }
        _ => {}
    }

    match [Ok(Box::new(c())), Err(Box::new(nc())), Ok(Box::new(c())), Ok(Box::new(c()))] {
        [Ok(deref!(a)), ref xs @ .., Err(deref!(ref b)), Err(deref!(ref c))] => {
            let _: C = a;
            let _: &[Result<Box<C>, Box<NC>>; 1] = xs;
            let _: &NC = b;
            let _: &NC = c;
        }
        _ => {}
    }

    match Box::new([Ok(c()), Err(nc()), Ok(c())]) {
        deref!([Ok(a), ref xs @ .., Err(b)]) => {}
        _ => {}
    }

    match [Ok(Box::new(c())), Err(Box::new(nc())), Ok(Box::new(c())), Ok(Box::new(c()))] {
        [Ok(deref!(ref a)), ref xs @ .., Err(deref!(b)), Err(deref!(ref mut c))] => {}
        _ => {}
    }
}
```

</details>

<a id="example-77"></a>

### 77. `pattern/skipped-ref-pats-issue-125058.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/pattern/skipped-ref-pats-issue-125058.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`pattern/skipped-ref-pats-issue-125058.rs`](../borrowck-evaluation/cases/pattern/skipped-ref-pats-issue-125058.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/pattern/skipped-ref-pats-issue-125058.rs/commands.json) |

The nested-reference pattern is traversed successfully, but cleanup in the generated closure fails when ending nested mutable reborrows. The trace reaches `storage_dead(_4)` with a referent already bottom where its promised type is `Option<&mut Option<u32>>`. This points to the order of lifetime ending and restoration of promised types, not failure to parse the skipped reference pattern. A minimization is still needed before identifying the precise rule to change.

Diagnostic excerpts:

```text
⊥ is not a subtype of Option<&'63 mut Option<u32>[{built_in impl Sized for u32}]>[{built_in impl Sized for &'66 mut Option<u32>[{built_in impl Sized for u32}]}]
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass
//@ edition: 2024

#![allow(incomplete_features)]
#![feature(ref_pat_eat_one_layer_2024)]

struct Foo;
//~^ WARN struct `Foo` is never constructed

fn main() {
    || {
        //~^ WARN unused closure that must be used
        // Charon, inside generated Fn::call:
        //   _4: mut_loan '35 Option<&'63 mut Option<u32>>  (outer temporary)
        //   _6: mut_loan '27 Option<u32>                 (inner temporary)
        // The match's mutable reference _3 initially retains the inner borrow
        // in its current pointee. During cleanup it becomes
        //   _3: &'35 mut (Option<&'63 mut Option<u32>> |
        //                  Option<⊥>::Some { _0: ⊥, .. })
        // Charon ends '27, '28, '30, '32, then executes storage_dead(_6)
        // and storage_dead(_4).
        // ERROR at storage_dead(_3): ⊥ is not a subtype of
        // Option<&'63 mut Option<u32>>. The promised pointee has survived
        // after the temporaries it borrowed have been cleaned up.
        if let Some(Some(&mut x)) = &mut Some(&mut Some(0)) {
            let _: u32 = x;
        }
    };
}
```

</details>

<a id="group-flow"></a>

## Branch-dependent reborrows and cursor updates

These include the six Legacy-only cases, plus two revisions also accepted by Alpha. Some genuinely need better treatment of branch-dependent lifetime choices or loop-carried reborrows. Others first hit an ordinary drop/cleanup or local-state problem. They are kept together for comparison, with those earlier blockers called out individually. The other Alpha-only pair, issue-68934, is grouped under shallow borrows because that is its observed first blocker.

<a id="example-61"></a>

### 61. `nll/polonius/flow-sensitive-invariance.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/flow-sensitive-invariance.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/polonius/flow-sensitive-invariance.rs.legacy`](../borrowck-evaluation/cases/nll/polonius/flow-sensitive-invariance.rs.legacy/charon.log) | reject | reject | accept | [commands](../borrowck-evaluation/cases/nll/polonius/flow-sensitive-invariance.rs.legacy/commands.json) |
| [`nll/polonius/flow-sensitive-invariance.rs.nll`](../borrowck-evaluation/cases/nll/polonius/flow-sensitive-invariance.rs.nll/charon.log) | reject | reject | accept | [commands](../borrowck-evaluation/cases/nll/polonius/flow-sensitive-invariance.rs.nll/commands.json) |
| [`nll/polonius/flow-sensitive-invariance.rs.polonius`](../borrowck-evaluation/cases/nll/polonius/flow-sensitive-invariance.rs.polonius/charon.log) | reject | reject | accept | [commands](../borrowck-evaluation/cases/nll/polonius/flow-sensitive-invariance.rs.polonius/commands.json) |

This is the `Invariant` example discussed earlier: one value can be returned as `Invariant<'a>` on one branch and `Invariant<'b>` on the other, without requiring those signature lifetimes to be related. Charon ultimately checks a return state whose graph requires `'a: 'b`. The likely loss is retaining/combining a common inferred region and its branch-specific equalities when forming the return state. All three listed revisions are Legacy-only in the independent checker runs; the revision name `nll` is not evidence of NLL acceptance.

Diagnostic excerpts:

```text
undeclared outlives relation 'a: 'b
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
// An example (from @steffahn) of reachability as an approximation of liveness where the polonius
// alpha analysis shows the same imprecision as NLLs, unlike the datalog implementation.

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

use std::cell::Cell;

struct Invariant<'l>(Cell<&'l ()>);

fn create_invariant<'l>() -> Invariant<'l> {
    Invariant(Cell::new(&()))
}

// Charon (legacy revision):
//   returned_value: Invariant<'27>
// In the true branch:
//   return slot _0: Result<Invariant<'29>, Invariant<'30>>::Ok {
//     _0: Invariant<'27>, .. }
// In the false branch:
//   return slot _0: Result<Invariant<'43>, Invariant<'44>>::Err {
//     _0: Invariant<'27>, .. }
// Both are weakened to Result<Invariant<'75>, Invariant<'76>>.
// After checking against Result<Invariant<'a>, Invariant<'b>>,
// ERROR at return: undeclared 'a: 'b. The branch-specific field
// types have not allowed the two return lifetimes to stay unrelated.
fn use_it<'a, 'b>(choice: bool) -> Result<Invariant<'a>, Invariant<'b>> {
    let returned_value = create_invariant();
    if choice { Ok(returned_value) } else { Err(returned_value) }
    //[nll]~^ ERROR lifetime may not live long enough
    //[nll]~| ERROR lifetime may not live long enough
    //[polonius]~^^^ ERROR lifetime may not live long enough
    //[polonius]~| ERROR lifetime may not live long enough
}

fn use_it_but_its_the_same_region<'a: 'b, 'b: 'a>(
    choice: bool,
) -> Result<Invariant<'a>, Invariant<'b>> {
    let returned_value = create_invariant();
    if choice { Ok(returned_value) } else { Err(returned_value) }
}

fn main() {}
```

</details>

<a id="example-62"></a>

### 62. `nll/polonius/iterating-updating-cursor-issue-108704.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/iterating-updating-cursor-issue-108704.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/polonius/iterating-updating-cursor-issue-108704.rs.legacy`](../borrowck-evaluation/cases/nll/polonius/iterating-updating-cursor-issue-108704.rs.legacy/charon.log) | reject | reject | accept | [commands](../borrowck-evaluation/cases/nll/polonius/iterating-updating-cursor-issue-108704.rs.legacy/commands.json) |

This file has two separate observed blockers. `merge_tree_ok` fails while ending an iterator reborrow during local cleanup: bottom is not accepted as its promised `Enumerate<IterMut<Node>>` type. `merge_tree_ko` instead hits `() <: MovedOut` at a state transition. These overlap the cleanup and join groups above. The entire file is Legacy-only, but its current Charon failures do not yet isolate the harder cursor-flow limitation; fix or minimize those earlier blockers first.

Diagnostic excerpts:

```text
⊥ is not a subtype of Enumerate<IterMut<'430, Node>[{built_in impl Sized for Node}]>[{built_in impl Sized for IterMut<'433, Node>[{built_in impl Sized for Node}]}]
() is not a subtype of ∅
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
#![crate_type = "lib"]

// An example from #108704 of the linked-list cursor-like pattern of #46859/#48001, where the
// polonius alpha analysis shows the same imprecision as NLLs, unlike the datalog implementation.

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] known-bug: #108704
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] known-bug: #108704
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

struct Root {
    children: Vec<Node>,
}

struct Node {
    name: String,
    children: Vec<Node>,
}

// Charon (legacy revision), in cleanup of the inner iterator:
//   iter_22: mut_loan '358 Enumerate<IterMut<'430, Node>>
//   _26: &'358 mut (Enumerate<IterMut<'430, Node>> | mut_loan '363 ⊥)
//   _24: ⊥
// After storage_dead(_26), ERROR at storage_dead(_24):
// ⊥ is not a subtype of Enumerate<IterMut<'430, Node>>.
fn merge_tree_ok(root: &mut Root, path: Vec<String>) {
    let mut elements = &mut root.children;

    for p in path.iter() {
        for (idx, el) in elements.iter_mut().enumerate() {
            if el.name == *p {
                elements = &mut elements[idx].children;
                break;
            }
        }
    }
}

// NLLs and polonius alpha fail here
// Charon (legacy revision), near the failed loop-state comparison:
//   elements: &'437 mut (Vec<Node> | mut_loan '152 Vec<Node>)
//   return slot _0: ()
// ERROR: () is not a subtype of ∅, before storage_dead(_10).
// The diagnostic does not identify the local being compared; the
// types above are the recorded state, not an attribution of that error.
fn merge_tree_ko(root: &mut Root, path: Vec<String>) {
    let mut elements = &mut root.children;

    for p in path.iter() {
        for (idx, el) in elements.iter_mut().enumerate() {
            if el.name == *p {
                elements = &mut el.children;
                break;
            }
        }
    }
}
```

</details>

<a id="example-63"></a>

### 63. `nll/polonius/iterating-updating-cursor-issue-57165.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/iterating-updating-cursor-issue-57165.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/polonius/iterating-updating-cursor-issue-57165.rs.legacy`](../borrowck-evaluation/cases/nll/polonius/iterating-updating-cursor-issue-57165.rs.legacy/charon.log) | reject | reject | accept | [commands](../borrowck-evaluation/cases/nll/polonius/iterating-updating-cursor-issue-57165.rs.legacy/commands.json) |

The `no_control_flow` traversal is not reported. `conditional` fails at the next loop match after the conditional update of `p`: ending the joined reborrow lifetimes has made `p` bottom. The source condition is literally `true`, which Charon does not exploit, so it retains a no-update path too. This is evidence for lost precision in the conditional cursor/join state, not proof that all linked-list traversal requires a different algorithm.

Diagnostic excerpts:

```text
cannot project a bottom
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
#![crate_type = "lib"]

// An example from #57165 of the linked-list cursor-like pattern of #46859/#48001, where the
// polonius alpha analysis shows the same imprecision as NLLs, unlike the datalog implementation.

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] known-bug: #57165
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] known-bug: #57165
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

struct X {
    next: Option<Box<X>>,
}

fn no_control_flow() {
    let mut b = Some(Box::new(X { next: None }));
    let mut p = &mut b;
    while let Some(now) = p {
        p = &mut now.next;
    }
}

// NLLs and polonius alpha fail here
// Charon (legacy revision), at the loop header; O = Option<Box<X>>:
//   b: mut_loan '6 O
//   p: &'13 mut (O | mut_loan '12 O)
// Before the next match (*p), Charon weakens p to ⊥ and ends '12 and '13.
// ERROR: cannot project a bottom. The unconditional no_control_flow
// version above does not have this failure.
fn conditional() {
    let mut b = Some(Box::new(X { next: None }));
    let mut p = &mut b;
    while let Some(now) = p {
        if true {
            p = &mut now.next;
        }
    }
}

fn conditional_with_indirection() {
    let mut b = Some(Box::new(X { next: None }));
    let mut p = &mut b;
    while let Some(now) = p {
        if true {
            p = &mut p.as_mut().unwrap().next;
        }
    }
}
```

</details>

<a id="example-64"></a>

### 64. `nll/polonius/iterating-updating-cursor-issue-63908.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/iterating-updating-cursor-issue-63908.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/polonius/iterating-updating-cursor-issue-63908.rs.legacy`](../borrowck-evaluation/cases/nll/polonius/iterating-updating-cursor-issue-63908.rs.legacy/charon.log) | reject | reject | accept | [commands](../borrowck-evaluation/cases/nll/polonius/iterating-updating-cursor-issue-63908.rs.legacy/commands.json) |

The iterative removal routine reaches the final `*node_ref = None`, then fails in the drop of the old `*node_ref` because that would end the signature lifetime. A reborrow from the loop is still constraining the cursor's referent after the exit. Investigate both loop-exit loan restoration and the overly strong drop preparation described above; the diagnostic alone does not settle which change suffices. The recursive version is not the reported failure.

Diagnostic excerpts:

```text
cannot end lifetime '_0 which comes from the function signature
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
#![crate_type = "lib"]

// An example from #63908 of the linked-list cursor-like pattern of #46859/#48001, where the
// polonius alpha analysis shows the same imprecision as NLLs, unlike the datalog implementation.

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] known-bug: #63908
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] known-bug: #63908
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

struct Node<T> {
    value: T,
    next: Option<Box<Self>>,
}

type List<T> = Option<Box<Node<T>>>;

fn remove_last_node_recursive<T>(node_ref: &mut List<T>) {
    let next_ref = &mut node_ref.as_mut().unwrap().next;

    if next_ref.is_some() {
        remove_last_node_recursive(next_ref);
    } else {
        *node_ref = None;
    }
}

// NLLs and polonius alpha fail here
fn remove_last_node_iterative<T>(mut node_ref: &mut List<T>) {
    loop {
        let next_ref = &mut node_ref.as_mut().unwrap().next;

        if next_ref.is_some() {
            node_ref = next_ref;
        } else {
            break;
        }
    }

    // Charon (legacy revision), in remove_last_node_iterative:
    //   node_ref: &'59 mut (List<T> | mut_loan '20 List<T>)
    //   next_ref: &'45 mut (List<T> | shared_loan '46 List<T>)
    // After storage_dead(next_ref), the replacement temporary is
    //   _11: Option<Box<Node<T>>>::None { .. }
    // ERROR in the generated drop of *node_ref, before assigning _11:
    // cannot end signature lifetime '_0.
    *node_ref = None;
}
```

</details>

<a id="example-65"></a>

### 65. `nll/polonius/nll-problem-case-3-issue-58787.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/nll/polonius/nll-problem-case-3-issue-58787.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`nll/polonius/nll-problem-case-3-issue-58787.rs.legacy`](../borrowck-evaluation/cases/nll/polonius/nll-problem-case-3-issue-58787.rs.legacy/charon.log) | reject | accept | accept | [commands](../borrowck-evaluation/cases/nll/polonius/nll-problem-case-3-issue-58787.rs.legacy/commands.json) |
| [`nll/polonius/nll-problem-case-3-issue-58787.rs.polonius`](../borrowck-evaluation/cases/nll/polonius/nll-problem-case-3-issue-58787.rs.polonius/charon.log) | reject | accept | accept | [commands](../borrowck-evaluation/cases/nll/polonius/nll-problem-case-3-issue-58787.rs.polonius/commands.json) |

The repeated conditional reborrows advance `list` into `d.rest` on some paths and leave it in place on others. After a join, preparing a later match ends lifetimes `'48` and `'49` and turns `list` itself into bottom. The next discriminant access then fails. This is a concrete conditional-reborrow/join precision loss. Alpha and Legacy accept both listed revisions, while NLL rejects them.

Diagnostic excerpts:

```text
cannot project a bottom
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
#![crate_type = "lib"]

// This is part of a collection of regression tests related to the NLL problem case 3 that was
// deferred from the implementation of the NLL RFC, and left to be implemented by polonius. They are
// from open issues, e.g. tagged fixed-by-polonius, to ensure that the polonius alpha analysis does
// handle them, as does the datalog implementation.

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] known-bug: #58787
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] check-pass
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

struct Node {
    rest: List,
}

struct List(Option<Box<Node>>);

fn issue_58787(arg: &mut List) {
    let mut list = arg;

    match list.0 {
        Some(ref mut d) => {
            if true {
                list = &mut d.rest;
            }
        }
        None => (),
    }

    // Charon (legacy revision), after the preceding conditional match:
    //   list: &'49 mut (List | List {
    //     _0: mut_loan '48 Option<Box<Node>>, .. })
    // Before this next match, Charon weakens list to ⊥ and ends '48 and '49.
    // ERROR projecting (*list)._0: cannot project a bottom.
    match list.0 {
        Some(ref mut d) => {
            list = &mut d.rest;
        }
        None => (),
    }

    match list {
        List(Some(d)) => {
            if true {
                list = &mut d.rest;
            }
        }
        List(None) => (),
    }

    match list {
        List(Some(d)) => {
            list = &mut d.rest;
        }
        List(None) => (),
    }

    match &mut list.0 {
        Some(d) => {
            if true {
                list = &mut d.rest;
            }
        }
        None => (),
    }

    match &mut list.0 {
        Some(d) => {
            list = &mut d.rest;
        }
        None => (),
    }

    list.0 = None;
}
```

</details>

<a id="group-raw"></a>

## Raw-pointer creation constrained by an enum refinement

The source creates a raw pointer while its target is known to be `None`, intending to write `Some` through it later. Charon fails during pointer creation: it compares a general `Option` with the `None`-refined current pointee of the temporary mutable reference. This is a precision issue in the raw-pointer model, not a request to weaken checks on ordinary mutable references.

<a id="example-37"></a>

### 37. `drop/issue-90752-raw-ptr-shenanigans.rs`

[Pinned source](https://github.com/rust-lang/rust/blob/923c95cdf5ba65cea505aa2ea829f578e1506ed8/tests/ui/drop/issue-90752-raw-ptr-shenanigans.rs).

| Case (links to Charon log) | NLL | Alpha | Legacy | Invocation |
| --- | --- | --- | --- | --- |
| [`drop/issue-90752-raw-ptr-shenanigans.rs`](../borrowck-evaluation/cases/drop/issue-90752-raw-ptr-shenanigans.rs/charon.log) | accept | accept | accept | [commands](../borrowck-evaluation/cases/drop/issue-90752-raw-ptr-shenanigans.rs/commands.json) |

The source attempts to obtain a raw pointer to `foo` while it is `None`, then write `Some((S(0), S(1)))` through that pointer. The trace fails at `pfoo = &raw mut (*_4)`, before the write: the error compares a general `Option<(S, S)>` with the temporary mutable reference's `Option::None` refinement. This is separate from the cleanup-discriminant failure in the safe-reference sibling.

Diagnostic excerpts:

```text
Option<(S<'717>, S<'718>)>[{built_in impl Sized for (S<'732>, S<'733>)}] is not a subtype of Option<(S<'194>, S<'195>)>[{built_in impl Sized for (S<'208>, S<'209>)}]::None { .. }
```

<details>
<summary>Rust source annotated with Charon's inferred types</summary>

```rust
//@ run-pass

use std::cell::RefCell;

struct S<'a>(i32, &'a RefCell<Vec<i32>>);

impl<'a> Drop for S<'a> {
    fn drop(&mut self) {
        self.1.borrow_mut().push(self.0);
    }
}

fn test(drops: &RefCell<Vec<i32>>) {
    let mut foo = None;
    // Charon before converting the temporary &mut foo to a raw pointer:
    // _4: &'241 mut (Option<(S<'697>, S<'698>)> |
    //               Option<(S<'194>, S<'195>)>::None { .. })
    // ERROR at pfoo = &raw mut (*_4):
    // Option<(S<'717>, S<'718>)> is not a subtype of
    // Option<(S<'194>, S<'195>)>::None { .. }.
    // The failure occurs here, while creating pfoo, not at the later assignment.
    let pfoo: *mut _ = &mut foo;

    match foo {
        None => (),
        _ => return,
    }

    // Both S(0) and S(1) should be dropped, but aren't.
    unsafe { *pfoo = Some((S(0, drops), S(1, drops))); }

    match foo {
        Some((_x, _)) => {}
        _ => {}
    }
}

fn main() {
    let drops = RefCell::new(Vec::new());
    test(&drops);

    // Ideally, we want this...
    //assert_eq!(*drops.borrow(), &[0, 1]);

    // But the delayed access through the raw pointer confuses drop elaboration,
    // causing S(1) to be leaked.
    assert_eq!(*drops.borrow(), &[0]);
}
```

</details>
