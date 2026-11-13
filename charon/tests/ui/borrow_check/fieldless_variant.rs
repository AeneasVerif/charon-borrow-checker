//@ charon-args=--charon-borrow-check --hide-marker-traits
use std::marker::PhantomData;

fn return_none<'a>() -> Option<&'a u32> {
    None
}

fn takes<'a>(x: Option<&'a u32>) -> Option<&'a u32> {
    x
}

fn pass_none() {
    takes(None);
}

fn phantom_data<'a>() -> PhantomData<&'a ()> {
    PhantomData
}

fn empty_array<'a>() -> [&'a u32; 0] {
    []
}
