//@ charon-args=--charon-borrow-check --hide-marker-traits

// Reduced from borrowck/reborrow-in-loop-match-recursive-enum.rs. All three
// rustc borrow checkers accept this. Joining the variants hoists field loans;
// ensure that these merge with existing loans rather than nesting under them.
pub enum List {
    End(u32),
    Next(&'static mut List),
}

pub fn walk(mut p: &mut List) {
    loop {
        match p {
            List::End(n) => {}
            List::Next(next) => p = &mut **next,
        }
    }
}
