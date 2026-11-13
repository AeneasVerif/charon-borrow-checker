//@ no-default-options
//@ charon-args=--mir=elaborated --detect-drop-flags

struct NeedsDrop;

impl Drop for NeedsDrop {
    fn drop(&mut self) {}
}

fn consume<T>(_x: T) {}

pub fn conditional(x: NeedsDrop, move_x: bool) {
    if move_x {
        consume(x);
    }
}

pub fn partially_moved_pair(move_first: bool, x: NeedsDrop, y: NeedsDrop) {
    let pair = (x, y);
    if move_first {
        consume(pair.0);
    }
}
