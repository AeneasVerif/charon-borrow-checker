# Charon-BC

This is a fork of the [Charon](https://github.com/AeneasVerif/charon) framework,
extended to include a borrow-checking pass based on the formalism of the
[Borrow Calculus](https://arxiv.org/abs/2612.35978).

This repo serves as a reference implementation and experimental evaluation for the paper. It is not
accepting external contributions. We intend to merge this extension into upstream Charon over time.

The full diff of the changes made to the Charon base can be observed in a PR made for this purpose:
https://github.com/AeneasVerif/llbc-borrow-checker/pull/3. Here is a breakdown:

#### Changes to baseline Charon

- We apply a small patch to the rustc toolchain, found in [`./nix/rustc-preserve-borrowck.patch`][file-rustc-preserve-borrowck.patch] and
  applied in [`./nix/rustc-borrowck.nix`][file-rustc-borrowck.nix], which preserves type annotations, fake borrows and fake
  reads until a later MIR phase so that our tool can use them. Building with the non-patched
  toolchain works, but will cause borrow-checking to ignore all user-provided type annotations, and
  accept some `match`es that rustc rejects.
- We modify translation in a few places to preserve more type information and fix bugs. See e.g. the
  diff in [`translate_bodies.rs`][diff-translate_bodies.rs] and `src/transform/`.
- We add a [`split_merge_edges`][file-split_merge_edges.rs] transformation pass that simplifies the control-flow graph;
- We add a [`resugar_slice_assignments`][file-resugar_slice_assignments.rs] transformation pass that recognizes a particular pattern to
  make it easier to borrow-check;
- We add a [`simplify_operands`][file-simplify_operands.rs] transformation pass that assigns every operand to a temporary
  variable, in order to be able to trace reorganizations that happen in between the evaluation of
  two operands.

#### Changes to the representations

- We modify function bodies to be able to record a trace of our borrow-checking inference. For this
  we add a couple statements and alter e.g. `Rvalue` and `ProjectionElem`. The diff is in `ast`,
  mostly in [`ast/bodies.rs`][diff-bodies.rs].
- We modify `Ty` to represent the new types of the formalism: mutable references with promised
  types, loans, bottom, etc. This includes extensions that are not part of the formalism, namely
  slice overrides to handle slices/arrays. See [`ast/type_level/types.rs`][diff-types.rs]
- We change the type of the `drop_glue` method to take `&mut (bottom | self)`.

#### The new borrow-checking logic and tests
- We add a [`typecheck`][module-typecheck] module which contains logic for type- and subtype-checking of function
  bodies, following the formalism (with custom extensions for things like slices and traits that it
  doesn't cover).
- We add a flag `--charon-borrow-check` to the `charon` cli which disables rustc's borrow-checking
  and runs our own instead.
- We add a [`transform/add_missing_info/borrow_check.rs`][file-borrow_check.rs] pass that runs when `--charon-borrow-check`
  is passed, and borrow-checks every function using the formalism's rules restricted to apply to
  Rust, as described in the paper. This is the heart of this work; see the file for more details.
- We add a `#[charon::borrow_check(should_pass/fail, does_pass/fail)]` attribute that we use in our
  tests to record the desired (`should_*`) and current (`does_*`) outcomes of Charon's
  borrow-checker on this test. Look for `should_fail, does_pass` in the tests for examples of cases
  where we accept code that we'd like not to.
- We add a battery of borrow-checker tests, typically uncovered during bugfixing, under [`tests/ui/borrow_check`][tests-borrow_check].

#### Experimental evaluation

We ran an experimental evaluation of Charon-BC on ~4000 test cases from rustc's own test suite. The
paper describes the overall setup and results. [./docs/borrow-check-evaluation.md](./docs/borrow-check-evaluation.md) describes the
exact setup and more detailed results, including a breakdown of the "rustc rejects, charon accepts"
cases. The "rustc accepts, charon rejects" cases are broken down in detail in
[docs/borrow-check-precision-report.md](./docs/borrow-check-precision-report.md). Finally, a table of the exact per-test results can be found
in [./docs/borrow-check-evaluation-results.tsv](./docs/borrow-check-evaluation-results.tsv).

The evaluation can be reproduced on Linux using the
[./nix/borrow-check-evaluation.py](./nix/borrow-check-evaluation.py) script. See the [reproduction
instructions](./docs/borrow-check-evaluation.md#running-the-evaluation) for details.

[file-rustc-preserve-borrowck.patch]: https://github.com/AeneasVerif/llbc-borrow-checker/blob/main/nix/rustc-preserve-borrowck.patch
[file-rustc-borrowck.nix]: https://github.com/AeneasVerif/llbc-borrow-checker/blob/main/nix/rustc-borrowck.nix
[diff-translate_bodies.rs]: https://github.com/AeneasVerif/llbc-borrow-checker/pull/3/files#diff-a46c93e258c83b2ef0669bc292ad7a76aacb63fa0683100ef5793ca2dedb5829
[file-split_merge_edges.rs]: https://github.com/AeneasVerif/llbc-borrow-checker/blob/main/charon/src/transform/control_flow/split_merge_edges.rs
[file-resugar_slice_assignments.rs]: https://github.com/AeneasVerif/llbc-borrow-checker/blob/main/charon/src/transform/normalize/resugar_slice_assignments.rs
[file-simplify_operands.rs]: https://github.com/AeneasVerif/llbc-borrow-checker/blob/main/charon/src/transform/normalize/simplify_operands.rs
[diff-bodies.rs]: https://github.com/AeneasVerif/llbc-borrow-checker/pull/3/files#diff-72ae50378473218ef4d5c8b51b89e144829d3f9d26d72e516ca9f5eca4093c05
[diff-types.rs]: https://github.com/AeneasVerif/llbc-borrow-checker/pull/3/files#diff-b350360055e25f1a194f573133b7c4eaaf64119b8bc9b9c37b552099a8e95931
[module-typecheck]: https://github.com/AeneasVerif/llbc-borrow-checker/tree/main/charon/src/typecheck
[file-borrow_check.rs]: https://github.com/AeneasVerif/llbc-borrow-checker/blob/main/charon/src/transform/add_missing_info/borrow_check.rs
[tests-borrow_check]: https://github.com/AeneasVerif/llbc-borrow-checker/tree/main/charon/tests/ui/borrow_check
