//@ charon-args=--charon-borrow-check --hide-marker-traits

struct Counter(u32);

impl Counter {
    fn get(&self) -> u32 {
        self.0
    }

    fn add(&mut self, n: u32) {
        self.0 += n;
    }

    fn add_ref(&mut self, n: &u32) {
        self.0 += *n;
    }
}

fn read_during_reservation() {
    let mut counter = Counter(1);
    counter.add(counter.get());
    counter.add(counter.0);
}

fn reservation_across_branches(choose: bool) {
    let mut counter = Counter(1);
    counter.add(if choose { counter.get() } else { 2 });
}

fn reservation_across_loop(n: u32) {
    let mut counter = Counter(1);
    counter.add({
        let mut i = 0;
        while i < n {
            i += counter.get();
        }
        i
    });
}

fn reservation_abandoned(leave: bool) {
    let mut counter = Counter(1);
    counter.add(if leave { return } else { 2 });
}

fn reservation_unwind() {
    fn fail() -> u32 {
        panic!()
    }
    let mut counter = Counter(1);
    counter.add(fail());
}

#[charon::borrow_check(should_fail, does_fail)]
fn shared_argument_overlaps_activation() {
    let mut counter = Counter(1);
    counter.add_ref(&counter.0);
}

#[charon::borrow_check(should_fail, does_fail)]
fn nested_loan_overlaps_activation() {
    struct Hold<'a>(&'a mut u32);
    impl Hold<'_> {
        fn update(&mut self, _: &u32) {}
    }
    let mut n = 0;
    let mut hold = Hold(&mut n);
    hold.update(&*hold.0);
}
