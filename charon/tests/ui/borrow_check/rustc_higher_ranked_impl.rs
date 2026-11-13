//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence -Zno-leak-check
//@ known-failure

// nll/relate_tys/impl-fn-ignore-binder-via-bottom.rs. Disabling the early leak
// check lets the incompatible higher-ranked trait obligation reach borrowck.
trait Factory {
    type Function;
    fn make() -> Self::Function;
}

impl<T> Factory for fn(T) {
    type Function = fn(T);

    fn make() -> Self::Function {
        |_| {}
    }
}

#[charon::borrow_check(should_fail, does_fail)]
fn higher_ranked_impl() {
    let _function = <fn(&())>::make();
}
