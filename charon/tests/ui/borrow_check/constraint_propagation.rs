//@ charon-args=--charon-borrow-check --hide-marker-traits

struct Foo;
fn consume(_: Foo) {}

// Each traversal propagates bottom through one more loop's exit to its parent's head.
// These four nested loops need more than three whole-body inference passes.
fn move_out_reaches_nested_exits(mut b0: bool, mut b1: bool, mut b2: bool, mut b3: bool) {
    let mut x = Foo;
    while b0 {
        while b1 {
            while b2 {
                while b3 {
                    x = Foo;
                    consume(x);
                    b3 = false;
                }
                b2 = false;
            }
            b1 = false;
        }
        b0 = false;
    }
}

// The loan inside `q` and the possibility that `p` borrows from it must reach
// each enclosing exit. This also needs more than three whole-body inference passes.
#[charon::borrow_check(should_pass, does_pass)]
fn reborrow_reaches_nested_exits(
    p: &mut u32,
    q: &mut u32,
    mut b0: bool,
    mut b1: bool,
    mut b2: bool,
    mut b3: bool,
) {
    let mut p = p;
    while b0 {
        *p = 1;
        while b1 {
            *p = 1;
            while b2 {
                *p = 1;
                while b3 {
                    *p = 1;
                    p = &mut *q;
                    b3 = false;
                }
                b2 = false;
            }
            b1 = false;
        }
        b0 = false;
    }
}

// The inner reference makes this lifetime invariant.
type Ref<'a> = &'a mut &'a u32;

fn tie<'a>(x: Ref<'a>) -> Ref<'a> {
    x
}

struct Witness<'a>(&'a u32);

fn link_with_witness<'a, 'b>(
    p: &'a mut Ref<'b>,
    anchor: Ref<'a>,
) -> (&'a mut Ref<'b>, Ref<'a>, Witness<'a>) {
    let witness = Witness(*anchor);
    (p, anchor, witness)
}

// Unlike propagation through nested loop exits, each step here learns a new
// outlives constraint while ending a lifetime. The chain is:
// 1. Reading `slot0` ends `p0`, requiring replacement0's lifetime to outlive p1's.
// 2. Writing `source0` can now end `p1`, requiring replacement1's lifetime to
//    outlive p2's.
// 3. Writing `source1` can now end `p2`, adding the constraint for `p3`.
// 4. Writing `source2` can now end `p3`, adding the constraint for `p4`.
// 5. Writing `source3` can now end `p4`.
// The terminal loops keep a join state per branch without exiting the function
// and restoring the remaining borrows. A folded ADT witnesses each borrow's
// lifetime. Ending it bottoms out the witness, so the corresponding loop head must
// already expect bottom: unlike references, an ADT cannot be recovered from
// bottom by ending its lifetime during subtyping. Validation requires all five
// propagation steps to reach the saved join states. How many sweeps that takes
// depends on the order in which the CFG's branches are visited.
fn restoration_chain_with_witnesses(branch: u32) {
    let stable = 0;
    let mut source0 = 0;
    let mut refsource0 = &source0;
    let replacement0 = tie(&mut refsource0);
    let mut source1 = 0;
    let mut refsource1 = &source1;
    let replacement1 = tie(&mut refsource1);
    let mut source2 = 0;
    let mut refsource2 = &source2;
    let replacement2 = tie(&mut refsource2);
    let mut source3 = 0;
    let mut refsource3 = &source3;
    let replacement3 = tie(&mut refsource3);

    let mut refstable = &stable;
    let mut slot4 = tie(&mut refstable);
    let mut anchor4 = &stable;
    let (p4, initial3, witness4) = link_with_witness(&mut slot4, &mut anchor4);

    let mut slot3 = initial3;
    let mut anchor3 = &stable;
    let (p3, initial2, witness3) = link_with_witness(&mut slot3, &mut anchor3);

    let mut slot2 = initial2;
    let mut anchor2 = &stable;
    let (p2, initial1, witness2) = link_with_witness(&mut slot2, &mut anchor2);

    let mut slot1 = initial1;
    let mut anchor1 = &stable;
    let (p1, initial0, witness1) = link_with_witness(&mut slot1, &mut anchor1);

    let mut slot0 = initial0;
    let mut anchor0 = &stable;
    let (p0, initial_unused, witness0) = link_with_witness(&mut slot0, &mut anchor0);

    // Defer the writes until after all calls: unwinding from a later call would
    // restore these payloads and add the constraints before the branches do.
    *p3 = replacement3;
    *p2 = replacement2;
    *p1 = replacement1;
    *p0 = replacement0;

    if branch == 0 {
        let _end = slot0;
        loop {}
    } else if branch == 1 {
        source0 = 1;
        loop {}
    } else if branch == 2 {
        source1 = 1;
        loop {}
    } else if branch == 3 {
        source2 = 1;
        loop {}
    } else {
        source3 = 1;
        loop {}
    }
}

// The second branch adds an outlives constraint that changes which lifetimes the
// first branch ends. Its terminal loop must then learn that `witness` is bottom,
// even though the first branch's incoming types have not changed.
fn restoration_across_branches(choose: bool) {
    let stable = 0;
    let mut source = 0;
    let mut refsource = &source;
    let replacement = tie(&mut refsource);

    let mut refstable = &stable;
    let mut inner_slot = tie(&mut refstable);
    let mut inner_anchor = &stable;
    let (inner, initial, witness) = link_with_witness(&mut inner_slot, &mut inner_anchor);

    let mut outer_slot = initial;
    let outer = &mut outer_slot;
    *outer = replacement;

    if choose {
        source = 1;
        loop {}
    } else {
        let _end = outer_slot;
        loop {}
    }
}
