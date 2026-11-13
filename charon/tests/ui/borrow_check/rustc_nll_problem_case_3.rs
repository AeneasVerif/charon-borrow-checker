//@ charon-args=--charon-borrow-check --hide-marker-traits

// From rustc's nll/polonius/nll-problem-case-3-issue-124070.rs.
// Keep the explicit `return`s: MIR shares a block containing `StorageDead(a)` and the return,
// so we must join the types of `a` before forgetting it.
struct S {
    field: String,
}

impl S {
    fn f(&mut self) -> &str {
        let a = &mut self.field;
        if false {
            return a;
        }
        return &self.field;
    }
}
