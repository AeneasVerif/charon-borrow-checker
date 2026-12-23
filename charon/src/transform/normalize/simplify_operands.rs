//! Store basically every operand/temporary value into a new temporary local to make
//! borrow-checking easier.
use std::mem;

use crate::options::TranslateOptions;
use crate::transform::{
    TransformCtx,
    ctx::{BodyTransformCtx, UllbcPass, UllbcStatementTransformCtx},
};
use crate::ullbc_ast::*;

#[derive(Visitor)]
struct SimplifyOperands<'a, 'ctx> {
    ctx: &'a mut UllbcStatementTransformCtx<'ctx>,
}

impl VisitBodyMut for SimplifyOperands<'_, '_> {
    fn enter_operand(&mut self, operand: &mut Operand) {
        let Some(place) = operand.place() else {
            return;
        };
        if let Some(local) = place.as_local()
            && self.ctx.locals[local].drop_flag_for.is_some()
        {
            // Drop flags aren't involved in any borrowck operation so they don't need to be
            // hoisted. That way we don't have to extend our definition of drop flag to allow the
            // drop flag being moved between locals.
            return;
        }
        let tmp = self.ctx.fresh_var(None, operand.ty().clone());
        let tmp_id = tmp.local_id().unwrap();
        let operand = mem::replace(operand, Operand::Move(tmp.clone()));
        self.ctx
            .insert_assn_stmt(tmp, Rvalue::Use(operand, WithRetag::No));
        self.ctx.after_statements.push(Statement::new(
            self.ctx.span,
            StatementKind::StorageDead(tmp_id),
        ));
    }
}

pub struct Transform;
impl UllbcPass for Transform {
    fn should_run(&self, options: &TranslateOptions) -> bool {
        options.charon_borrow_check
    }

    fn transform_function(&self, ctx: &mut TransformCtx, decl: &mut FunDecl) {
        decl.transform_ullbc_statements(ctx, |ctx, statement| {
            let mut visitor = SimplifyOperands { ctx };
            if let StatementKind::Assign(dest, rvalue) = &mut statement.kind {
                if !rvalue.is_use() {
                    visitor.visit(rvalue);
                    let tmp = visitor.ctx.fresh_var(None, dest.ty().clone());
                    let tmp_id = tmp.local_id().unwrap();
                    let dest = mem::replace(dest, tmp.clone());
                    visitor.ctx.after_statements.push(Statement::new(
                        statement.span,
                        StatementKind::Assign(dest, Rvalue::Use(Operand::Move(tmp), WithRetag::No)),
                    ));
                    visitor.ctx.after_statements.push(Statement::new(
                        statement.span,
                        StatementKind::StorageDead(tmp_id),
                    ));
                }
            } else {
                visitor.visit(statement);
            }
        });
        decl.transform_ullbc_terminators(ctx, |ctx, terminator| {
            let mut visitor = SimplifyOperands { ctx };
            if let TerminatorKind::Call { dest, .. } = &mut terminator.kind {
                let tmp = visitor.ctx.fresh_var(None, dest.ty().clone());
                let tmp_id = tmp.local_id().unwrap();
                let dest = mem::replace(dest, tmp.clone());
                visitor.ctx.after_statements.push(Statement::new(
                    terminator.span,
                    StatementKind::Assign(dest, Rvalue::Use(Operand::Move(tmp), WithRetag::No)),
                ));
                visitor.ctx.after_statements.push(Statement::new(
                    terminator.span,
                    StatementKind::StorageDead(tmp_id),
                ));
            }
            visitor.visit(terminator);
        });
    }
}
