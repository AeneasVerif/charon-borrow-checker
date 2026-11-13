//! Reconstruct places that rustc split with `CopyForDeref` in elaborated MIR.
//!
//! A statement like `*tuple.1 = x` can become `_tmp = noretag read tuple.1; *_tmp = x`.
//! The copy only reads the pointer; we put the dereference back on `tuple.1`. This also
//! applies to shared references and boxes, and to reads of pointer metadata.
use std::ops::ControlFlow;

use crate::ids::IndexVec;
use crate::transform::TransformCtx;
use crate::transform::ctx::UllbcPass;
use crate::ullbc_ast::*;

#[derive(Default)]
struct CopyInfo {
    assignment: Option<(StmtLoc, Place)>,
    use_loc: Option<StmtLoc>,
    /// Whether this local is used in any way that doesn't allow the merging we want.
    invalid: bool,
}

#[derive(Visitor)]
struct UseCollector<'a> {
    copies: &'a mut IndexVec<LocalId, CopyInfo>,
    has_candidate: bool,
    current_st: Option<StmtLoc>,
}

impl VisitBody for UseCollector<'_> {
    fn visit_place(&mut self, place: &Place) -> ControlFlow<Self::Break> {
        if let Some((subplace, ProjectionElem::Deref | ProjectionElem::PtrMetadata)) =
            place.as_projection()
            && let Some(local) = subplace.as_local()
        {
            let info = &mut self.copies[local];
            if self.current_st.is_some()
                && (info.use_loc.is_none() || info.use_loc == self.current_st)
            {
                info.use_loc = self.current_st;
            } else {
                info.invalid = true;
            }
            // Don't visit the local.
            return ControlFlow::Continue(());
        }

        if let Some(local) = place.as_local() {
            // If we get to here then this is an invalid use.
            self.copies[local].invalid = true;
        }
        self.visit_inner(place)
    }

    fn visit_ullbc_statement(&mut self, st: &Statement) -> ControlFlow<Self::Break> {
        if let StatementKind::Assign(dest, rvalue) = &st.kind
            && let Some(local) = dest.as_local()
            && let Some(loc) = self.current_st
        {
            let info = &mut self.copies[local];
            if info.assignment.is_some() {
                info.invalid = true;
            } else if let Rvalue::Use(
                Operand::Copy(source, _) | Operand::Read(source),
                WithRetag::No,
            ) = rvalue
                && (matches!(source.ty().kind(), TyKind::Ref(..)) || source.ty().is_box())
                && !info.invalid
            {
                info.assignment = Some((loc, source.clone()));
                self.has_candidate = true;
            } else {
                info.invalid = true;
            }
            self.visit(rvalue)
        } else {
            self.visit_inner(st)
        }
    }
}

pub struct Transform;

impl UllbcPass for Transform {
    fn transform_body(&self, _ctx: &mut TransformCtx, body: &mut ExprBody) {
        let mut copies: IndexVec<LocalId, CopyInfo> =
            body.locals.locals.map_ref(|_| CopyInfo::default());

        // Look for locals that are assigned exactly once with a non-retagging copy. A local is
        // eligible only if every use is beneath a dereference or a metadata projection.
        let mut collector = UseCollector {
            copies: &mut copies,
            has_candidate: false,
            current_st: None,
        };
        collector.visit(&body.locals); // Look for uses in type annotations
        for (block, data) in body.body.iter_enumerated() {
            for (statement, st) in data.statements.iter().enumerate() {
                collector.current_st = Some(StmtLoc::new(block, statement));
                collector.visit(st);
            }
            // For the terminator we use the position after the last statement.
            collector.current_st = Some(StmtLoc::new(block, data.statements.len()));
            collector.visit(&data.terminator);
        }
        if !collector.has_candidate {
            return;
        }

        // Inlining the source is safe only if nothing can change it between the pointer read and
        // its use.
        let uninterrupted = |body: &ExprBody, before: StmtLoc, after: StmtLoc, source: &Place| {
            // If the source includes a dereference, assignments to other locals could affect it.
            // So we only allow intermediate assignments for non-indirected sources.
            let source_is_direct = source
                .projections()
                .all(|proj| !matches!(proj, ProjectionElem::Deref));
            before.block == after.block
                && before.statement < after.statement
                && body.body[before.block].statements[before.statement + 1..after.statement]
                    .iter()
                    .all(|st| match &st.kind {
                        StatementKind::Nop => true,
                        // Constant assignments to unrelated locals are fine too. Can happen
                        // because of drop flags.
                        StatementKind::Assign(dest, Rvalue::Use(Operand::Const(_), _)) => {
                            source_is_direct
                                && dest.as_local().is_some()
                                && dest.local_id() != source.local_id()
                        }
                        _ => false,
                    })
        };
        let mut replacements: IndexMap<LocalId, Place> = IndexMap::new();
        for (local, info) in copies.iter_enumerated() {
            if !info.invalid
                && let Some((assignment, source)) = &info.assignment
                && let Some(use_loc) = info.use_loc
                && uninterrupted(body, *assignment, use_loc, source)
            {
                let mut conflicting_move = false;
                {
                    // Make sure the copied pointer is not invalidated by an intermediate move, as in:
                    //   tmp = noretag copy pair._0
                    //   out = (move pair._0, copy (*tmp))
                    // We check if the `out` location doesn't move a local related to the copied pointer.
                    let mut check_move = |operand: &Operand| {
                        if let Operand::Move(moved) = operand
                            && let Some(moved) = moved.local_id()
                        {
                            source.dyn_visit_in_body(|local: &LocalId| {
                                conflicting_move |= *local == moved;
                            });
                        }
                    };
                    let block = &body.body[use_loc.block];
                    if use_loc.statement == block.statements.len() {
                        block.terminator.dyn_visit_in_body(&mut check_move);
                    } else {
                        body[use_loc].dyn_visit_in_body(&mut check_move);
                    }
                }
                if !conflicting_move {
                    replacements.insert(local, source.clone());
                    body[*assignment].kind = StatementKind::Nop;
                }
            }
        }
        if replacements.is_empty() {
            return;
        }

        body.body.dyn_visit_in_body_mut(|place: &mut Place| {
            // Keep the projection and replace only its base; the visitor reaches
            // inner projections on its own.
            if let PlaceKind::Projection(
                subplace,
                ProjectionElem::Deref | ProjectionElem::PtrMetadata,
            ) = &mut place.kind
                && let Some(local) = subplace.as_local()
                && let Some(source) = replacements.get(local)
            {
                **subplace = source.clone();
            }
        });
    }
}
