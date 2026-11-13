## nll/polonius/assignment-kills-loans.rs (polonius, polonius_next)

```rust
#![allow(dead_code)]

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: polonius_next polonius
//@ check-pass
//@ [polonius_next] compile-flags: -Z polonius=next
//@ [polonius] compile-flags: -Z polonius

struct List<T> {
    value: T,
    next: Option<Box<List<T>>>,
}

fn assignment_to_local<T>(mut list: &mut List<T>) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.value);
        if let Some(n) = list.next.as_mut() {
            list = n;
        } else {
            return result;
        }
    }
}

fn assignment_to_deref_projection<T>(mut list: Box<&mut List<T>>) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.value);
        if let Some(n) = list.next.as_mut() {
            *list = n;
        } else {
            return result;
        }
    }
}

fn assignment_to_field_projection<T>(mut list: (&mut List<T>,)) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.0.value);
        if let Some(n) = list.0.next.as_mut() {
            list.0 = n;
        } else {
            return result;
        }
    }
}

fn assignment_to_deref_field_projection<T>(mut list: (Box<&mut List<T>>,)) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.0.value);
        if let Some(n) = list.0.next.as_mut() {
            *list.0 = n;
        } else {
            return result;
        }
    }
}

fn assignment_through_projection_chain<T>(
    mut list: (((((Box<&mut List<T>>,),),),),),
) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut ((((list.0).0).0).0).0.value);
        if let Some(n) = ((((list.0).0).0).0).0.next.as_mut() {
            *((((list.0).0).0).0).0 = n;
        } else {
            return result;
        }
    }
}

fn main() {
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("join state is missing outlives relation '11: '49")
error: borrow checking unexpectedly failed: BorrowCheck("join state is missing outlives relation '12: '55")
error: borrow checking unexpectedly failed: BorrowCheck("join state is missing outlives relation '16: '67")
```

## nll/polonius/location-insensitive-constraints-issue-70044.rs (legacy, nll, polonius)

```rust
//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] check-pass
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

fn main() {
    let mut zero = &mut 0;
    let mut one = 1;

    {
        let mut _r = &mut zero;
        let mut y = &mut one;
        _r = &mut y;
    }

    println!("{}", one); //[nll]~ ERROR: cannot borrow `one` as immutable
    println!("{}", zero);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
```

## nll/polonius/nll-problem-case-3-issue-124070.rs (legacy, polonius)

```rust
#![crate_type = "lib"]

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] known-bug: #124070
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] check-pass
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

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
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot end lifetime '_0 which comes from the function signature")
```

## nll/polonius/nll-problem-case-3-issue-58787.rs (legacy, polonius)

```rust
#![crate_type = "lib"]

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] known-bug: #58787
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] check-pass
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

struct Node {
    rest: List,
}

struct List(Option<Box<Node>>);

fn issue_58787(arg: &mut List) {
    let mut list = arg;

    match list.0 {
        Some(ref mut d) => {
            if true {
                list = &mut d.rest;
            }
        }
        None => (),
    }

    match list.0 {
        Some(ref mut d) => {
            list = &mut d.rest;
        }
        None => (),
    }

    match list {
        List(Some(d)) => {
            if true {
                list = &mut d.rest;
            }
        }
        List(None) => (),
    }

    match list {
        List(Some(d)) => {
            list = &mut d.rest;
        }
        List(None) => (),
    }

    match &mut list.0 {
        Some(d) => {
            if true {
                list = &mut d.rest;
            }
        }
        None => (),
    }

    match &mut list.0 {
        Some(d) => {
            list = &mut d.rest;
        }
        None => (),
    }

    list.0 = None;
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot project a bottom")
```

## nll/polonius/nll-problem-case-3-issue-68934.rs (legacy, polonius)

```rust
#![crate_type = "lib"]

//@ ignore-compare-mode-polonius (explicit revisions)
//@ revisions: nll polonius legacy
//@ [nll] known-bug: #68934
//@ [nll] compile-flags: -Z polonius=off
//@ [polonius] check-pass
//@ [polonius] compile-flags: -Z polonius=next
//@ [legacy] check-pass
//@ [legacy] compile-flags: -Z polonius=legacy

enum Either<A, B> {
    Left(A),
    Right(B),
}

enum Tree<'a, A, B> {
    ALeaf(A),
    BLeaf(B),
    ABranch(&'a mut Tree<'a, A, B>, A),
    BBranch(&'a mut Tree<'a, A, B>, B),
}

impl<'a, A: PartialOrd, B> Tree<'a, A, B> {
    fn deep_fetch(&mut self, value: Either<A, B>) -> Result<&mut Self, (&mut Self, Either<A, B>)> {
        match (self, value) {
            (Tree::ABranch(ref mut a, ref v), Either::Left(vv)) if v > &vv => {
                a.deep_fetch(Either::Left(vv))
            }

            (this, _v) => Err((this, _v)),
        }
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot project a bottom")
```

## borrowck/array-disjoint-borrows-issue-135671.rs

```rust
//@ check-pass

struct Test {
    a: i32,
    b: i32,
}

fn one() {
    let inputs: &mut [_] = &mut [Test { a: 0, b: 0 }];
    let a = &mut inputs[0].a;
    let b = &mut inputs[0].b;

    *a = 0;
    *b = 1;
}

fn two() {
    let slice = &mut [(0, 0)][..];
    std::mem::swap(&mut slice[0].0, &mut slice[0].1);
}

fn three(a: &mut [(i32, i32)], i: usize, j: usize) -> (&mut i32, &mut i32) {
    (&mut a[i].0, &mut a[j].1)
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot project a bottom")
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
```

## borrowck/issue-51348-multi-ref-mut-in-guard.rs

```rust
//@ run-pass

fn foo(x: &mut Result<(u32, u32), (u32, u32)>) -> u32 {
    match *x {
        Ok((ref mut v, _)) | Err((_, ref mut v)) if *v > 0 => { *v }
        _ => { 0 }
    }
}

fn main() {
    assert_eq!(foo(&mut Ok((3, 4))), 3);
    assert_eq!(foo(&mut Err((3, 4))), 4);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot project a bottom")
```

## borrowck/issue-62007-assign-box.rs

```rust
//@ run-pass

#![allow(dead_code)]

struct List<T> {
    value: T,
    next: Option<Box<List<T>>>,
}

fn to_refs<T>(mut list: Box<&mut List<T>>) -> Vec<&mut T> {
    let mut result = vec![];
    loop {
        result.push(&mut list.value);
        if let Some(n) = list.next.as_mut() {
            *list = n;
        } else {
            return result;
        }
    }
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("join state is missing outlives relation '11: '49")
```

## borrowck/two-phase-bin-ops.rs

```rust
//@ run-pass
use std::ops::{AddAssign, SubAssign, MulAssign, DivAssign, RemAssign};
use std::ops::{BitAndAssign, BitOrAssign, BitXorAssign, ShlAssign, ShrAssign};

struct A(i32);

macro_rules! trivial_binop {
    ($Trait:ident, $m:ident) => {
        impl $Trait<i32> for A { fn $m(&mut self, rhs: i32) { self.0 = rhs; } }
    }
}

trivial_binop!(AddAssign, add_assign);
trivial_binop!(SubAssign, sub_assign);
trivial_binop!(MulAssign, mul_assign);
trivial_binop!(DivAssign, div_assign);
trivial_binop!(RemAssign, rem_assign);
trivial_binop!(BitAndAssign, bitand_assign);
trivial_binop!(BitOrAssign, bitor_assign);
trivial_binop!(BitXorAssign, bitxor_assign);
trivial_binop!(ShlAssign, shl_assign);
trivial_binop!(ShrAssign, shr_assign);

fn main() {
    let mut a = A(10);
    a += a.0;
    a -= a.0;
    a *= a.0;
    a /= a.0;
    a &= a.0;
    a |= a.0;
    a ^= a.0;
    a <<= a.0;
    a >>= a.0;
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
```

## borrowck/two-phase-method-receivers.rs

```rust
//@ run-pass

struct Foo<'a> {
    x: &'a i32
}

impl<'a> Foo<'a> {
    fn method(&mut self, _: &i32) {
    }
}

fn main() {
    let a = &mut Foo { x: &22 };
    Foo::method(a, a.x);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
```

## closures/2229_closure_analysis/capture-enum-field.rs

```rust
//@ edition:2021
//@ run-pass

#[derive(Debug, PartialEq, Eq)]
pub enum Color {
    RGB(u8, u8, u8),
}

fn main() {
    let mut color = Color::RGB(0, 0, 0);
    let mut red = |v| {
        let Color::RGB(ref mut r, _, _) = color;
        *r = v;
    };
    let mut green = |v| {
        let Color::RGB(_, ref mut g, _) = color;
        *g = v;
    };
    let mut blue = |v| {
        let Color::RGB(_, _, ref mut b) = color;
        *b = v;
    };
    red(1);
    green(2);
    blue(3);
    assert_eq!(Color::RGB(1, 2, 3), color);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
```

## closures/2229_closure_analysis/unresolvable-upvar-issue-87987.rs

```rust
//@ run-pass
//@ edition:2021

#[expect(dead_code)]
struct Props {
    field_1: u32,
    field_2: u32,
}

fn main() {
    let props_2 = Props { field_1: 1, field_2: 1 };

    let _ = || {
        let _: Props = props_2;
    };

    let mut arr = [1, 3, 4, 5];

    let mref = &mut arr;

    let _c = || match arr {
        [_, _, _, _] => println!("C"),
    };
    let _d = || match arr {
        [_, .., _] => println!("D"),
    };
    let _e = || match arr {
        [_, ..] => println!("E"),
    };

    println!("{:#?}", mref);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
```

## for-loop-while/foreach-external-iterators-hashmap.rs

```rust
//@ run-pass

use std::collections::HashMap;

pub fn main() {
    let mut h = HashMap::new();
    let kvs = [(1, 10), (2, 20), (3, 30)];
    for &(k,v) in &kvs {
        h.insert(k,v);
    }
    let mut x = 0;
    let mut y = 0;
    for (&k,&v) in &h {
        x += k;
        y += v;
    }
    assert_eq!(x, 6);
    assert_eq!(y, 60);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("join state is missing outlives relation '11: '74")
```

## nll/lint-no-err.rs

```rust
//@ check-pass

struct Repro;
impl Repro {
    fn get(&self) -> &i32 {
        &3
    }

    fn insert(&mut self, _: i32) {}
}

fn main() {
    let x = &0;
    let mut conflict = Repro;
    let prev = conflict.get();
    conflict.insert(*prev + *x);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot project a bottom")
```

## pattern/bindings-after-at/borrowck-pat-at-and-box-pass.rs

```rust
//@ check-pass

#![allow(dropping_references)]
#![allow(dropping_copy_types)]

#![feature(deref_patterns)]

#[derive(Copy, Clone)]
struct C;

fn c() -> C { C }

struct NC;

fn nc() -> NC { NC }

fn main() {
    let ref a @ deref!(b) = Box::new(C); // OK; the type is `Copy`.
    drop(b);
    drop(b);
    drop(a);

    let ref a @ deref!(b) = Box::new(c()); // OK; the type is `Copy`.
    drop(b);
    drop(b);
    drop(a);

    fn f3(ref a @ deref!(b): Box<C>) { // OK; the type is `Copy`.
        drop(b);
        drop(b);
        drop(a);
    }
    match Box::new(c()) {
        ref a @ deref!(b) => { // OK; the type is `Copy`.
            drop(b);
            drop(b);
            drop(a);
        }
    }

    let ref a @ deref!(ref b) = Box::new(NC); // OK.
    drop(a);
    drop(b);

    fn f4(ref a @ deref!(ref b): Box<NC>) { // OK.
        drop(a);
        drop(b)
    }

    match Box::new(nc()) {
        ref a @ deref!(ref b) => { // OK.
            drop(a);
            drop(b);
        }
    }

    match Box::new([Ok(c()), Err(nc()), Ok(c())]) {
        deref!([Ok(a), ref xs @ .., Err(ref b)]) => {
            let _: C = a;
            let _: &[Result<C, NC>; 1] = xs;
            let _: &NC = b;
        }
        _ => {}
    }

    match [Ok(Box::new(c())), Err(Box::new(nc())), Ok(Box::new(c())), Ok(Box::new(c()))] {
        [Ok(deref!(a)), ref xs @ .., Err(deref!(ref b)), Err(deref!(ref c))] => {
            let _: C = a;
            let _: &[Result<Box<C>, Box<NC>>; 1] = xs;
            let _: &NC = b;
            let _: &NC = c;
        }
        _ => {}
    }

    match Box::new([Ok(c()), Err(nc()), Ok(c())]) {
        deref!([Ok(a), ref xs @ .., Err(b)]) => {}
        _ => {}
    }

    match [Ok(Box::new(c())), Err(Box::new(nc())), Ok(Box::new(c())), Ok(Box::new(c()))] {
        [Ok(deref!(ref a)), ref xs @ .., Err(deref!(b)), Err(deref!(ref mut c))] => {}
        _ => {}
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
error: borrow checking unexpectedly failed: BorrowCheck("[T; N] is not a subtype of [T]")
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of T")
```

## borrowck/alias-liveness/gat-outlives.rs (edition2024, polonius_alpha)

```rust
//@ revisions: edition2024 polonius_alpha
//@ ignore-compare-mode-polonius (explicit revisions)
//@ check-pass

trait Updater {
    type Changes<'a, 'b>: 'a
    where
        Self: 'a;
    fn changes<'a, 'b>(&'a self, _value: &'b u8) -> Self::Changes<'a, 'b>;
    fn run(&self) {
        let mut cluster = 0u8;
        let changes = self.changes(&cluster);
        cluster = 1;
        let _ = changes;
    }
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of TraitClause0::Changes<'19, '20>")
```

## borrowck/alias-liveness/gat-static-unnormalized.rs (next, old)

```rust
//@ revisions: old next
//@[next] compile-flags: -Znext-solver
//@ ignore-compare-mode-next-solver (explicit revisions)
//@ check-pass

trait Id {
    type SelfType;
}

impl<T> Id for T {
    type SelfType = T;
}

trait Foo {
    type Assoc<'a>
    where
        Self: 'a;

    fn assoc(&mut self) -> Self::Assoc<'_>;
}

fn overlapping_mut<T>(mut t: T)
where
    T: Foo,
    for<'a> <T::Assoc<'a> as Id>::SelfType: 'static,
{
    let a = t.assoc();
    let b = t.assoc();
}

fn live_past_borrow<T>(mut t: T)
where
    T: Foo,
    for<'a> <T::Assoc<'a> as Id>::SelfType: 'static,
{
    let x = t.assoc();
    drop(t);
    drop(x);
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of TraitClause0::Assoc<'20>")
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
```

## borrowck/alias-liveness/gat-static.rs

```rust
//@ check-pass

trait Foo {
    type Assoc<'a>
    where
        Self: 'a;

    fn assoc(&mut self) -> Self::Assoc<'_>;
}

fn overlapping_mut<T>(mut t: T)
where
    T: Foo,
    for<'a> T::Assoc<'a>: 'static,
{
    let a = t.assoc();
    let b = t.assoc();
}

fn live_past_borrow<T>(mut t: T)
where
    T: Foo,
    for<'a> T::Assoc<'a>: 'static {
    let x = t.assoc();
    drop(t);
    drop(x);
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of TraitClause0::Assoc<'20>")
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
```

## borrowck/alias-liveness/rpitit-static.rs

```rust
//@ check-pass

trait Foo {
    fn rpitit(&mut self) -> impl Sized + 'static;
}

fn live_past_borrow<T: Foo>(mut t: T) {
    let x = t.rpitit();
    drop(t);
    drop(x);
}

fn overlapping_mut<T: Foo>(mut t: T) {
    let a = t.rpitit();
    let b = t.rpitit();
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of TraitClause0::rpitit_ty<'20>")
```

## borrowck/alias-liveness/rtn-static.rs

```rust
//@ check-pass

#![feature(return_type_notation)]

trait Foo {
    fn borrow(&mut self) -> impl Sized + '_;
}

fn live_past_borrow<T: Foo<borrow(..): 'static>>(mut t: T) {
    let x = t.borrow();
    drop(t);
    drop(x);
}

fn overlapping_mut<T: Foo<borrow(..): 'static>>(mut t: T) {
    let x = t.borrow();
    let x = t.borrow();
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot use an uninitialized value")
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of TraitClause0::borrow_ty<'20>")
```

## associated-types/assoc-type-in-strategy-pattern-iterator.rs

```rust
//@ build-pass

use std::default::Default;
use std::io;
use std::fs;
use std::path::PathBuf;

pub trait PathExtensions {
    fn is_dir(&self) -> bool { false }
}

impl PathExtensions for PathBuf {}

pub trait Strategy {
    type P: PathExtensions;
    fn get_more(&self, item: &Self::P) -> io::Result<Vec<Self::P>>;
    fn prune(&self, p: &Self::P) -> bool;
}

#[derive(Copy, Clone, Default)]
pub struct Recursive;

impl Strategy for Recursive {
    type P = PathBuf;
    fn get_more(&self, p: &PathBuf) -> io::Result<Vec<PathBuf>> {
        Ok(fs::read_dir(p).unwrap().map(|s| s.unwrap().path()).collect())
    }

    fn prune(&self, _: &PathBuf) -> bool { false }
}

pub struct Subpaths<S: Strategy> {
    stack: Vec<S::P>,
    strategy: S,
}

impl<S: Strategy> Subpaths<S> {
    pub fn new(p: &S::P, strategy: S) -> io::Result<Subpaths<S>> {
        let stack = strategy.get_more(p)?;
        Ok(Subpaths { stack: stack, strategy: strategy })
    }
}

impl<S: Default + Strategy> Subpaths<S> {
    pub fn walk(p: &S::P) -> io::Result<Subpaths<S>> {
        Subpaths::new(p, Default::default())
    }
}

impl<S: Default + Strategy> Default for Subpaths<S> {
    fn default() -> Subpaths<S> {
        Subpaths { stack: Vec::new(), strategy: Default::default() }
    }
}

impl<S: Strategy> Iterator for Subpaths<S> {
    type Item = S::P;
    fn next (&mut self) -> Option<S::P> {
        let mut opt_path = self.stack.pop();
        while opt_path.is_some() && self.strategy.prune(opt_path.as_ref().unwrap()) {
            opt_path = self.stack.pop();
        }
        match opt_path {
            Some(path) => {
                if path.is_dir() {
                    let result = self.strategy.get_more(&path);
                    match result {
                        Ok(dirs) => { self.stack.extend(dirs); },
                        Err(..) => { }
                    }
                }
                Some(path)
            }
            None => None,
        }
    }
}

fn _foo() {
    let _walker: Subpaths<Recursive> = Subpaths::walk(&PathBuf::from("/home")).unwrap();
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("() is not a subtype of ∅")
```

## binding/shadow.rs

```rust
//@ run-pass

#![allow(non_camel_case_types)]
#![allow(dead_code)]
fn foo(c: Vec<isize> ) {
    let a: isize = 5;
    let mut b: Vec<isize> = Vec::new();

    match t::none::<isize> {
        t::some::<isize>(_) => {
            for _i in &c {
                println!("{}", a);
                let a = 17;
                b.push(a);
            }
        }
        _ => { }
    }
}

enum t<T> { none, some(T), }

pub fn main() { let x = 10; let x = x + 20; assert_eq!(x, 30); foo(Vec::new()); }
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("() is not a subtype of ∅")
```

## borrowck/borrow-in-match-with-format-string.rs

```rust
//@ run-pass

fn main() {
    let mut t = Test;
    assert_eq!(t.method1("one"), Ok(1));
    assert_eq!(t.method2("two"), Ok(2));
    assert_eq!(t.test(), Ok(2));
}

struct Test;

impl Test {
    fn method1(&mut self, _arg: &str) -> Result<usize, &str> {
        Ok(1)
    }

    fn method2(self: &mut Test, _arg: &str) -> Result<usize, &str> {
        Ok(2)
    }

    fn test(self: &mut Test) -> Result<usize, &str> {
        let s = format!("abcde");
        let data = match self.method2(&*s) {
            Ok(r) => r,
            Err(e) => return Err(e)
        };
        Ok(data)
    }
}

pub struct GitConnect;

impl GitConnect {
    fn command(self: &mut GitConnect, _s: &str) -> Result<Vec<Vec<u8>>, &str> {
        unimplemented!()
    }

    pub fn git_upload_pack(self: &mut GitConnect) -> Result<String, &str> {
        let c = format!("git-upload-pack");

        let mut out = String::new();
        let data = self.command(&c)?;

        for line in data.iter() {
            out.push_str(&format!("{:?}", line));
        }

        Ok(out)
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("() is not a subtype of ∅")
```

## borrowck/borrowck-field-sensitivity-rpass.rs

```rust
//@ run-pass
#![allow(unused_mut)]
#![allow(unused_variables)]
#![allow(dropping_copy_types)]

struct A { a: isize, b: Box<isize> }
struct B { a: Box<isize>, b: Box<isize> }

fn move_after_copy() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.a);
    drop(x.b);
}

fn move_after_fu_copy() {
    let x = A { a: 1, b: Box::new(2) };
    let _y = A { b: Box::new(3), .. x };
    drop(x.b);
}

fn fu_move_after_copy() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.a);
    let _y = A { a: 3, .. x };
}

fn fu_move_after_fu_copy() {
    let x = A { a: 1, b: Box::new(2) };
    let _y = A { b: Box::new(3), .. x };
    let _z = A { a: 4, .. x };
}

fn copy_after_move() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    drop(x.a);
}

fn copy_after_fu_move() {
    let x = A { a: 1, b: Box::new(2) };
    let y = A { a: 3, .. x };
    drop(x.a);
}

fn fu_copy_after_move() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    let _y = A { b: Box::new(3), .. x };
}

fn fu_copy_after_fu_move() {
    let x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    let _z = A { b: Box::new(3), .. x };
}

fn borrow_after_move() {
    let x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    let p = &x.a;
    drop(*p);
}

fn borrow_after_fu_move() {
    let x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    let p = &x.a;
    drop(*p);
}

fn move_after_borrow() {
    let x = A { a: 1, b: Box::new(2) };
    let p = &x.a;
    drop(x.b);
    drop(*p);
}

fn fu_move_after_borrow() {
    let x = A { a: 1, b: Box::new(2) };
    let p = &x.a;
    let _y = A { a: 3, .. x };
    drop(*p);
}

fn mut_borrow_after_mut_borrow() {
    let mut x = A { a: 1, b: Box::new(2) };
    let p = &mut x.a;
    let q = &mut x.b;
    drop(*p);
    drop(**q);
}

fn move_after_move() {
    let x = B { a: Box::new(1), b: Box::new(2) };
    drop(x.a);
    drop(x.b);
}

fn move_after_fu_move() {
    let x = B { a: Box::new(1), b: Box::new(2) };
    let y = B { a: Box::new(3), .. x };
    drop(x.a);
}

fn fu_move_after_move() {
    let x = B { a: Box::new(1), b: Box::new(2) };
    drop(x.a);
    let z = B { a: Box::new(3), .. x };
    drop(z.b);
}

fn fu_move_after_fu_move() {
    let x = B { a: Box::new(1), b: Box::new(2) };
    let _y = B { b: Box::new(3), .. x };
    let _z = B { a: Box::new(4), .. x };
}

fn copy_after_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x = A { a: 3, b: Box::new(4) };
    drop(*x.b);
}

fn copy_after_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x = A { a: 3, b: Box::new(4) };
    drop(*x.b);
}

fn copy_after_field_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x.b = Box::new(3);
    drop(*x.b);
}

fn copy_after_field_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x.b = Box::new(3);
    drop(*x.b);
}

fn borrow_after_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x = A { a: 3, b: Box::new(4) };
    let p = &x.b;
    drop(**p);
}

fn borrow_after_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x = A { a: 3, b: Box::new(4) };
    let p = &x.b;
    drop(**p);
}

fn borrow_after_field_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x.b = Box::new(3);
    let p = &x.b;
    drop(**p);
}

fn borrow_after_field_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x.b = Box::new(3);
    let p = &x.b;
    drop(**p);
}

fn move_after_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = x.b;
    x = A { a: 3, b: Box::new(4) };
    drop(x.b);
}

fn move_after_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x = A { a: 3, b: Box::new(4) };
    drop(x.b);
}

fn move_after_field_assign_after_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    drop(x.b);
    x.b = Box::new(3);
    drop(x.b);
}

fn move_after_field_assign_after_fu_move() {
    let mut x = A { a: 1, b: Box::new(2) };
    let _y = A { a: 3, .. x };
    x.b = Box::new(3);
    drop(x.b);
}

fn copy_after_assign_after_uninit() {
    let mut x: A;
    x = A { a: 1, b: Box::new(2) };
    drop(x.a);
}

fn borrow_after_assign_after_uninit() {
    let mut x: A;
    x = A { a: 1, b: Box::new(2) };
    let p = &x.a;
    drop(*p);
}

fn move_after_assign_after_uninit() {
    let mut x: A;
    x = A { a: 1, b: Box::new(2) };
    drop(x.b);
}

fn main() {
    move_after_copy();
    move_after_fu_copy();
    fu_move_after_copy();
    fu_move_after_fu_copy();
    copy_after_move();
    copy_after_fu_move();
    fu_copy_after_move();
    fu_copy_after_fu_move();

    borrow_after_move();
    borrow_after_fu_move();
    move_after_borrow();
    fu_move_after_borrow();
    mut_borrow_after_mut_borrow();

    move_after_move();
    move_after_fu_move();
    fu_move_after_move();
    fu_move_after_fu_move();

    copy_after_assign_after_move();
    copy_after_assign_after_fu_move();
    copy_after_field_assign_after_move();
    copy_after_field_assign_after_fu_move();

    borrow_after_assign_after_move();
    borrow_after_assign_after_fu_move();
    borrow_after_field_assign_after_move();
    borrow_after_field_assign_after_fu_move();

    move_after_assign_after_move();
    move_after_assign_after_fu_move();
    move_after_field_assign_after_move();
    move_after_field_assign_after_fu_move();

    copy_after_assign_after_uninit();
    borrow_after_assign_after_uninit();
    move_after_assign_after_uninit();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("∅ is not a subtype of Box<isize, Global>[impl_Allocator_for_Global]")
```

## borrowck/self-field-consume-with-drop-type.rs

```rust
//@ check-pass

struct MyStruct<'a> {
    field: &'a mut (),
    field2: WithDrop
}

struct WithDrop;

impl Drop for WithDrop {
    fn drop(&mut self) {}
}

impl<'a> MyStruct<'a> {
    fn consume(self) -> &'a mut () { self.field }
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot end lifetime 'a which comes from the function signature")
```

## borrowck/tuple-field-move-with-drop-borrow.rs

```rust
//@ check-pass

struct WithDrop;

impl Drop for WithDrop {
    fn drop(&mut self) {}
}

fn consume(x: (&mut (), WithDrop)) -> &mut () { x.0 }

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot end lifetime '_0 which comes from the function signature")
```

## closures/2229_closure_analysis/migrations/insignificant_drop.rs

```rust
//@ run-pass
//@ run-rustfix

#![deny(rust_2021_incompatible_closure_captures)]
#![allow(unused)]

macro_rules! test_insig_dtor_for_type {
    ($t: ty, $disambiguator: ident) => {
        mod $disambiguator {
            use std::collections::*;
            use std::rc::Rc;
            use std::sync::Mutex;

            fn test_for_type(t: $t) {
                let tup = (Mutex::new(0), t);

                let _c = || tup.0;
            }
        }
    };
}

test_insig_dtor_for_type!(i32, prim_i32);
test_insig_dtor_for_type!(Vec<i32>, vec_i32);
test_insig_dtor_for_type!(String, string);
test_insig_dtor_for_type!(Vec<String>, vec_string);
test_insig_dtor_for_type!(HashMap<String, String>, hash_map);
test_insig_dtor_for_type!(BTreeMap<String, i32>, btree_map);
test_insig_dtor_for_type!(LinkedList<String>, linked_list);
test_insig_dtor_for_type!(Rc<i32>, rc_i32);
test_insig_dtor_for_type!(Rc<String>, rc_string);
test_insig_dtor_for_type!(std::vec::IntoIter<String>, vec_into_iter);
test_insig_dtor_for_type!(btree_map::IntoIter<String, String>, btree_map_into_iter);
test_insig_dtor_for_type!(std::array::IntoIter<String, 5>, array_into_iter);

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("∅ is not a subtype of Mutex<i32>")
```

## closures/2229_closure_analysis/run_pass/by_value.rs

```rust
//@ edition:2021
//@ run-pass

#[derive(Debug, Default)]
struct SomeLargeType;
struct MuchLargerType([SomeLargeType; 32]);

fn big_box() {
    let s = MuchLargerType(Default::default());
    let b = Box::new(s);
    let t = (b, 10);

    let c = || {
        let p = t.0.0;
        println!("{} {:?}", t.1, p);
    };

    c();
}

fn main() {
    big_box();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("∅ is not a subtype of [SomeLargeType; 32usize]")
```

## destructuring-assignment/tuple_destructure.rs

```rust
//@ run-pass

fn main() {
    let (mut a, mut b);
    (a, b) = (0, 1);
    assert_eq!((a, b), (0, 1));
    (b, a) = (a, b);
    assert_eq!((a, b), (1, 0));
    (a, .., b) = (1, 2);
    assert_eq!((a, b), (1, 2));
    (.., a) = (1, 2);
    assert_eq!((a, b), (2, 2));
    (..) = (3, 4);
    assert_eq!((a, b), (2, 2));
    (b, ..) = (5, 6, 7);
    assert_eq!(b, 5);
    (a, _) = (8, 9);
    assert_eq!(a, 8);

    let (mut c, mut d);
    (c, d) = ("c".to_owned(), "d".to_owned());
    assert_eq!(c, "c");
    assert_eq!(d, "d");
    (d, c) = (c, d);
    assert_eq!(c, "d");
    assert_eq!(d, "c");

    ((a, b)) = (0, 1);
    assert_eq!((a, b), (0, 1));
    (((a, b)), (c)) = ((2, 3), d);
    assert_eq!((a, b), (2, 3));
    assert_eq!(c, "c");
    ((a, .., b), .., (..)) = ((4, 5), ());
    assert_eq!((a, b), (4, 5));
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("∅ is not a subtype of String")
```

## drop/drop_order_let_chain.rs

```rust
//@ run-pass
//@ compile-flags: -Z validate-mir
//@ edition: 2024

use std::cell::RefCell;
use std::convert::TryInto;

#[derive(Default)]
struct DropOrderCollector(RefCell<Vec<u32>>);

struct LoudDrop<'a>(&'a DropOrderCollector, u32);

impl Drop for LoudDrop<'_> {
    fn drop(&mut self) {
        println!("{}", self.1);
        self.0.0.borrow_mut().push(self.1);
    }
}

impl DropOrderCollector {
    fn option_loud_drop(&self, n: u32) -> Option<LoudDrop<'_>> {
        Some(LoudDrop(self, n))
    }

    fn print(&self, n: u32) {
        println!("{}", n);
        self.0.borrow_mut().push(n)
    }

    fn let_chain(&self) {
        if self.option_loud_drop(1).is_some() // 1
            && self.option_loud_drop(2).is_some() // 2
            && let Some(_d) = self.option_loud_drop(4) { // 4
            self.print(3); // 3
        }

        if self.option_loud_drop(5).is_some() // 1
            && self.option_loud_drop(6).is_some() // 2
            && let None = self.option_loud_drop(7) { // 4
            unreachable!();
        } else {
            self.print(8); // 3
        }

        if self.option_loud_drop(9).is_some() // 1
            && let Some(_d) = self.option_loud_drop(13) // 5
            && self.option_loud_drop(10).is_some() // 2
            && let Some(_e) = self.option_loud_drop(12) { // 4
            self.print(11); // 3
        }

        if let Some(_d) = self.option_loud_drop(18) // 5
            && let Some(_e) = self.option_loud_drop(17) // 4
            && self.option_loud_drop(14).is_some() // 1
            && self.option_loud_drop(15).is_some() { // 2
                self.print(16); // 3
            }

        if self.option_loud_drop(19).is_some() // 1
            && self.option_loud_drop(20).is_some() // 2
            && let Some(_d) = self.option_loud_drop(23) // 5
            && let Some(_e) = self.option_loud_drop(22) { // 4
                self.print(21); // 3
        }
    }

    fn while_(&self) {
        let mut v = self.option_loud_drop(4);
        while let Some(_d) = v
            && self.option_loud_drop(1).is_some()
            && self.option_loud_drop(2).is_some() {
            self.print(3);
            v = None;
        }
    }

    fn assert_sorted(self) {
        assert!(
            self.0
                .into_inner()
                .into_iter()
                .enumerate()
                .all(|(idx, item)| idx + 1 == item.try_into().unwrap())
        );
    }
}

fn main() {
    println!("-- let chain --");
    let collector = DropOrderCollector::default();
    collector.let_chain();
    collector.assert_sorted();

    println!("-- while --");
    let collector = DropOrderCollector::default();
    collector.while_();
    collector.assert_sorted();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("() is not a subtype of ∅")
```

## drop/dropck-eyepatch-manuallydrop.rs

```rust
//@ check-pass
#![feature(dropck_eyepatch)]

use std::mem::ManuallyDrop;

struct S<T>(ManuallyDrop<T>);

unsafe impl<#[may_dangle] T> Drop for S<T> {
    fn drop(&mut self) {}
}

struct NonTrivialDrop<'a>(&'a str);
impl<'a> Drop for NonTrivialDrop<'a> {
    fn drop(&mut self) {}
}

fn main() {
    let s = String::from("string");
    let _t = S(ManuallyDrop::new(NonTrivialDrop(&s)));
    drop(s);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of ManuallyDrop<NonTrivialDrop<'43>>")
```

## dropck/dropck-empty-array.rs

```rust
//@ run-pass

#![allow(dead_code, unused_variables, unused_assignments)]

struct Struct<'s>(&'s str);

impl<'s> Drop for Struct<'s> {
    fn drop(&mut self) {}
}

fn to_array_zero<T>(_: T) -> [T; 0] {
    []
}

pub fn array_zero_in_tuple() {
    let mut x = ([], String::new());
    {
        let s = String::from("temporary");
        let p = Struct(&s);
        x.0 = to_array_zero(p);
    }
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of Struct<'49>")
```

## dropck/issue-24805-dropck-itemless.rs

```rust
//@ run-pass

#![allow(non_camel_case_types)]

#![feature(dropck_eyepatch)]

trait UserDefined { }

impl UserDefined for i32 { }
impl<'a, T> UserDefined for &'a T { }

macro_rules! impl_drop {
    ($Bound:ident, $Id:ident) => {
        struct $Id<T: $Bound>(#[allow(dead_code)] T);
        unsafe impl <#[may_dangle] T: $Bound> Drop for $Id<T> {
            fn drop(&mut self) { }
        }
    }
}

impl_drop!{Send,         D_Send}
impl_drop!{Sized,        D_Sized}

impl_drop!{Sync,         D_Sync}
impl_drop!{UserDefined,  D_UserDefined}

macro_rules! body {
    ($id:ident) => { {
        let (_d, d1);

        d1 = $id(1);
        _d = $id(&d1);

    } }
}

fn f_send() { body!(D_Send) }
fn f_sized() { body!(D_Sized) }
fn f_sync() { body!(D_Sync) }

fn f_userdefined() { body!(D_UserDefined) }

fn main() {
    f_send();
    f_sized();
    f_sync();
    f_userdefined();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of D_Send<&'26 D_Send<i32>[{built_in impl Send for i32}]>[{impl Send for &'_0 T}<'29, D_Send<i32>[{built_in impl Send for i32}]>[{built_in impl Sync for D_Send<i32>[{built_in impl Send for i32}]}]]")
error: borrow checking unexpectedly failed: BorrowCheck("cannot end lifetime '11 required by the current operation")
error: borrow checking unexpectedly failed: BorrowCheck("cannot end lifetime '29 required by the current operation")
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of D_UserDefined<&'26 D_UserDefined<i32>[impl_UserDefined_for_i32]>[{impl UserDefined for &'a T}<'29, D_UserDefined<i32>[impl_UserDefined_for_i32]>]")
```

## dropck/issue-28498-ugeh-with-lifetime-param.rs

```rust
//@ run-pass

#![feature(dropck_eyepatch)]

#[derive(Debug)]
struct ScribbleOnDrop(String);

impl Drop for ScribbleOnDrop {
    fn drop(&mut self) {
        self.0 = format!("DROPPED");
    }
}

struct Foo<'a>(u32, &'a ScribbleOnDrop);

unsafe impl<#[may_dangle] 'a> Drop for Foo<'a> {
    fn drop(&mut self) {
        println!("Dropping Foo({}, _)", self.0);
    }
}

fn main() {
    let (last_dropped, foo0);
    let (foo1, first_dropped);

    last_dropped = ScribbleOnDrop(format!("last"));
    first_dropped = ScribbleOnDrop(format!("first"));
    foo0 = Foo(0, &last_dropped);
    foo1 = Foo(1, &first_dropped);

    println!("foo0.1: {:?} foo1.1: {:?}", foo0.1, foo1.1);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of Foo<'175>")
```

## dropck/issue-28498-ugeh-with-trait-bound.rs

```rust
//@ run-pass

#![feature(dropck_eyepatch)]

use std::fmt;

#[derive(Debug)]
struct ScribbleOnDrop(String);

impl Drop for ScribbleOnDrop {
    fn drop(&mut self) {
        self.0 = format!("DROPPED");
    }
}

struct Foo<T: fmt::Debug>(u32, T);

unsafe impl<#[may_dangle] T: fmt::Debug> Drop for Foo<T> {
    fn drop(&mut self) {
        println!("Dropping Foo({}, _)", self.0);
    }
}

fn main() {
    let (last_dropped, foo0);
    let (foo1, first_dropped);

    last_dropped = ScribbleOnDrop(format!("last"));
    first_dropped = ScribbleOnDrop(format!("first"));
    foo0 = Foo(0, &last_dropped);
    foo1 = Foo(1, &first_dropped);

    println!("foo0.1: {:?} foo1.1: {:?}", foo0.1, foo1.1);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of Foo<&'212 ScribbleOnDrop>[{impl Debug for &'_0 T}<'215, ScribbleOnDrop>[impl_Debug_for_ScribbleOnDrop]]")
```

## dropck/issue-54943-1.rs

```rust
//@ check-pass

fn foo<T>(_t: T) {
}

fn main() {
    struct A<'a, B: 'a>(&'a B);
    let (a1, a2): (String, A<_>) = (String::from("auto"), A(&"this"));
    foo((a1, a2));
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("∅ is not a subtype of String")
```

## for-loop-while/break.rs

```rust
//@ run-pass

pub fn main() {
    let mut i = 0;
    while i < 20 { i += 1; if i == 10 { break; } }
    assert_eq!(i, 10);
    loop { i += 1; if i == 20 { break; } }
    assert_eq!(i, 20);
    let xs = [1, 2, 3, 4, 5, 6];
    for x in &xs {
        if *x == 3 { break; } assert!(*x <= 3);
    }
    i = 0;
    while i < 10 { i += 1; if i % 2 == 0 { continue; } assert!(i % 2 != 0); }
    i = 0;
    loop {
        i += 1; if i % 2 == 0 { continue; } assert!(i % 2 != 0);
        if i >= 10 { break; }
    }
    let ys = vec![1, 2, 3, 4, 5, 6];
    for x in &ys {
        if *x % 2 == 0 { continue; }
        assert!(*x % 2 != 0);
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("() is not a subtype of ∅")
```

## for-loop-while/for-loop-panic.rs

```rust
//@ run-pass

pub fn main() { let x: Vec<isize> = Vec::new(); for _ in &x { panic!("moop"); } }
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of Iter<'53, isize>")
```

## for-loop-while/foreach-external-iterators-hashmap-break-restart.rs

```rust
//@ run-pass

use std::collections::HashMap;

pub fn main() {
    let mut h = HashMap::new();
    let kvs = [(1, 10), (2, 20), (3, 30)];
    for &(k,v) in &kvs {
        h.insert(k,v);
    }
    let mut x = 0;
    let mut y = 0;

    let mut i = h.iter();

    for (&k,&v) in i.by_ref() {
        x += k;
        y += v;
        break;
    }

    for (&k,&v) in i {
        x += k;
        y += v;
    }

    assert_eq!(x, 6);
    assert_eq!(y, 60);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("() is not a subtype of ∅")
```

## liveness/var-defined-after-early-return.rs

```rust
//@ run-pass

#![allow(unused_must_use)]
use std::slice::Iter;
use std::io::{Error, ErrorKind, Result};
use std::vec::*;

fn foo(it: &mut Iter<u8>) -> Result<u8> {
    Ok(*it.next().unwrap())
}

fn bar() -> Result<u8> {
    let data: Vec<u8> = Vec::new();

    if true {
        return Err(Error::new(ErrorKind::NotFound, "msg"));
    }

    let mut it = data.iter();
    foo(&mut it)
}

fn main() {
    bar();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of Iter<'96, u8>")
```

## moves/match-move-same-binding-15571.rs

```rust
//@ run-pass

fn match_on_local() {
    let mut foo: Option<Box<_>> = Some(Box::new(5));
    match foo {
        None => {},
        Some(x) => {
            foo = Some(x);
        }
    }
    println!("'{}'", foo.unwrap());
}

fn match_on_arg(mut foo: Option<Box<i32>>) {
    match foo {
        None => {}
        Some(x) => {
            foo = Some(x);
        }
    }
    println!("'{}'", foo.unwrap());
}

fn match_on_binding() {
    match Some(Box::new(7)) {
        mut foo => {
            match foo {
                None => {},
                Some(x) => {
                    foo = Some(x);
                }
            }
            println!("'{}'", foo.unwrap());
        }
    }
}

fn match_on_upvar() {
    let mut foo: Option<Box<_>> = Some(Box::new(8));
    let f = move|| {
        match foo {
            None => {},
            Some(x) => {
                foo = Some(x);
            }
        }
        println!("'{}'", foo.unwrap());
    };
    f();
}

fn main() {
    match_on_local();
    match_on_arg(Some(Box::new(6)));
    match_on_binding();
    match_on_upvar();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot project a moved-out value")
```

## nll/drop-may-dangle.rs

```rust
//@ check-pass

#![allow(warnings)]
#![feature(dropck_eyepatch)]

fn use_x(_: usize) -> bool { true }

fn main() {
    let mut v = [1, 2, 3];
    let p: WrapMayDangle<& /* R4 */ usize> = WrapMayDangle { value: &v[0] };
    if true {
        use_x(*p.value);
    } else {
        v[0] += 1;
        use_x(22);
    }

    v[0] += 1;
}

struct WrapMayDangle<T> {
    value: T
}

unsafe impl<#[may_dangle] T> Drop for WrapMayDangle<T> {
    fn drop(&mut self) { }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("⊥ is not a subtype of &'21 usize")
```

## nll/issue-45696-long-live-borrows-in-boxes.rs

```rust
//@ run-pass

fn return_borrow_from_dropped_box_1(x: Box<&mut u32>) -> &mut u32 { &mut **x }

fn return_borrow_from_dropped_box_2(x: Box<&mut u32>) -> &mut u32 { *x }

type BoxedTup<'a, 'b> = Box<(&'a mut u32, &'b mut u32)>;

fn return_borrow_of_field_from_dropped_box_1<'a>(x: BoxedTup<'a, '_>) -> &'a mut u32 {
    &mut *x.0
}

fn return_borrow_of_field_from_dropped_box_2<'a>(x: BoxedTup<'a, '_>) -> &'a mut u32 {
    x.0
}

fn return_borrow_from_dropped_tupled_box_1<'a>(x: (BoxedTup<'a, '_>, &mut u32)) -> &'a mut u32 {
    &mut *(x.0).0
}

fn return_borrow_from_dropped_tupled_box_2<'a>(x: (BoxedTup<'a, '_>, &mut u32)) -> &'a mut u32 {
    (x.0).0
}

fn basic_tests() {
    let mut x = 2;
    let mut y = 3;
    let mut z = 4;
    *return_borrow_from_dropped_box_1(Box::new(&mut x)) += 10;
    assert_eq!((x, y, z), (12, 3, 4));
    *return_borrow_from_dropped_box_2(Box::new(&mut x)) += 10;
    assert_eq!((x, y, z), (22, 3, 4));
    *return_borrow_of_field_from_dropped_box_1(Box::new((&mut x, &mut y))) += 10;
    assert_eq!((x, y, z), (32, 3, 4));
    *return_borrow_of_field_from_dropped_box_2(Box::new((&mut x, &mut y))) += 10;
    assert_eq!((x, y, z), (42, 3, 4));
    *return_borrow_from_dropped_tupled_box_1((Box::new((&mut x, &mut y)), &mut z)) += 10;
    assert_eq!((x, y, z), (52, 3, 4));
    *return_borrow_from_dropped_tupled_box_2((Box::new((&mut x, &mut y)), &mut z)) += 10;
    assert_eq!((x, y, z), (62, 3, 4));
}

struct Scribble<'a>(&'a mut u32);

impl<'a> Drop for Scribble<'a> { fn drop(&mut self) { *self.0 = 42; } }

fn borrowed_scribble<'a>(s: &'a mut Scribble) -> &'a mut u32 {
    &mut *s.0
}

fn boxed_borrowed_scribble<'a>(s: Box<&'a mut Scribble>) -> &'a mut u32 {
    &mut *(*s).0
}

fn boxed_boxed_borrowed_scribble<'a>(s: Box<Box<&'a mut Scribble>>) -> &'a mut u32 {
    &mut *(**s).0
}

fn scribbling_tests() {
    let mut x = 1;
    {
        let mut long_lived = Scribble(&mut x);
        *borrowed_scribble(&mut long_lived) += 10;
        assert_eq!(*long_lived.0, 11);
    }
    assert_eq!(x, 42);
    x = 1;
    {
        let mut long_lived = Scribble(&mut x);
        *boxed_borrowed_scribble(Box::new(&mut long_lived)) += 10;
        assert_eq!(*long_lived.0, 11);
    }
    assert_eq!(x, 42);
    x = 1;
    {
        let mut long_lived = Scribble(&mut x);
        *boxed_boxed_borrowed_scribble(Box::new(Box::new(&mut long_lived))) += 10;
        assert_eq!(*long_lived.0, 11);
    }
    assert_eq!(x, 42);
}

fn main() {
    basic_tests();
    scribbling_tests();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot end lifetime '_0 which comes from the function signature")
error: borrow checking unexpectedly failed: BorrowCheck("cannot end lifetime 'a which comes from the function signature")
```

## or-patterns/if-let-while-let.rs

```rust
//@ run-pass

fn main() {
    let mut opt = Some(3);
    let mut w = Vec::new();
    while let Some(ref mut val @ (3 | 4 | 6)) = opt {
        w.push(*val);
        *val += 1;
    }
    assert_eq!(w, [3, 4]);
    if let &(None | Some(6 | 7)) = &opt {
        unreachable!();
    }
    if let Some(x @ (4 | 5 | 6)) = opt {
        assert_eq!(x, 5);
    } else {
        unreachable!();
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("() is not a subtype of ∅")
```

## associated-types/associated-type-projection-alias-in-field.rs

```rust
//@ check-pass
#![allow(type_alias_bounds)]

use std::marker::PhantomData;

pub struct Handle<T, I>(T, I);

impl<T, I> Handle<T, I> {
    pub fn get_info(&self) -> &I {
        let Handle(_, ref info) = *self;
        info
    }
}

pub struct BufferHandle<D: Device, T> {
    raw: RawBufferHandle<D>,
    _marker: PhantomData<T>,
}

impl<D: Device, T> BufferHandle<D, T> {
    pub fn get_info(&self) -> &String {
        self.raw.get_info()
    }
}

pub type RawBufferHandle<D: Device> = Handle<<D as Device>::Buffer, String>;

pub trait Device {
    type Buffer;
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation TraitClause0::Buffer: '_0")
```

## associated-types/cache/project-fn-ret-contravariant.rs (oneuse)

```rust
#![feature(unboxed_closures)]

//@ revisions: ok oneuse transmute krisskross
//@[ok] check-pass
//@[oneuse] check-pass

#![allow(dead_code, unused_variables)]

fn foo<'a>() -> &'a u32 { loop { } }

fn bar<T>(t: T, x: T::Output) -> T::Output
    where T: FnOnce<()>
{
    t()
}

#[cfg(ok)] // two instantiations: OK
fn baz<'a,'b>(x: &'a u32, y: &'b u32) -> (&'a u32, &'b u32) {
    let a = bar(foo, x);
    let b = bar(foo, y);
    (a, b)
}

#[cfg(oneuse)] // one instantiation: OK (surprisingly)
fn baz<'a,'b>(x: &'a u32, y: &'b u32) -> (&'a u32, &'b u32) {
    let f /* : fn() -> &'static u32 */ = foo; // <-- inferred type annotated
    let a = bar(f, x); // this is considered ok because fn args are contravariant...
    let b = bar(f, y); // ...and hence we infer T to distinct values in each call.
    (a, b)
}

#[cfg(transmute)] // one instantiations: BAD
fn baz<'a,'b>(x: &'a u32) -> &'static u32 {
   bar(foo, x) //[transmute]~ ERROR lifetime may not live long enough
}

#[cfg(krisskross)] // two instantiations, mixing and matching: BAD
fn transmute<'a,'b>(x: &'a u32, y: &'b u32) -> (&'a u32, &'b u32) {
   let a = bar(foo, y);
   let b = bar(foo, x);
   (a, b) //[krisskross]~ ERROR lifetime may not live long enough
}

fn main() { }
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation 'a: 'b")
```

## borrowck/implied-bound-from-impl-header.rs (current, next)

```rust
//@ check-pass
//@ revisions: current next
//@ ignore-compare-mode-next-solver (explicit revisions)
//@[next] compile-flags: -Znext-solver

trait Ref<'a> {
    type Assoc;
}
impl<'a, T> Ref<'a> for T where T: 'a {
    type Assoc = &'a T;
}

fn outlives<'a, T: 'a>() {}

trait Trait<'a, T> {
    fn test();
}

impl<'a, T> Trait<'a, T> for <T as Ref<'a>>::Assoc {
    fn test() {
        outlives::<'a, T>();
    }
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation T: 'a")
```

## closures/issue-102089-multiple-opaque-cast.rs

```rust
//@ edition:2021
//@ check-pass

pub struct Example<'a, T> {
  a: T,
  b: &'a T,
}

impl<'a, T> Example<'a, T> {
  pub fn error_trying_to_destructure_self_in_closure(self) {
    let closure = || {
      let Self { a, b } = self;
    };
  }
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation T: 'a")
```

## closures/region-obligations-closure-and-projection.rs

```rust
//@ run-pass
use std::iter::{Fuse, Cloned};
use std::slice::Iter;

struct Foo<'a, T: 'a>(#[allow(dead_code)] &'a T);
impl<'a, T: 'a> Copy for Foo<'a, T> {}
impl<'a, T: 'a> Clone for Foo<'a, T> {
    fn clone(&self) -> Self { *self }
}

fn copy_ex() {
    let s = 2;
    let k1 = || s;
    let upvar = Foo(&k1);
    let k = || upvar;
    k();
}

fn main() {
    let _f: *mut <Fuse<Cloned<Iter<u8>>> as Iterator>::Item = std::ptr::null_mut();

    copy_ex();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation region_obligations_closure_and_projection::copy_ex::{closure}<'_4>: '_0")
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation '_4: '_3")
```

## generic-associated-types/issue-81487.rs

```rust
//@ build-pass

trait Trait {
    type Ref<'a>;
}

impl Trait for () {
    type Ref<'a> = &'a i8;
}

struct RefRef<'a, T: Trait>(&'a <T as Trait>::Ref<'a>);

fn wrap<'a, T: Trait>(reff: &'a <T as Trait>::Ref<'a>) -> RefRef<'a, T> {
    RefRef(reff)
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation TraitClause0::Ref<'11>: 'a")
```

## generic-associated-types/issue-87748.rs

```rust
//@ check-pass

trait MyTrait {
    type Assoc<'a, 'b> where 'b: 'a;
    fn do_sth(arg: Self::Assoc<'_, '_>);
    fn do_sth2(arg: Self::Assoc<'_, '_>) {}
}

struct Foo;

impl MyTrait for Foo {
    type Assoc<'a, 'b> = u32 where 'b: 'a;

    fn do_sth(_: u32) {}
    fn do_sth2(_: Self::Assoc<'static, 'static>) {}
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation '_1: '_0")
```

## lifetimes/issue-70917-lifetimes-in-fn-def.rs

```rust
//@ check-pass

fn assert_static<T: 'static>(_: T) {}

fn capture_lifetime<'a: 'a>() {}

fn test_lifetime<'a>() {
    assert_static(capture_lifetime::<'a>);
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation 'a: 'static")
```

## nll/closure-requirements/type-test-subject-non-trivial-region.rs

```rust
//@ check-pass

trait Trait {
    type Item<'a>: 'a;
}

fn assert_static<T: 'static>(_: T) {}
fn relate<T>(_: T, _: T) {}

fn test_args<I: Trait>() {
    let closure = |a, b| {
        relate(&a, b);
        assert_static(a);
    };
    closure(None::<I::Item<'_>>, &None::<I::Item<'_>>);
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation I: 'static")
```

## nll/closure-requirements/type-test-subject-unnamed-region.rs

```rust
//@ check-pass

trait Trait {
    type Item<'a>: 'a;
}

fn assert_static<T: 'static>(_: T) {}

fn test_args<I: Trait>() {
    let closure = |a, _b| assert_static(a);

    closure(None::<I::Item<'_>>, &None::<I::Item<'_>>);
}

fn test_upvars<I: Trait>() {
    let upvars = (None::<I::Item<'_>>, &None::<I::Item<'_>>);
    let _closure = || {
        let (a, _b) = upvars;
        assert_static(a);
    };
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation I: 'static")
```

## nll/issue-53119.rs (current, next)

```rust
//@ check-pass
//@ revisions: current next
//@ ignore-compare-mode-next-solver (explicit revisions)
//@[next] compile-flags: -Znext-solver

use std::ops::Deref;

pub struct TypeFieldIterator<'a, T: 'a> {
    _t: &'a T,
}

pub struct Type<Id, T> {
    _types: Vec<(Id, T)>,
}

impl<'a, Id: 'a, T> Iterator for TypeFieldIterator<'a, T>
where T: Deref<Target = Type<Id, T>> {
    type Item = &'a (Id, T);

    fn next(&mut self) -> Option<&'a (Id, T)> {
        || self.next();
        None
    }
}

fn main() { }
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation Id: '_3")
```

## nll/ty-outlives/projection-body.rs

```rust
//@ check-pass

#![allow(dropping_references)]

trait MyTrait<'a> {
    type Output;
}

fn foo1<T>()
where
    for<'x> T: MyTrait<'x>,
{
    let x = bar::<T::Output>();
    drop(x);
}

fn bar<'a, T>() -> &'a ()
where
    T: 'a,
{
    &()
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation T: 'static")
```

## nll/ty-outlives/projection-where-clause-env.rs

```rust
//@ check-pass

trait MyTrait<'a> {
    type Output;
}

fn foo<'a, T>() -> &'a ()
where
    T: MyTrait<'a>,
    <T as MyTrait<'a>>::Output: 'a,
{
    bar::<T::Output>()
}

fn bar<'a, T>() -> &'a ()
where
    T: 'a,
{
    &()
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation T: 'static")
```

## nll/ty-outlives/projection-where-clause-trait.rs

```rust
//@ check-pass

trait MyTrait<'a> {
    type Output: 'a;
}

fn foo<'a, T>() -> &'a ()
where
    T: MyTrait<'a>,
{
    bar::<T::Output>()
}

fn bar<'a, T>() -> &'a ()
where
    T: 'a,
{
    &()
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation TraitClause0::Output: 'a")
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation T: 'static")
```

## nll/user-annotations/type-annotation-with-hrtb.rs

```rust
//@ check-pass

pub trait Trait<T> {
    const S: &'static str;
}

impl<T> Trait<()> for T
where
    T: for<'a> Trait<&'a ()>,
{
    const S: &'static str = T::S;
}

impl<'a, T> Trait<()> for (T,)
where
    T: Trait<&'a ()>,
{
    const S: &'static str = T::S;
}

impl<T> Trait<()> for [T; 1]
where
    T: Trait<for<'a> fn(&'a ())>,
{
    const S: &'static str = T::S;
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation 'a: 'static")
```

## regions/regions-implied-bounds-projection-gap-2.rs

```rust
//@ check-pass
#![allow(dead_code)]
#![allow(unused_variables)]

trait Trait1<'x> {
    type Foo;
}

fn wf<T>() { }

fn func<'x, T:Trait1<'x>>(t: &'x T)
{
    wf::<&'x T::Foo>();
}

fn main() { }
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation TraitClause0::Foo: 'x")
```

## regions/regions-issue-22246.rs

```rust
//@ run-pass
#![allow(unused_imports)]

#![allow(dead_code)]

use std::ops::Deref;

pub trait ToOwned: Sized {
    type Owned: Borrow<Self>;
    fn to_owned(&self) -> Self::Owned;
}

pub trait Borrow<Borrowed> {
    fn borrow(&self) -> &Borrowed;
}

pub struct Foo<B:ToOwned> {
    owned: B::Owned
}

fn foo<B:ToOwned>(this: &Foo<B>) -> &B {
    this.owned.borrow()
}

fn main() { }
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("undeclared outlives relation TraitClause0::Owned: '_0")
```

## binding/empty-types-in-patterns.rs

```rust
//@ run-pass
//@ edition: 2024

#![feature(exhaustive_patterns)]
#![allow(unreachable_patterns)]
#![allow(unreachable_code)]
#![allow(unused_variables)]

#[allow(dead_code)]
fn foo(z: !) {
    let x: Result<!, !> = Ok(z);

    let Ok(_y) = x;
    let Err(_y) = x;

    let x = [z; 1];

    match x {};
    match x {
        [q] => q,
    };
}

fn bar(nevers: &[!]) {
    match nevers {
        &[] => (),
    };

    match nevers {
        &[] => (),
        &[_] => (),
        &[_, _, _, ..] => (),
    };
}

fn main() {
    let x: Result<u32, !> = Ok(123);
    let Ok(y) = x;

    assert_eq!(123, y);

    match x {
        Ok(y) => y,
    };

    match x {
        Ok(y) => y,
        Err(e) => match e {},
    };

    let x: Result<u32, &!> = Ok(123);
    match x {
        Ok(y) => y,
        Err(_) => unimplemented!(),
    };

    bar(&[]);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## binding/exhaustive-bool-match-sanity.rs

```rust
//@ run-pass

fn foo(x: bool, y: bool) -> u32 {
    match (x, y) {
        (false, _) => 0,
        (_, false) => 1,
        (true, true) => 2
    }
}

fn main() {
    assert_eq!(foo(false, true), 0);
    assert_eq!(foo(false, false), 0);
    assert_eq!(foo(true, false), 1);
    assert_eq!(foo(true, true), 2);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## binding/match-vec-alternatives.rs

```rust
//@ run-pass

fn match_vecs<'a, T>(l1: &'a [T], l2: &'a [T]) -> &'static str {
    match (l1, l2) {
        (&[], &[]) => "both empty",
        (&[], &[..]) | (&[..], &[]) => "one empty",
        (&[..], &[..]) => "both non-empty"
    }
}

fn match_vecs_cons<'a, T>(l1: &'a [T], l2: &'a [T]) -> &'static str {
    match (l1, l2) {
        (&[], &[]) => "both empty",
        (&[], &[_, ..]) | (&[_, ..], &[]) => "one empty",
        (&[_, ..], &[_, ..]) => "both non-empty"
    }
}

fn match_vecs_snoc<'a, T>(l1: &'a [T], l2: &'a [T]) -> &'static str {
    match (l1, l2) {
        (&[], &[]) => "both empty",
        (&[], &[.., _]) | (&[.., _], &[]) => "one empty",
        (&[.., _], &[.., _]) => "both non-empty"
    }
}

fn match_nested_vecs_cons<'a, T>(l1: Option<&'a [T]>, l2: Result<&'a [T], ()>) -> &'static str {
    match (l1, l2) {
        (Some(&[]), Ok(&[])) => "Some(empty), Ok(empty)",
        (Some(&[_, ..]), Ok(_)) | (Some(&[_, ..]), Err(())) => "Some(non-empty), any",
        (None, Ok(&[])) | (None, Err(())) | (None, Ok(&[_])) => "None, Ok(less than one element)",
        (None, Ok(&[_, _, ..])) => "None, Ok(at least two elements)",
        _ => "other"
    }
}

fn match_nested_vecs_snoc<'a, T>(l1: Option<&'a [T]>, l2: Result<&'a [T], ()>) -> &'static str {
    match (l1, l2) {
        (Some(&[]), Ok(&[])) => "Some(empty), Ok(empty)",
        (Some(&[.., _]), Ok(_)) | (Some(&[.., _]), Err(())) => "Some(non-empty), any",
        (None, Ok(&[])) | (None, Err(())) | (None, Ok(&[_])) => "None, Ok(less than one element)",
        (None, Ok(&[.., _, _])) => "None, Ok(at least two elements)",
        _ => "other"
    }
}

fn main() {
    assert_eq!(match_vecs(&[1, 2], &[2, 3]), "both non-empty");
    assert_eq!(match_vecs(&[], &[1, 2, 3, 4]), "one empty");
    assert_eq!(match_vecs::<usize>(&[], &[]), "both empty");
    assert_eq!(match_vecs(&[1, 2, 3], &[]), "one empty");

    assert_eq!(match_vecs_cons(&[1, 2], &[2, 3]), "both non-empty");
    assert_eq!(match_vecs_cons(&[], &[1, 2, 3, 4]), "one empty");
    assert_eq!(match_vecs_cons::<usize>(&[], &[]), "both empty");
    assert_eq!(match_vecs_cons(&[1, 2, 3], &[]), "one empty");

    assert_eq!(match_vecs_snoc(&[1, 2], &[2, 3]), "both non-empty");
    assert_eq!(match_vecs_snoc(&[], &[1, 2, 3, 4]), "one empty");
    assert_eq!(match_vecs_snoc::<usize>(&[], &[]), "both empty");
    assert_eq!(match_vecs_snoc(&[1, 2, 3], &[]), "one empty");

    assert_eq!(match_nested_vecs_cons(None, Ok::<&[_], ()>(&[4_usize, 2_usize])),
               "None, Ok(at least two elements)");
    assert_eq!(match_nested_vecs_cons::<usize>(None, Err(())), "None, Ok(less than one element)");
    assert_eq!(match_nested_vecs_cons::<bool>(Some::<&[_]>(&[]), Ok::<&[_], ()>(&[])),
               "Some(empty), Ok(empty)");
    assert_eq!(match_nested_vecs_cons(Some::<&[_]>(&[1]), Err(())), "Some(non-empty), any");
    assert_eq!(match_nested_vecs_cons(Some::<&[_]>(&[(42, ())]), Ok::<&[_], ()>(&[(1, ())])),
               "Some(non-empty), any");

    assert_eq!(match_nested_vecs_snoc(None, Ok::<&[_], ()>(&[4_usize, 2_usize])),
               "None, Ok(at least two elements)");
    assert_eq!(match_nested_vecs_snoc::<usize>(None, Err(())), "None, Ok(less than one element)");
    assert_eq!(match_nested_vecs_snoc::<bool>(Some::<&[_]>(&[]), Ok::<&[_], ()>(&[])),
               "Some(empty), Ok(empty)");
    assert_eq!(match_nested_vecs_snoc(Some::<&[_]>(&[1]), Err(())), "Some(non-empty), any");
    assert_eq!(match_nested_vecs_snoc(Some::<&[_]>(&[(42, ())]), Ok::<&[_], ()>(&[(1, ())])),
               "Some(non-empty), any");
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## closures/or-patterns-issue-137467.rs

```rust
//@ edition:2024
//@ check-pass

const X: u32 = 0;

fn match_literal(x: (u32, u32, u32)) {
    let _ = || {
        let ((0, a, _) | (_, _, a)) = x;
        a
    };
}

fn match_range(x: (u32, u32, u32)) {
    let _ = || {
        let ((0..5, a, _) | (_, _, a)) = x;
        a
    };
}

fn match_const(x: (u32, u32, u32)) {
    let _ = || {
        let ((X, a, _) | (_, _, a)) = x;
        a
    };
}

fn without_bindings(x: u32) {
    let _ = || {
        let (0 | _) = x;
    };
}

enum Choice { A, B }

fn match_unit_variant(x: (Choice, u32, u32)) {
    let _ = || {
        let ((Choice::A, a, _) | (Choice::B, _, a)) = x;
        a
    };
}

enum TEnum {
    A(u32),
    B(u32),
}

enum SEnum {
    A { a: u32 },
    B { a: u32 },
}

fn match_tuple_enum(x: TEnum) {
    let _ = || {
        let (TEnum::A(a) | TEnum::B(a)) = x;
        a
    };
}

fn match_struct_enum(x: SEnum) {
    let _ = || {
        let (SEnum::A { a } | SEnum::B { a }) = x;
        a
    };
}

enum TSingle {
    A(u32, u32),
}

enum SSingle {
    A { a: u32, b: u32 },
}

struct TStruct(u32, u32);
struct SStruct { a: u32, b: u32 }

fn match_slice(x: (&[u32], u32, u32)) {
    let _ = || {
        let (([], a, _) | ([_, ..], _, a)) = x;
        a
    };
}

enum Camera {
    Normal { base_transform: i32 },
    Volume { transform: i32 },
}

fn draw_ui(camera: &mut Camera) {
    || {
        let (Camera::Normal {
            base_transform: _transform,
        }
        | Camera::Volume {
            transform: _transform,
        }) = camera;
    };
}

fn draw_ui2(camera: &mut Camera) {
    || {
        let (Camera::Normal {
            base_transform: _,
        }
        | Camera::Volume {
            transform: _,
        }) = camera;
    };
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## coercion/fake-sized-ptr-cast.rs

```rust
//@ check-pass

trait Trait<T> {}

fn func<'a>(x: *const (dyn Trait<()> + 'a))
where
    dyn Trait<u8> + 'a: Sized,
{
    let _x: *const dyn Trait<u8> = x as _;
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## drop/drop-order-comparisons-let-chains.rs

```rust
//@ edition: 2024
//@ run-pass

fn t_if_let_chains_then() {
    let e = Events::new();
    _ = if e.ok(1).is_ok()
        && let true = e.ok(9).is_ok()
        && let Ok(_v) = e.ok(8)
        && let Ok(_) = e.ok(7)
        && let Ok(_) = e.ok(6).as_ref()
        && e.ok(2).is_ok()
        && let Ok(_v) = e.ok(5)
        && let Ok(_) = e.ok(4).as_ref() {
            e.mark(3);
        };
    e.assert(9);
}

fn t_guard_if_let_chains_then() {
    let e = Events::new();
    _ = match () {
        () if e.ok(1).is_ok()
            && let true = e.ok(9).is_ok()
            && let Ok(_v) = e.ok(8)
            && let Ok(_) = e.ok(7)
            && let Ok(_) = e.ok(6).as_ref()
            && e.ok(2).is_ok()
            && let Ok(_v) = e.ok(5)
            && let Ok(_) = e.ok(4).as_ref() => {
                e.mark(3);
            }
        _ => {}
    };
    e.assert(9);
}

fn t_if_let_chains_then_else() {
    let e = Events::new();
    _ = if e.ok(1).is_ok()
        && let true = e.ok(8).is_ok()
        && let Ok(_v) = e.ok(7)
        && let Ok(_) = e.ok(6)
        && let Ok(_) = e.ok(5).as_ref()
        && e.ok(2).is_ok()
        && let Ok(_v) = e.ok(4)
        && let Ok(_) = e.err(3) {} else {
            e.mark(9);
        };
    e.assert(9);
}

fn t_guard_if_let_chains_then_else() {
    let e = Events::new();
    _ = match () {
       () if e.ok(1).is_ok()
            && let true = e.ok(8).is_ok()
            && let Ok(_v) = e.ok(7)
            && let Ok(_) = e.ok(6)
            && let Ok(_) = e.ok(5).as_ref()
            && e.ok(2).is_ok()
            && let Ok(_v) = e.ok(4)
            && let Ok(_) = e.err(3) => {}
        _ => {
            e.mark(9);
        }
    };
    e.assert(9);
}

fn main() {
    t_if_let_chains_then();
    t_guard_if_let_chains_then();
    t_if_let_chains_then_else();
    t_guard_if_let_chains_then_else();
}

use core::cell::RefCell;
use std::collections::HashSet;

struct Events(RefCell<Option<Vec<u64>>>);

impl Events {
    const fn new() -> Self {
        Self(RefCell::new(Some(Vec::new())))
    }
    #[track_caller]
    fn assert(&self, max: u64) {
        let buf = &self.0;
        let v1 = buf.borrow().as_ref().unwrap().clone();
        let mut v2 = buf.borrow().as_ref().unwrap().clone();
        *buf.borrow_mut() = None;
        v2.sort();
        let uniq_len = v2.iter().collect::<HashSet<_>>().len();
        assert_eq!(v1, v2);
        assert_eq!(v2.len(), uniq_len);
        assert_eq!(max, uniq_len as u64);
        assert_eq!(v2.last().unwrap(), &max);
    }
    fn ok(&self, m: u64) -> Result<LogDrop<'_>, LogDrop<'_>> {
        Ok(LogDrop(self, m))
    }
    fn err(&self, m: u64) -> Result<LogDrop<'_>, LogDrop<'_>> {
        Err(LogDrop(self, m))
    }
    fn mark(&self, m: u64) {
        self.0.borrow_mut().as_mut().unwrap().push(m);
    }
}

impl Drop for Events {
    fn drop(&mut self) {
        if self.0.borrow().is_some() {
            panic!("failed to call `Events::assert()`");
        }
    }
}

struct LogDrop<'b>(&'b Events, u64);

impl<'b> Drop for LogDrop<'b> {
    fn drop(&mut self) {
        self.0.mark(self.1);
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot read an uninitialized discriminant")
```

## drop/drop-uninhabited-enum.rs

```rust
//@ run-pass
#![allow(dead_code)]
#![allow(unused_variables)]

enum Foo { }

impl Drop for Foo {
    fn drop(&mut self) { }
}

fn foo(x: Foo) { }

fn main() { }
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## drop/issue-100276.rs

```rust
//@ check-pass
//@ compile-flags: -Z lint-mir -Z validate-mir
//@ edition: 2024

fn let_chains(entry: std::io::Result<std::fs::DirEntry>) {
    if let Ok(entry) = entry
        && let Some(s) = entry.file_name().to_str()
        && s.contains("")
    {}
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot read an uninitialized discriminant")
```

## drop/issue-90752-raw-ptr-shenanigans.rs

```rust
//@ run-pass

use std::cell::RefCell;

struct S<'a>(i32, &'a RefCell<Vec<i32>>);

impl<'a> Drop for S<'a> {
    fn drop(&mut self) {
        self.1.borrow_mut().push(self.0);
    }
}

fn test(drops: &RefCell<Vec<i32>>) {
    let mut foo = None;
    let pfoo: *mut _ = &mut foo;

    match foo {
        None => (),
        _ => return,
    }

    unsafe { *pfoo = Some((S(0, drops), S(1, drops))); }

    match foo {
        Some((_x, _)) => {}
        _ => {}
    }
}

fn main() {
    let drops = RefCell::new(Vec::new());
    test(&drops);

    assert_eq!(*drops.borrow(), &[0]);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("Option<(S<'0>, S<'1>)> is not a subtype of Option<(S<'28>, S<'29>)>::None { .. }")
```

## drop/issue-90752.rs

```rust
//@ run-pass

use std::cell::RefCell;

struct S<'a>(i32, &'a RefCell<Vec<i32>>);

impl<'a> Drop for S<'a> {
    fn drop(&mut self) {
        self.1.borrow_mut().push(self.0);
    }
}

fn test(drops: &RefCell<Vec<i32>>) {
    let mut foo = None;
    match foo {
        None => (),
        _ => return,
    }

    *(&mut foo) = Some((S(0, drops), S(1, drops))); // Both S(0) and S(1) should be dropped

    match foo {
        Some((_x, _)) => {}
        _ => {}
    }
}

fn main() {
    let drops = RefCell::new(Vec::new());
    test(&drops);
    assert_eq!(*drops.borrow(), &[0, 1]);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot read an uninitialized discriminant")
```

## late-bound-lifetimes/predicate-is-global.rs

```rust
//@ check-pass

trait Foo {
    type Assoc;

    fn do_it(_: &Self::Assoc)
    where
        for<'a> Self: Baz<'a>;
}

trait Baz<'a>: Foo {}

impl Foo for () {
    type Assoc = Inherent;

    fn do_it(x: &Self::Assoc)
    where
        for<'a> Self: Baz<'a>,
    {
        x.inherent();
    }
}

struct Inherent;
impl Inherent {
    fn inherent(&self) {}
}

fn do_it()
where
    for<'a> Inherent: Clone,
{
}

fn main() {}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## let-else/let-else-ref-bindings-pass.rs

```rust
//@ check-pass

#![allow(unused_variables)]

fn ref_() {
    let bytes: Vec<u8> = b"Hello"[..].to_vec();
    let some = Some(bytes);

    let Some(ref a) = Some(()) else { return };

    let Some(ref a) = some else { return }; // OK
    let b: &[u8] = a;

    let Some(ref a) = &some else { return }; // OK
    let b: &[u8] = a;

    let Some(a) = &some else { return }; // OK
    let b: &[u8] = a;

    let Some(a): Option<&[u8]> = some.as_deref() else { return }; // OK
    let b: &[u8] = a;
    let Some(ref  a): Option<&[u8]> = some.as_deref() else { return }; // OK
    let b: &[u8] = a;
}

fn ref_mut() {
    let Some(ref mut a) = Some(()) else { return };

    let bytes: Vec<u8> = b"Hello"[..].to_vec();
    let mut some = Some(bytes);

    let Some(ref mut a) = some else { return }; // OK
    let b: &mut [u8] = a;

    let Some(ref mut a) = &mut some else { return }; // OK
    let b: &mut [u8] = a;

    let Some(a) = &mut some else { return }; // OK
    let b: &mut [u8] = a;

    let Some(a): Option<&mut [u8]> = some.as_deref_mut() else { return }; // OK
    let b: &mut [u8] = a;
    let Some(ref mut a): Option<&mut [u8]> = some.as_deref_mut() else { return }; // OK
    let b: &mut [u8] = a;
}

fn main() {
    ref_();
    ref_mut();
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("to access an enum field, the right variant must be active")
```

## match/issue-42679.rs

```rust
//@ run-pass
#![feature(deref_patterns)]

#[derive(Debug, PartialEq)]
enum Test {
    Foo(usize),
    Bar(isize),
}

fn main() {
    let a = Box::new(Test::Foo(10));
    let b = Box::new(Test::Bar(-20));
    match (a, b) {
        (_, deref!(Test::Foo(_))) => unreachable!(),
        (deref!(Test::Foo(x)), b) => {
            assert_eq!(x, 10);
            assert_eq!(b, Box::new(Test::Bar(-20)));
        }
        _ => unreachable!(),
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## match/issue-72680.rs

```rust
//@ run-pass

fn main() {
    assert!(f("", 0));
    assert!(f("a", 1));
    assert!(f("b", 1));

    assert!(!f("", 1));
    assert!(!f("a", 0));
    assert!(!f("b", 0));

    assert!(!f("asdf", 32));

    assert!(!g(true, true, true));
    assert!(!g(false, true, true));
    assert!(!g(true, false, true));
    assert!(!g(false, false, true));
    assert!(!g(true, true, false));

    assert!(g(false, true, false));
    assert!(g(true, false, false));
    assert!(g(false, false, false));

    assert!(!h(true, true, true));
    assert!(!h(false, true, true));
    assert!(!h(true, false, true));
    assert!(!h(false, false, true));
    assert!(!h(true, true, false));

    assert!(h(false, true, false));
    assert!(h(true, false, false));
    assert!(h(false, false, false));
}

fn f(s: &str, num: usize) -> bool {
    match (s, num) {
        ("", 0) | ("a" | "b", 1) => true,

        _ => false,
    }
}

fn g(x: bool, y: bool, z: bool) -> bool {
    match (x, y, x, z) {
        (true | false, false, true, false) => true,
        (false, true | false, true | false, false) => true,
        (true | false, true | false, true | false, true) => false,
        (true, true | false, true | false, false) => false,
    }
}

fn h(x: bool, y: bool, z: bool) -> bool {
    match (x, (y, (x, (z,)))) {
        (true | false, (false, (true, (false,)))) => true,
        (false, (true | false, (true | false, (false,)))) => true,
        (true | false, (true | false, (true | false, (true,)))) => false,
        (true, (true | false, (true | false, (false,)))) => false,
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## match/match-field-reassign.rs

```rust
//@ run-pass

#![allow(unused_assignments)]

struct S {
    o: Option<String>
}

fn main() {
    let mut a = (0, Some("right".to_string()));
    let b = match a.1 {
        Some(v) => {
            a.1 = Some("wrong".to_string());
            v
        }
        None => String::new()
    };
    println!("{}", b);
    assert_eq!(b, "right");

    let mut s = S{ o: Some("right".to_string()) };
    let b = match s.o {
        Some(v) => {
            s.o = Some("wrong".to_string());
            v
        }
        None => String::new(),
    };
    println!("{}", b);
    assert_eq!(b, "right");
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot read an uninitialized discriminant")
```

## nll/issue-57960.rs

```rust
//@ run-pass

#![allow(dead_code)]

trait Range {
    const FIRST: u8;
    const LAST: u8;
}

struct OneDigit;
impl Range for OneDigit {
    const FIRST: u8 = 0;
    const LAST: u8 = 9;
}

struct TwoDigits;
impl Range for TwoDigits {
    const FIRST: u8 = 10;
    const LAST: u8 = 99;
}

struct ThreeDigits;
impl Range for ThreeDigits {
    const FIRST: u8 = 100;
    const LAST: u8 = 255;
}

fn digits(x: u8) -> u32 {
    match x {
        OneDigit::FIRST..=OneDigit::LAST => 1,
        TwoDigits::FIRST..=TwoDigits::LAST => 2,
        ThreeDigits::FIRST..=ThreeDigits::LAST => 3,
    }
}

fn main() {
    assert_eq!(digits(100), 3);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## nll/rc-loop.rs

```rust
//@ run-pass

use std::rc::Rc;

#[derive(Debug, PartialEq, Eq)]
enum Foo {
    Base(usize),
    Next(Rc<Foo>),
}

fn find_base(mut x: Rc<Foo>) -> Rc<Foo> {
    while let Foo::Next(n) = &*x {
        x = n.clone();
    }
    x
}

fn main() {
    let chain = Rc::new(Foo::Next(Rc::new(Foo::Base(44))));
    let base = find_base(chain);
    assert_eq!(&*base, &Foo::Base(44));
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## or-patterns/bindings-runpass-2.rs

```rust
//@ run-pass

fn or_at(x: Result<u32, u32>) -> u32 {
    match x {
        Ok(x @ 4) | Err(x @ (6 | 8)) => x,
        Ok(x @ 1 | x @ 2) => x,
        Err(x @ (0..=10 | 30..=40)) if x % 2 == 0 => x + 100,
        Err(x @ 0..=40) => x + 200,
        _ => 500,
    }
}

fn main() {
    assert_eq!(or_at(Ok(1)), 1);
    assert_eq!(or_at(Ok(2)), 2);
    assert_eq!(or_at(Ok(3)), 500);
    assert_eq!(or_at(Ok(4)), 4);
    assert_eq!(or_at(Ok(5)), 500);
    assert_eq!(or_at(Ok(6)), 500);
    assert_eq!(or_at(Err(1)), 201);
    assert_eq!(or_at(Err(2)), 102);
    assert_eq!(or_at(Err(3)), 203);
    assert_eq!(or_at(Err(4)), 104);
    assert_eq!(or_at(Err(5)), 205);
    assert_eq!(or_at(Err(6)), 6);
    assert_eq!(or_at(Err(7)), 207);
    assert_eq!(or_at(Err(8)), 8);
    assert_eq!(or_at(Err(20)), 220);
    assert_eq!(or_at(Err(34)), 134);
    assert_eq!(or_at(Err(50)), 500);
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("to access an enum field, the right variant must be active")
```

## or-patterns/consistent-bindings.rs

```rust
//@ edition:2018

//@ check-pass

fn main() {
    let (Ok(a) | Err(a)) = Ok(0);
    let (Ok(ref a) | Err(ref a)) = Ok(0);
    let (Ok(ref mut a) | Err(ref mut a)) = Ok(0);

    enum Tri<S, T, U> {
        V1(S),
        V2(T),
        V3(U),
    }
    use Tri::*;

    let (Ok((V1(a) | V2(a) | V3(a), b)) | Err(Ok((a, b)) | Err((a, b)))): Result<_, Result<_, _>> =
        Ok((V1(1), 1));

    let (Ok((V1(a) | V2(a) | V3(a), ref b)) | Err(Ok((a, ref b)) | Err((a, ref b)))): Result<
        _,
        Result<_, _>,
    > = Ok((V1(1), 1));

    let (
        a,
        Err((ref mut b, ref c, d))
        | Ok((
            Ok(V1((ref c, d)) | V2((d, ref c)) | V3((ref c, Ok((_, d)) | Err((d, _)))))
            | Err((ref c, d)),
            ref mut b,
        )),
    ): (_, Result<_, _>) = (1, Ok((Ok(V3((1, Ok::<_, (i32, i32)>((1, 1))))), 1)));
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("to access an enum field, the right variant must be active")
```

## or-patterns/issue-70413-no-unreachable-pat-and-guard.rs

```rust
//@ run-pass

#![deny(unreachable_patterns)]

fn main() {
    match (3, 42) {
        (a, _) | (_, a) if a > 10 => {}
        _ => unreachable!(),
    }

    match Some((3, 42)) {
        Some((a, _)) | Some((_, a)) if a > 10 => {}
        _ => unreachable!(),
    }

    match Some((3, 42)) {
        Some((a, _) | (_, a)) if a > 10 => {}
        _ => unreachable!(),
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("to access an enum field, the right variant must be active")
```

## pattern/issue-110508.rs

```rust
//@ run-pass

#![deny(dead_code)]

#[derive(PartialEq, Eq)]
pub enum Foo {
    FooA(()),
    FooB(Vec<()>),
}

impl Foo {
    const A1: Foo = Foo::FooA(());
    const A2: Foo = Self::FooA(());
    const A3: Self = Foo::FooA(());
    const A4: Self = Self::FooA(());
    const A5: u32 = 1;
}

fn main() {
    let foo = Foo::FooA(());

    match foo {
        Foo::A1 => {},
        _ => {},
    }

    match foo {
        Foo::A2 => {},
        _ => {},
    }

    match foo {
        Foo::A3 => {},
        _ => {},
    }

    match foo {
        Foo::A4 => {},
        _ => {},
    }

    match 3 {
        Foo::A5..5 => {}
        _ => {}
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## pattern/issue-117626.rs

```rust
//@ check-pass

#[derive(PartialEq)]
struct NonMatchable;

impl Eq for NonMatchable {}

#[derive(PartialEq, Eq)]
enum Foo {
    A(NonMatchable),
    B(*const u8),
}

const CONST: Foo = Foo::B(std::ptr::null());

fn main() {
    match CONST {
        CONST => 0,
        _ => 1,
    };
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## pattern/usefulness/integer-ranges/issue-117648-overlapping_range_endpoints-false-positive.rs

```rust
//@ check-pass
fn main() {
    match (0i8, 0i8) {
        (0, _) => {}
        (..=-1, ..=0) => {}
        (1.., 0..) => {}
        (1.., ..=-1) | (..=-1, 1..) => {}
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("reached an unreachable block")
```

## rfcs/rfc-0107-bind-by-move-pattern-guards/bind-by-move-no-guards.rs

```rust
//@ run-pass

use std::sync::mpsc::channel;

fn main() {
    let (tx, rx) = channel();
    let x = Some(rx);
    tx.send(false).unwrap();
    tx.send(false).unwrap();
    match x {
        Some(z) if z.recv().unwrap() => { panic!() },
        Some(z) => { assert!(!z.recv().unwrap()); },
        None => panic!()
    }
}
```

```text
error: borrow checking unexpectedly failed: BorrowCheck("cannot read an uninitialized discriminant")
```
