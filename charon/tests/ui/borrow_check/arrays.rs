//@ charon-args=--charon-borrow-check --hide-marker-traits
struct HasDrop;

impl Drop for HasDrop {
    fn drop(&mut self) {}
}

fn assign_to_array(array: &mut [HasDrop; 2]) {
    array[0] = HasDrop;
    array[1] = HasDrop;
}

fn assign_to_slice(slice: &mut [HasDrop]) {
    slice[0] = HasDrop;
}

fn nested_index(array: &mut [[u32; 2]; 2], i: usize, j: usize) {
    array[i][j] = 1;
}

fn repeated_index(slice: &mut [u32], i: usize, mut n: usize) {
    while n > 0 {
        let element = &mut slice[i];
        *element += 1;
        n -= 1;
    }
}

struct NotCopy;

#[charon::borrow_check(should_fail, does_fail)]
fn move_array_element(array: [NotCopy; 2], index: usize) -> NotCopy {
    array[index]
}

#[charon::borrow_check(should_fail, does_fail)]
fn borrow_disjoint_array_elements(array: &mut [u32; 2]) {
    let x = &mut array[0];
    let y = &mut array[1];
    *x += *y;
}

#[charon::borrow_check(should_fail, does_fail)]
fn borrow_possibly_overlapping_array_elements(array: &mut [u32; 2], i: usize, j: usize) {
    let x = &mut array[i];
    let y = &mut array[j];
    *x += *y;
}

#[charon::borrow_check(should_pass, does_fail)]
fn slice_pattern(slice: &mut [u32]) {
    if let [x, y, rest @ .., z] = slice {
        *x += *y;
    }
}

#[charon::borrow_check(should_pass, does_fail)]
fn fixed_array_pattern(array: &[u32; 2]) -> u32 {
    let [x, _] = array;
    *x
}

#[charon::borrow_check(should_pass, does_fail)]
fn subslice_pattern(slice: &mut [u32]) {
    let [rest @ ..] = slice;
    let _ = rest;
}
