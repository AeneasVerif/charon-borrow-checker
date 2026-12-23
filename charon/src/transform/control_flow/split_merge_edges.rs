//! Make it so that each cfg edge either comes from a split or goes to a merge, but not both. This
//! leaves space for adding statements relevant to that edge transition.
use crate::transform::{TransformCtx, ctx::UllbcPass};
use crate::ullbc_ast::*;

pub struct Transform;
impl UllbcPass for Transform {
    fn transform_body(&self, _ctx: &mut TransformCtx, body: &mut ExprBody) {
        let mut predecessors = body.body.map_ref(|_| 0usize);
        for block in &body.body {
            for target in block.targets() {
                predecessors[target] += 1;
            }
        }

        // Ensure the start node isn't a join node.
        if predecessors[START_BLOCK_ID] >= 1 {
            let start = body.body[START_BLOCK_ID].take();
            let span = start.terminator.span;
            let loop_head = body.body.push(start);
            // The moved block keeps its backedges and gains the new entry edge.
            let predecessor_count = predecessors[START_BLOCK_ID] + 1;
            predecessors.push(predecessor_count);
            predecessors[START_BLOCK_ID] = 0;
            body.visit_block_ids_mut(|id| {
                if *id == START_BLOCK_ID {
                    *id = loop_head;
                }
            });
            body.body[START_BLOCK_ID] = BlockData::new_goto(span, loop_head, UnwindKind::Regular);
        }

        // Add an intermediary block for every split->merge edge.
        for src in body.body.indices() {
            if body.body[src].terminator.kind.is_goto() {
                continue;
            }
            let mut block = body.body[src].take();
            let span = block.terminator.span;
            for tgt in block.terminator.targets_mut() {
                if predecessors[*tgt] > 1 {
                    // `src` is a split node and `tgt` is a merge node.
                    let kind = body.body[*tgt].kind;
                    *tgt = body.body.push(BlockData::new_goto(span, *tgt, kind));
                }
            }
            body.body[src] = block;
        }
    }
}
