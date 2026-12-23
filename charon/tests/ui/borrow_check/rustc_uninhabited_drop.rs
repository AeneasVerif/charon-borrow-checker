//@ charon-args=--charon-borrow-check --hide-marker-traits
//@ known-failure

// drop/drop-uninhabited-enum.rs, from docs/borrow-check-precision-report.md.
// All three rustc modes accept. Charon fails on the generated drop glue.
pub enum Never {}
impl Drop for Never {
    fn drop(&mut self) {}
}

pub fn drop_uninhabited(x: Never) {}
