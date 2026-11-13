//@ charon-args=--charon-borrow-check --hide-marker-traits

struct Counter(u32);

impl Counter {
    fn add(&mut self, n: u32) {
        self.0 += n;
    }
}

impl Drop for Counter {
    fn drop(&mut self) {}
}

fn reservation_cleanup() {
    fn one() -> u32 {
        1
    }
    let mut counter = Counter(0);
    // Both calls can unwind to the same cleanup, before or after activating the borrow.
    counter.add(one());
}
