//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ known-failure

struct Empty;

// borrowck/move-error-in-promoted{,-2}.rs: this one-element temporary has no
// destructor or remaining fields to observe the moved-out zero-sized value.
// The move is rejected in the promoted initializer, which cannot be annotated
// with `#[charon::borrow_check]` separately from the parent function.
pub fn discarded_temporary_borrow() {
    &([Empty][0],);
}
