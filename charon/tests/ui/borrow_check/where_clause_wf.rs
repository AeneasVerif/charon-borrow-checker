//@ charon-args=--charon-borrow-check
//@ rustc-args=-Znext-solver=coherence
trait LendingIterator {
    type Item<'a>
    where
        Self: 'a;
}

impl LendingIterator for &str {
    type Item<'a>
        = ()
    where
        Self: 'a;
}

// This declaration is accepted by rustc. Instantiating its bound requires that
// `I::Item<'a>` is well-formed for every 'a.
fn trivial_bound<I: LendingIterator>(_: I)
where
    for<'a> I::Item<'a>: Sized,
{
}

// Charon does not wf-check the trivial_bound item, nor does it add the implied `for<'a> I: 'a`
// implied bound, either of which would make it reject this program.
#[charon::borrow_check(should_fail, does_pass)]
fn nonstatic(iter: &str) {
    trivial_bound(iter);
}

fn static_argument() {
    trivial_bound("static");
}

// Ending the borrow must update both the tuple field's Sized proof and its
// parent MetaSized proof, even though their erased lifetimes are inferred separately.
fn builtin_parent_proof() {
    let pair;
    {
        let x = 1;
        pair = (&x, 0);
    }
    // Pointee's parent obligations mention its associated Metadata type.
    let _: *const u8 = core::ptr::null();
}
