//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ rustc-args=-Znext-solver=coherence
//@ known-failure

mod higher_ranked_annotation {
    trait Trait {
        type Ty;
    }
    impl Trait for &'static () {
        type Ty = ();
    }

    // nll/closure-malformed-projection-input-issue-102800.rs: after normalization
    // the discarded function pointer is simply fn(()), with no lifetime to escape.
    // The translator cannot yet express the higher-universe constraints.
    pub fn normalized_pointer() {
        let _: for<'a> fn(<&'a () as Trait>::Ty) = |_| {};
    }
}
