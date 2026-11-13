//! Replaces `drop(x[i]); x[i] = ...;` with `let _0 = &mut x[i]; drop(*_0); *_0 = ...;`, to avoid
//! the need to reason about `i` being the same index here.
use smallvec::SmallVec;

use crate::ids::IndexVec;
use crate::transform::TransformCtx;
use crate::transform::ctx::UllbcPass;
use crate::ullbc_ast::*;

pub struct Transform;

impl UllbcPass for Transform {
    fn should_run(&self, options: &crate::options::TranslateOptions) -> bool {
        options.charon_borrow_check
    }

    fn transform_body(&self, _ctx: &mut TransformCtx, body: &mut ExprBody) {
        let mut predecessors: IndexVec<BlockId, usize> = body.body.map_ref(|_| 0);
        for block in &body.body {
            for target in block.targets() {
                predecessors[target] += 1;
            }
        }

        for block_id in body.body.indices() {
            let block = &body.body[block_id];
            if let TerminatorKind::Drop {
                place,
                target,
                on_unwind,
                ..
            } = &block.terminator.kind
                && place.projections().any(|projection| projection.is_index())
            {
                let assignments: SmallVec<[StmtLoc; 2]> = [*target, *on_unwind]
                    .into_iter()
                    .filter(|&target| predecessors[target] == 1)
                    .filter_map(|target| {
                        // Find the first assignment in this block that isn't assignment to a drop
                        // flag. Drop flag assignments don't change the indexed place or its index.
                        let (index, statement) = body.body[target]
                            .statements
                            .iter()
                            .enumerate()
                            .skip_while(|(_, st)| match &st.kind {
                                StatementKind::Nop => true,
                                StatementKind::Assign(dest, _)
                                    if let Some(local) = dest.as_local()
                                        && body.locals.locals[local].drop_flag_for.is_some() =>
                                {
                                    true
                                }
                                _ => false,
                            })
                            .next()?;
                        matches!(&statement.kind, StatementKind::Assign(dest, _) if dest == place)
                            .then_some(StmtLoc::new(target, index))
                    })
                    .collect();
                if assignments.is_empty() {
                    continue;
                }

                let indexed_place = place.clone();
                let drop_span = block.terminator.span;

                let region = body.fresh_body_region();
                let reference_ty = TyKind::Ref(
                    RefKind::Mut,
                    region.clone(),
                    indexed_place.ty().clone(),
                    None,
                )
                .into_ty();
                let reference = body.locals.new_var(None, reference_ty);
                let reference_id = reference.local_id().unwrap();
                let borrowed_place = reference
                    .clone()
                    .project(ProjectionElem::Deref, indexed_place.ty().clone());

                let promised = Some(indexed_place.ty().clone());
                let borrow = Rvalue::Ref {
                    place: indexed_place,
                    lifetime: region,
                    promised,
                    shared_for: None,
                    kind: BorrowKind::Mut,
                    // Array and slice elements are always sized.
                    ptr_metadata: Operand::mk_const_unit(),
                };
                let block = &mut body.body[block_id];
                block.statements.extend([
                    Statement::new(drop_span, StatementKind::StorageLive(reference_id)),
                    Statement::new(drop_span, StatementKind::Assign(reference, borrow)),
                ]);
                let TerminatorKind::Drop { place, .. } = &mut block.terminator.kind else {
                    unreachable!()
                };
                *place = borrowed_place.clone();

                for assignment in assignments {
                    let StatementKind::Assign(place, _) = &mut body[assignment].kind else {
                        unreachable!()
                    };
                    *place = borrowed_place.clone();
                }
            }
        }
    }
}
