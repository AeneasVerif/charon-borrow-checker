use std::mem;

use crate::transform::add_missing_info::borrow_check::Error;
use crate::{ast::*, formatter::IntoFormatter, pretty::FmtWithCtx};

use super::{TypeChecker, TypecheckCtx};

fn fn_sig_shapes_match(left: &FunSig, right: &FunSig) -> bool {
    left.is_unsafe == right.is_unsafe
        && left.abi == right.abi
        && left.is_variadic == right.is_variadic
        && left.inputs.len() == right.inputs.len()
}

impl Ty {
    /// Whether this type has any borrow-checker-relevant subtypes.
    pub fn has_borrowck_subtype(&self) -> bool {
        let type_info = self.type_info();
        type_info.has_erased_or_body_regions()
            || type_info.has_static_region()
            || type_info.has_borrowck_override()
            || self.has_escaping_region_var()
            // An unresolved projection may hide lifetimes supplied by an equality assumption.
            || type_info.has_projection()
    }

    /// Move every loan in `ty` to its outside, (staying inside an outer `MaybeMovedOut` if any).
    fn hoist_loans(&self, fresh_region: impl FnOnce() -> Region) -> Ty {
        #[derive(Visitor)]
        struct HoistLoans {
            kind: Option<BorrowKind>,
        }

        impl VisitAstMut for HoistLoans {
            fn enter_ty(&mut self, ty: &mut Ty) {
                while let TyKind::Borrowck(BorrowckTy::Loan(_, inner, kind)) = ty.kind() {
                    self.kind = Some(self.kind.map_or(*kind, |previous| {
                        previous.strongest(*kind).unwrap_or(BorrowKind::Mut)
                    }));
                    *ty = inner.clone();
                }
            }
        }

        let mut ty = self;
        let mut wrap_mmo = false;
        if let TyKind::Borrowck(BorrowckTy::MaybeMovedOut(inner)) = ty.kind() {
            ty = inner;
            wrap_mmo = true;
        }

        let mut ty = ty.clone();
        let mut visitor = HoistLoans { kind: None };
        visitor.visit_ty(&mut ty);
        if let Some(kind) = visitor.kind {
            ty = ty.take_loan(fresh_region(), kind);
            if wrap_mmo {
                ty = ty.maybe_moved_out();
            }
        }
        ty
    }
}

/// Compute subtypes.
pub struct SubtypeChecker<'a, T: ?Sized> {
    ctx: &'a mut T,
    span: Span,
    /// Lifetimes we may assume to be dead while subtyping, in the body scope.
    can_be_assumed_dead: Vec<Region>,
    /// Shared loans we are inside of, in the body scope; corresponds to the `A` environment.
    inside_shared_loans: Vec<Region>,
    /// Subtyping behaves differently inside a function pointer type.
    inside_fn_ptr: bool,
    /// Ignore loans and bottoms in the subtype. Used to check the type of a local against its
    /// declared type.
    modulo_loans_and_bottoms: bool,
    // The two stacks have the same depths and match the same number of variables.
    left_binders: BindingStack<GenericParams>,
    right_binders: BindingStack<GenericParams>,
}

impl<'a, 'k, T: TypecheckCtx<'k>> SubtypeChecker<'a, T> {
    pub fn new(ctx: &'a mut T, span: Span) -> Self {
        let left_binders = BindingStack::new(ctx.ambient_generics().clone());
        let right_binders = left_binders.clone();
        Self::with_binders(ctx, span, false, left_binders, right_binders)
    }

    pub fn with_binders(
        ctx: &'a mut T,
        span: Span,
        inside_fn_ptr: bool,
        left_binders: BindingStack<GenericParams>,
        right_binders: BindingStack<GenericParams>,
    ) -> Self {
        Self {
            ctx,
            span,
            can_be_assumed_dead: Vec::new(),
            inside_shared_loans: Vec::new(),
            inside_fn_ptr,
            modulo_loans_and_bottoms: false,
            left_binders,
            right_binders,
        }
    }

    /// Typecheck in the left operand's scope.
    fn typecheck_left<R>(&mut self, f: impl FnOnce(&mut TypeChecker<'_, T>) -> R) -> R {
        TypeChecker::in_scope(
            self.ctx,
            self.span,
            self.inside_fn_ptr,
            &mut self.left_binders,
            f,
        )
    }
    /// Typecheck in the right operand's scope.
    fn typecheck_right<R>(&mut self, f: impl FnOnce(&mut TypeChecker<'_, T>) -> R) -> R {
        TypeChecker::in_scope(
            self.ctx,
            self.span,
            self.inside_fn_ptr,
            &mut self.right_binders,
            f,
        )
    }

    /// Compare two types from the current subtype's scope.
    fn in_subtype_scope<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = mem::replace(&mut self.right_binders, self.left_binders.clone());
        let result = f(self);
        self.right_binders = saved;
        result
    }

    /// Run a comparison with the left and right binder scopes exchanged.
    fn with_swapped_binders<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        mem::swap(&mut self.left_binders, &mut self.right_binders);
        let result = f(self);
        mem::swap(&mut self.left_binders, &mut self.right_binders);
        result
    }

    /// Move under these binders, and check that they're compatible in the direction selected.
    /// Covariance requires the source's outlives to imply the target's; contravariance requires
    /// the converse.
    fn under_binders<R>(
        &mut self,
        outlives_variance: Variance,
        sub: &GenericParams,
        sup: &GenericParams,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        if sub.regions.len() != sup.regions.len()
            || sub.types.len() != sup.types.len()
            || sub.const_generics.len() != sup.const_generics.len()
            || sub.trait_clauses.len() != sup.trait_clauses.len()
            || sub.trait_type_constraints.len() != sup.trait_type_constraints.len()
        {
            return Err(Error::unsupported(
                "cannot compare binders that bind different variables",
            ));
        }
        self.left_binders.push(sub.clone());
        self.right_binders.push(sup.clone());
        let result = (|| {
            self.relate_binder_predicates(outlives_variance, sub, sup)?;
            f(self)
        })();
        self.left_binders.pop();
        self.right_binders.pop();
        result
    }

    fn relate_binder_predicates(
        &mut self,
        outlives_variance: Variance,
        sub: &GenericParams,
        sup: &GenericParams,
    ) -> Result<(), Error> {
        if outlives_variance.covariantly_constrained() {
            self.typecheck_left(|checker| checker.require_outlives_preds(&sup.outlives))?;
        }
        if outlives_variance.contravariantly_constrained() {
            self.typecheck_right(|checker| checker.require_outlives_preds(&sub.outlives))?;
        }
        for (sub, sup) in sub.trait_clauses.iter().zip(&sup.trait_clauses) {
            self.relate_poly_trait_preds(&sub.trait_, &sup.trait_)?;
        }
        for (sub, sup) in sub
            .trait_type_constraints
            .iter()
            .zip(&sup.trait_type_constraints)
        {
            self.under_region_binders(Variance::Invariant, sub, sup, |this, sub, sup| {
                if sub.type_id != sup.type_id {
                    return Err(Error::unsupported(
                        "can't relate `dyn Trait` with different associated types",
                    ));
                }
                this.relate_trait_preds(
                    &sub.trait_ref.trait_decl_ref,
                    &sup.trait_ref.trait_decl_ref,
                )?;
                this.relate_invariant(&sub.ty, &sup.ty)
            })?;
        }
        Ok(())
    }

    fn under_region_binders<U, V, R>(
        &mut self,
        variance: Variance,
        sub: &RegionBinder<U>,
        sup: &RegionBinder<V>,
        f: impl FnOnce(&mut Self, &U, &V) -> Result<R, Error>,
    ) -> Result<R, Error> {
        self.under_binders(variance, &sub.to_params(), &sup.to_params(), |this| {
            f(this, &sub.skip_binder, &sup.skip_binder)
        })
    }

    /// Require a region in the left scope to outlive one in the right scope.
    fn require_outlives(&mut self, longer: &Region, shorter: &Region) -> Result<(), Error> {
        // An outlives requirement whose right-hand lifetime is dead is vacuous.
        if !self.can_be_assumed_dead.is_empty()
            && let Some(shorter) = shorter
                .clone()
                .move_from_under_binders(self.right_binders.depth())
            && self
                .can_be_assumed_dead
                .iter()
                .any(|killed| self.ctx.does_outlive(killed, &shorter))
        {
            return Ok(());
        }

        // Prove that the relation holds in the left (subtype) scope. That works because we only
        // compare binders that bind the same lifetimes.
        self.ctx
            .prove_outlives_in_scope(self.span, &self.left_binders, longer, shorter)
    }

    fn require_dead(&mut self, region: &Region) -> Result<(), Error> {
        if self.inside_fn_ptr {
            return Err(Error::borrow_check(
                "cannot end a lifetime inside a function pointer",
            ));
        }
        if let Some(killed) = self.can_be_assumed_dead.last().cloned() {
            let killed = killed.move_under_binders(self.left_binders.depth());
            self.in_subtype_scope(|this| this.require_outlives(&killed, region))
        } else {
            let region = region
                .clone()
                .move_from_under_binders(self.left_binders.depth())
                .ok_or_else(|| Error::unsupported("ending a bound lifetime"))?;
            self.ctx.end_lifetime(self.span, &region)
        }
    }

    fn with_assumed_dead<R>(
        &mut self,
        region: Region,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let region = region
            .move_from_under_binders(self.left_binders.depth())
            .ok_or_else(|| Error::unsupported("assuming a bound lifetime dead"))?;
        self.can_be_assumed_dead.push(region);
        let result = f(self);
        self.can_be_assumed_dead.pop();
        result
    }
    fn inside_shared_loan<R>(
        &mut self,
        region: Region,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let region = region
            .move_from_under_binders(self.left_binders.depth())
            .ok_or_else(|| Error::unsupported("a loan with a bound lifetime"))?;
        self.inside_shared_loans.push(region);
        let result = f(self);
        self.inside_shared_loans.pop();
        result
    }

    fn without_shared_loans<R>(
        &mut self,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let shared_loans = mem::take(&mut self.inside_shared_loans);
        let result = f(self);
        self.inside_shared_loans = shared_loans;
        result
    }

    /// Compare types that are or may be mentioned inside a function pointer type.
    fn in_fn_ptr<R>(&mut self, f: impl FnOnce(&mut Self) -> Result<R, Error>) -> Result<R, Error> {
        let inside_fn_ptr = mem::replace(&mut self.inside_fn_ptr, true);
        let assumed_dead = mem::take(&mut self.can_be_assumed_dead);
        let result = self.without_shared_loans(f);
        self.can_be_assumed_dead = assumed_dead;
        self.inside_fn_ptr = inside_fn_ptr;
        result
    }

    fn relate_regions(
        &mut self,
        variance: Variance,
        sub: &Region,
        sup: &Region,
    ) -> Result<(), Error> {
        if sub.is_erased() || sup.is_erased() {
            return Err(Error::borrow_check(
                "can't relate erased lifetimes to other lifetimes",
            ));
        }
        if variance.covariantly_constrained() {
            self.require_outlives(sub, sup)?;
        }
        if variance.contravariantly_constrained() {
            self.with_swapped_binders(|this| this.require_outlives(sup, sub))?;
        }
        Ok(())
    }

    pub fn relate_tys(&mut self, variance: Variance, sub: &Ty, sup: &Ty) -> Result<(), Error> {
        match variance {
            _ if sub == sup => {}
            Variance::Covariant => self.relate_covariant(sub, sup)?,
            Variance::Contravariant => self.relate_contravariant(sub, sup)?,
            Variance::Invariant | Variance::Unknown => self.relate_invariant(sub, sup)?,
            Variance::Bivariant => {}
        }
        Ok(())
    }

    /// Implements the "forgettability" predicate from the formalism.
    fn forgettable(&mut self, ty: &Ty, inside_mut: bool) -> Result<(), Error> {
        use BorrowckTy::*;
        use TyKind::*;
        match ty.kind() {
            TypeVar(DeBruijnVar::Free(id)) => {
                let ty = self
                    .ctx
                    .read_inference_var(*id)
                    .move_under_binders(self.left_binders.depth());
                self.forgettable(&ty, inside_mut)
            }
            // Forgettable-Bot
            Borrowck(Bottom)
            | Borrowck(MovedOut)
            // Forgettable-Literal
            | TyKind::Scalar(_)
            // Forgettable-Var
            | TyKind::TypeVar(_)
            | TyKind::TraitType(..)
            | TyKind::DynTrait(_)
            | TyKind::FnPtr(_)
            | TyKind::FnDef(_)
            | TyKind::RawPtr(..)
            | TyKind::Never
            | TyKind::Error(_) => Ok(()),

            Array(inner, _, _) | Slice(inner, _) => self.forgettable(inner, inside_mut),
            Borrowck(SliceOverride(base, override_)) => {
                self.forgettable(base, inside_mut)?;
                self.forgettable(&override_.value, inside_mut)
            }

            TyKind::Pattern(inner, _) | TyKind::PtrMetadata(inner) | TyKind::Borrowck(MaybeMovedOut(inner)) => {
                self.forgettable(inner, inside_mut)
            }

            // Forgettable-SharedBorrow
            Ref(RefKind::Shared, ..) => Ok(()),
            // Forgettable-MutableBorrow
            Ref(RefKind::Mut, region, current, promised) => {
                let promised = promised.as_ref().unwrap_or(current);
                self.without_shared_loans(|this| {
                    this.with_assumed_dead(region.clone(), |this| {
                        this.in_subtype_scope(|this| this.relate_covariant(current, promised))
                    })?;
                    this.forgettable(current, true)
                })
            }

            Borrowck(Loan(region, inner, kind)) => {
                // Forgettable-SharedLoan
                // Forgettable-MutableLoan
                self.forgettable(inner, inside_mut)?;
                if inside_mut {
                    Ok(())
                } else if matches!(kind, BorrowKind::Shared)
                    && let Some(outer) = self.inside_shared_loans.last().cloned()
                {
                    let outer = outer.move_under_binders(self.left_binders.depth());
                    self.in_subtype_scope(|this| this.require_outlives(&outer, region))
                } else {
                    self.require_dead(region)
                }
            }
            // Forgettable-ReservedLoan
            Borrowck(TwoPhaseLoan {
                shared_for,
                current,
                promised,
                wrapped,
            }) => {
                let borrow = Ref(
                    RefKind::Mut,
                    shared_for.clone(),
                    current.clone(),
                    Some(promised.clone()),
                )
                .into_ty();
                self.forgettable(&borrow, inside_mut)?;
                self.forgettable(wrapped, inside_mut)
            }
            // Forgettable-ReservedBorrow
            Borrowck(Reserved(_, inner)) => self.forgettable(inner, inside_mut),

            Adt(tref) => {
                // Forgettable-Box/Tuple/Adt/Cons/Struct
                self.without_shared_loans(|this| {
                    for ty in &tref.generics.types {
                        this.forgettable(ty, inside_mut)?;
                    }
                    Ok(())
                })
            }
            Borrowck(AdtOverride(base, override_)) => {
                self.forgettable(base, inside_mut)?;
                for field in &override_.field_types {
                    self.forgettable(field, inside_mut)?;
                }
                Ok(())
            }
        }
    }

    pub fn relate_modulo_loans_and_bottoms(
        &mut self,
        variance: Variance,
        ty: &Ty,
        annotated_ty: &Ty,
    ) -> Result<(), Error> {
        let previous = mem::replace(&mut self.modulo_loans_and_bottoms, true);
        let result = self.relate_tys(variance, ty, annotated_ty);
        self.modulo_loans_and_bottoms = previous;
        result
    }

    pub fn relate_covariant(&mut self, mut subtype: &Ty, mut supertype: &Ty) -> Result<(), Error> {
        use BorrowckTy::*;
        use TyKind::{Adt, Array, Borrowck, FnPtr, RawPtr, Ref, Slice};
        if self.modulo_loans_and_bottoms {
            while let Borrowck(Loan(_, inner, _))
            | Borrowck(MaybeMovedOut(inner))
            | Borrowck(Reserved(_, inner))
            | Borrowck(TwoPhaseLoan { current: inner, .. }) = subtype.kind()
            {
                subtype = inner;
            }
            while let Borrowck(Loan(_, inner, _))
            | Borrowck(MaybeMovedOut(inner))
            | Borrowck(Reserved(_, inner))
            | Borrowck(TwoPhaseLoan { current: inner, .. }) = supertype.kind()
            {
                supertype = inner;
            }
            if matches!(subtype.kind(), Borrowck(Bottom) | Borrowck(MovedOut))
                || matches!(supertype.kind(), Borrowck(Bottom) | Borrowck(MovedOut))
            {
                return Ok(());
            }
        }

        // Resolve inference vars to their value.
        if let TyKind::TypeVar(DeBruijnVar::Free(id)) = subtype.kind() {
            let ty = self
                .ctx
                .read_inference_var(*id)
                .move_under_binders(self.left_binders.depth());
            return self.relate_covariant(&ty, supertype);
        }
        if let TyKind::TypeVar(DeBruijnVar::Free(id)) = supertype.kind() {
            let ty = self
                .ctx
                .read_inference_var(*id)
                .move_under_binders(self.right_binders.depth());
            return self.relate_covariant(subtype, &ty);
        }

        // Structurally from how we modify types, they can't differ too much: we won't e.g.
        // end up comparing an ADT with a different one. We generally trust that here.
        match (
            subtype.skip_overrides().kind(),
            supertype.skip_overrides().kind(),
        ) {
            // Subtype-Refl
            _ if subtype == supertype => {}

            // Subtype-Bot.
            (_, Borrowck(Bottom)) if !self.inside_fn_ptr => self.forgettable(subtype, false)?,

            // `MaybeMovedOut(T)` is the join of `MovedOut` and `T`, used to track values that
            // still need to be (conditionally) dropped. We try to treat is as a `T`.
            (Borrowck(MaybeMovedOut(sub)), _) => {
                self.relate_covariant(&Ty::moved_out(), supertype)?;
                self.relate_covariant(sub, supertype)?;
            }
            (Borrowck(MovedOut), Borrowck(MaybeMovedOut(_))) => {}
            (_, Borrowck(MaybeMovedOut(sup))) => self.relate_covariant(subtype, sup)?,

            (
                Borrowck(TwoPhaseLoan {
                    shared_for: sub_shared_for,
                    current: sub_current,
                    promised: sub_promised,
                    wrapped: sub_wrapped,
                }),
                Borrowck(TwoPhaseLoan {
                    shared_for: sup_shared_for,
                    current: sup_current,
                    promised: sup_promised,
                    wrapped: sup_wrapped,
                }),
            ) => {
                // Subtype-ReservedLoan
                self.relate_regions(Variance::Covariant, sub_shared_for, sup_shared_for)?;
                self.without_shared_loans(|this| {
                    this.relate_contravariant(sub_promised, sup_promised)?;
                    this.relate_covariant(sub_current, sup_current)
                })?;
                self.relate_covariant(sub_wrapped, sup_wrapped)?;
            }
            (
                Borrowck(TwoPhaseLoan {
                    shared_for,
                    current,
                    promised,
                    wrapped,
                }),
                _,
            ) => {
                // Subtype-ReservedLoan-Activate.
                self.require_dead(shared_for)?;
                let borrow = Ref(
                    RefKind::Mut,
                    shared_for.clone(),
                    current.clone(),
                    Some(promised.clone()),
                )
                .into_ty();
                self.without_shared_loans(|this| this.forgettable(&borrow, false))?;
                self.relate_covariant(wrapped, supertype)?;
            }
            (Borrowck(Reserved(sub_shared_for, sub)), Borrowck(Reserved(sup_shared_for, sup))) => {
                // Subtype-ReservedBorrow
                self.relate_regions(Variance::Contravariant, sub_shared_for, sup_shared_for)?;
                self.relate_covariant(sub, sup)?;
            }
            (Borrowck(Reserved(shared_for, inner)), _) => {
                // Subtype-ReservedBorrow-Activate
                self.require_dead(shared_for)?;
                self.relate_covariant(inner, supertype)?;
            }
            (_, Borrowck(Reserved(_, inner))) => {
                // Subtype-ReservedBorrow-Right
                self.relate_covariant(subtype, inner)?;
            }

            (
                Borrowck(Loan(sub_region, sub_ty, sub_kind)),
                Borrowck(Loan(super_region, super_ty, super_kind)),
            ) if sub_kind == super_kind => {
                self.relate_regions(Variance::Contravariant, sub_region, super_region)?;
                if matches!(super_kind, BorrowKind::Shared) {
                    // Subtype-SharedLoan
                    self.inside_shared_loan(super_region.clone(), |this| {
                        this.relate_covariant(sub_ty, super_ty)
                    })?;
                } else {
                    // Subtype-MutableLoan
                    self.relate_covariant(sub_ty, super_ty)?;
                }
            }
            (
                Borrowck(Loan(sub_region, sub_ty, BorrowKind::Shared)),
                Borrowck(Loan(super_region, super_ty, BorrowKind::Mut)),
            ) if !self.inside_fn_ptr => {
                // Subtype-MutableLoan-RightForget and Subtype-SharedLoan-Dead-Left together allow
                // subtyping a shared loan into a mutable loan.
                self.forgettable(subtype, true)?;
                self.relate_regions(Variance::Contravariant, sub_region, super_region)?;
                self.relate_covariant(sub_ty, super_ty)?;
            }
            (Borrowck(Loan(loan_region, inner, kind)), _) => {
                if !self.inside_fn_ptr
                    && matches!(kind, BorrowKind::Shared)
                    && let Some(outer) = self.inside_shared_loans.last().cloned()
                {
                    // Subtype-SharedLoan-Subsumed
                    let outer = outer.move_under_binders(self.left_binders.depth());
                    self.in_subtype_scope(|this| this.require_outlives(&outer, loan_region))?;
                } else {
                    // Subtype-MutableLoan-Dead-Left
                    self.require_dead(loan_region)?;
                }
                self.relate_covariant(inner, supertype)?;
            }
            (_, Borrowck(Loan(region, inner, BorrowKind::Shared))) => {
                // Subtype-SharedLoan-Right
                self.inside_shared_loan(region.clone(), |this| {
                    this.relate_covariant(subtype, inner)
                })?
            }
            (_, Borrowck(Loan(region, inner, BorrowKind::Mut))) if !self.inside_fn_ptr => {
                // Subtype-MutableLoan-RightForget
                self.forgettable(subtype, true)?;
                self.with_assumed_dead(region.clone(), |this| {
                    this.relate_covariant(subtype, inner)
                })?;
            }
            // Subtype-MutableLoan-Right
            (_, Borrowck(Loan(_, inner, _))) => self.relate_covariant(subtype, inner)?,

            (
                Ref(sub_kind, sub_region, sub_current, sub_promised),
                Ref(super_kind, super_region, super_current, super_promised),
            ) if sub_kind == super_kind => {
                self.relate_regions(Variance::Covariant, sub_region, super_region)?;
                self.without_shared_loans(|this| match sub_kind {
                    RefKind::Mut => {
                        // Subtype-MutableBorrow
                        let sub_promised = sub_promised.as_ref().unwrap_or(sub_current);
                        let super_promised = super_promised.as_ref().unwrap_or(super_current);
                        this.relate_covariant(sub_current, super_current)?;
                        this.relate_contravariant(sub_promised, super_promised)
                    }
                    RefKind::Shared => {
                        // Subtype-SharedBorrow
                        assert!(sub_promised.is_none());
                        assert!(super_promised.is_none());
                        this.relate_covariant(sub_current, super_current)
                    }
                })?;
            }
            (Borrowck(Bottom) | Borrowck(MovedOut), Ref(_, region, _, _))
                if !self.inside_fn_ptr =>
            {
                // Subtype-SharedBorrow-Dead-Right / Subtype-MutableBorrow-Dead-Right.
                // MovedOut also satisfies this rule via MovedOut <= Bottom.
                let region = region
                    .clone()
                    .move_from_under_binders(self.right_binders.depth())
                    .ok_or_else(|| Error::unsupported("ending a bound lifetime"))?;
                self.ctx.end_lifetime(self.span, &region)?;
            }

            (RawPtr(sub_ty, RefKind::Shared), RawPtr(super_ty, RefKind::Shared)) => {
                self.relate_covariant(sub_ty, super_ty)?
            }
            (RawPtr(sub_ty, RefKind::Mut), RawPtr(super_ty, RefKind::Mut)) => {
                self.relate_invariant(sub_ty, super_ty)?
            }

            (
                TyKind::TraitType(sub, sub_id, sub_args),
                TyKind::TraitType(sup, sup_id, sup_args),
            ) if sub_id == sup_id => {
                // Couldn't normalize, so we unify the rigid aliases.
                self.relate_trait_preds(&sub.trait_decl_ref, &sup.trait_decl_ref)?;
                self.relate_generic_args(sub_args, sup_args)?;
            }
            (TyKind::DynTrait(sub), TyKind::DynTrait(sup)) => self.relate_dyn_preds(sub, sup)?,

            (TyKind::FnDef(sub), TyKind::FnDef(sup)) => {
                self.under_region_binders(Variance::Contravariant, sub, sup, |this, sub, sup| {
                    match (&*sub.kind, &*sup.kind) {
                        (FnPtrKind::Fun(left_id), FnPtrKind::Fun(right_id))
                            if left_id == right_id => {}
                        (
                            FnPtrKind::Trait(left, left_method),
                            FnPtrKind::Trait(right, right_method),
                        ) if left_method == right_method => {
                            this.relate_trait_preds(&left.trait_decl_ref, &right.trait_decl_ref)?;
                        }
                        _ => this.ctx.raise_incompatible_types(subtype, supertype)?,
                    }
                    // FIXME(completeness): we relate invariantly; could maybe respect param variance?
                    this.relate_generic_args(&sub.generics, &sup.generics)
                })?;
            }
            (FnPtr(sub_sig), FnPtr(super_sig)) => {
                // FIXME(completeness): do proper lifetime unification if their bound variables don't match.
                if !fn_sig_shapes_match(&sub_sig.skip_binder, &super_sig.skip_binder) {
                    return Err(Error::unsupported(
                        "function pointer subtyping between different signature shapes",
                    ));
                }
                self.in_fn_ptr(|this| {
                    // The outlives act like an input, so they behave contravariantly.
                    this.under_region_binders(
                        Variance::Contravariant,
                        sub_sig,
                        super_sig,
                        |this, sub_sig, super_sig| {
                            for (sub_input, super_input) in
                                sub_sig.inputs.iter().zip(&super_sig.inputs)
                            {
                                this.relate_contravariant(sub_input, super_input)?;
                            }
                            this.relate_covariant(&sub_sig.output, &super_sig.output)
                        },
                    )
                })?;
            }
            (Adt(sub_ref), Adt(super_ref)) => {
                let sub_override = subtype.adt_override();
                let super_override = supertype.adt_override();
                let type_decl = self.ctx.get_item(sub_ref.id).ok();
                let type_params = type_decl.map(|decl| &decl.generics);
                let sub_generics = &sub_ref.generics;
                let super_generics = &super_ref.generics;
                if sub_override.is_none() && super_override.is_none() {
                    // Compare generic args.
                    for ((region_id, sub_region), super_region) in sub_generics
                        .regions
                        .iter_enumerated()
                        .zip(&super_generics.regions)
                    {
                        let variance = type_params
                            .map(|params| params[region_id].variance)
                            .unwrap_or(Variance::Covariant);
                        self.relate_regions(variance, sub_region, super_region)?;
                    }
                    self.without_shared_loans(|this| {
                        for ((type_id, sub_ty), super_ty) in sub_generics
                            .types
                            .iter_enumerated()
                            .zip(&super_generics.types)
                        {
                            let variance = type_params
                                .map(|params| params[type_id].variance)
                                .unwrap_or(Variance::Covariant);
                            if sub_ref.is_box() || sub_ref.is_tuple() {
                                this.relate_tys(variance, sub_ty, super_ty)?;
                            } else {
                                // Any ADT param may be used in a function pointer, so
                                // conservatively treat them as if they are.
                                this.in_fn_ptr(|this| this.relate_tys(variance, sub_ty, super_ty))?;
                            }
                        }
                        Ok(())
                    })?;
                } else if sub_ref.is_box() && super_ref.is_box() {
                    // Subtype-Box
                    let projection = ProjectionElem::Deref;
                    let sub_ty =
                        self.typecheck_left(|checker| checker.project_type(subtype, &projection))?;
                    let super_ty = self
                        .typecheck_right(|checker| checker.project_type(supertype, &projection))?;
                    self.relate_covariant(&sub_ty, &super_ty)?;

                    // Above only checks `T` in `Box<T, A>`, so we check `A` too here.
                    self.without_shared_loans(|this| {
                        for ((type_id, sub_ty), super_ty) in sub_generics
                            .types
                            .iter_enumerated()
                            .zip(&super_generics.types)
                            .skip(1)
                        {
                            let variance = type_params
                                .map(|params| params[type_id].variance)
                                .unwrap_or(Variance::Covariant);
                            this.relate_tys(variance, sub_ty, super_ty)?;
                        }
                        Ok(())
                    })?;
                } else {
                    // Field and variant overrides must still respect the ADT's declared variance.
                    self.relate_modulo_loans_and_bottoms(
                        Variance::Covariant,
                        subtype.skip_overrides(),
                        supertype.skip_overrides(),
                    )?;
                    // Also compare the fields' current types.
                    let type_decl =
                        type_decl.expect("an overridden ADT should have a type declaration");
                    let sub_variant = sub_override
                        .as_ref()
                        .and_then(|adt_override| adt_override.variant);
                    let super_variant = super_override
                        .as_ref()
                        .and_then(|adt_override| adt_override.variant);
                    let field_ids = match &type_decl.kind {
                        TypeDeclKind::Struct(fields) | TypeDeclKind::Union(fields) => {
                            fields.indices()
                        }
                        TypeDeclKind::Enum(variants) => match sub_variant {
                            Some(variant)
                                if super_variant.is_none() || super_variant == sub_variant =>
                            {
                                variants[variant].fields.indices()
                            }
                            _ => self.ctx.raise_incompatible_types(subtype, supertype)?,
                        },
                        TypeDeclKind::Opaque | TypeDeclKind::Alias(_) | TypeDeclKind::Error(_) => {
                            return Err(Error::unsupported(format!(
                                "can't access the fields of opaque ADTs: {}",
                                sub_ref.id.with_ctx(&self.ctx.krate().into_fmt()),
                            )));
                        }
                    };
                    for field_id in field_ids {
                        let proj = ProjectionElem::Field(sub_variant, field_id);
                        let sub_ty =
                            self.typecheck_left(|checker| checker.project_type(subtype, &proj))?;
                        let super_ty =
                            self.typecheck_right(|checker| checker.project_type(supertype, &proj))?;
                        self.relate_covariant(&sub_ty, &super_ty)?;
                    }
                }
            }
            (Array(sub_elem, _, _), Array(super_elem, _, _))
            | (Slice(sub_elem, _), Slice(super_elem, _)) => {
                let sub_override = subtype.slice_override();
                let super_override = supertype.slice_override();
                self.relate_covariant(sub_elem, super_elem)?;
                match (sub_override, super_override) {
                    (Some(subo), Some(supo)) if subo.index == supo.index => {
                        self.relate_covariant(&subo.value, &supo.value)?;
                    }
                    _ => {
                        // The symbolic indices differ so we don't know whether the real indices
                        // coincide; we account for both possibilities.
                        if let Some(subo) = sub_override {
                            self.relate_covariant(&subo.value, super_elem)?;
                        }
                        if let Some(supo) = super_override {
                            self.relate_covariant(sub_elem, &supo.value)?;
                        }
                        if let Some(supo) = super_override
                            && let Some(subo) = sub_override
                        {
                            self.relate_covariant(&subo.value, &supo.value)?;
                        }
                    }
                }
            }

            _ => self.ctx.raise_incompatible_types(subtype, supertype)?,
        }
        Ok(())
    }

    fn relate_contravariant(&mut self, a: &Ty, b: &Ty) -> Result<(), Error> {
        self.with_swapped_binders(|this| this.relate_covariant(b, a))
    }
    pub fn relate_invariant(&mut self, a: &Ty, b: &Ty) -> Result<(), Error> {
        self.relate_covariant(a, b)?;
        self.relate_contravariant(a, b)?;
        Ok(())
    }

    /// Relate generic arguments invariantly.
    fn relate_generic_args(
        &mut self,
        left: &GenericArgs,
        right: &GenericArgs,
    ) -> Result<(), Error> {
        if left.regions.len() != right.regions.len()
            || left.types.len() != right.types.len()
            || left.const_generics.len() != right.const_generics.len()
            || left.trait_refs.len() != right.trait_refs.len()
        {
            return Err(Error::malformed("mismatched generic argument counts"));
        }
        // Trait proof arguments don't have an identity: we don't need to relate them when
        // comparing predicates. Our typechecking has already ensured their well-formedness.
        for (left, right) in left.regions.iter().zip(&right.regions) {
            self.relate_regions(Variance::Invariant, left, right)?;
        }
        for (left, right) in left.types.iter().zip(&right.types) {
            self.relate_invariant(left, right)?;
        }
        for (left, right) in left.const_generics.iter().zip(&right.const_generics) {
            if left != right {
                return Err(Error::malformed(
                    "mismatched const generic in trait predicate",
                ));
            }
        }
        Ok(())
    }

    /// Invariantly relate trait predicates.
    pub fn relate_trait_preds(
        &mut self,
        left: &TraitDeclRef,
        right: &TraitDeclRef,
    ) -> Result<(), Error> {
        if left.id != right.id {
            return Err(Error::malformed("mismatched trait predicates"));
        }
        self.relate_generic_args(&left.generics, &right.generics)
    }

    pub fn relate_poly_trait_preds(
        &mut self,
        left: &PolyTraitDeclRef,
        right: &PolyTraitDeclRef,
    ) -> Result<(), Error> {
        self.under_region_binders(Variance::Invariant, left, right, |this, left, right| {
            this.relate_trait_preds(left, right)
        })
    }

    /// Covariantly relate `dyn Trait` predicates.
    fn relate_dyn_preds(&mut self, sub: &DynPredicate, sup: &DynPredicate) -> Result<(), Error> {
        let left = &sub.binder.params;
        let right = &sup.binder.params;
        // The outlive on `sub` must imply the one on `sup`; it behaves like an output.
        self.under_binders(Variance::Covariant, left, right, |this| {
            this.relate_invariant(&sub.binder.skip_binder, &sup.binder.skip_binder)?;
            Ok(())
        })
    }
}

/// Compute joins and meets.
pub struct TypeJoiner<'a, T: ?Sized> {
    ctx: &'a mut T,
    span: Span,
    inside_fn_ptr: bool,
    left_binders: BindingStack<GenericParams>,
    right_binders: BindingStack<GenericParams>,
}

impl<'a, 'k, T: TypecheckCtx<'k>> TypeJoiner<'a, T> {
    pub fn new(ctx: &'a mut T, span: Span) -> Self {
        let left_binders = BindingStack::new(ctx.ambient_generics().clone());
        let right_binders = left_binders.clone();
        Self::with_binders(ctx, span, false, left_binders, right_binders)
    }

    pub fn with_binders(
        ctx: &'a mut T,
        span: Span,
        inside_fn_ptr: bool,
        left_binders: BindingStack<GenericParams>,
        right_binders: BindingStack<GenericParams>,
    ) -> Self {
        Self {
            ctx,
            span,
            inside_fn_ptr,
            left_binders,
            right_binders,
        }
    }

    fn under_fn_ptr_binders<U, R>(
        &mut self,
        left: &RegionBinder<U>,
        right: &RegionBinder<U>,
        f: impl FnOnce(&mut Self, &U, &U) -> Result<R, (Ty, Ty)>,
    ) -> Result<R, (Ty, Ty)> {
        debug_assert_eq!(left.regions.len(), right.regions.len());
        let inside_fn_ptr = mem::replace(&mut self.inside_fn_ptr, true);
        self.left_binders.push(left.to_params());
        self.right_binders.push(right.to_params());
        let result = f(self, &left.skip_binder, &right.skip_binder);
        self.left_binders.pop();
        self.right_binders.pop();
        self.inside_fn_ptr = inside_fn_ptr;
        result
    }

    /// Compare two types from the left operand's scope (e.g. an element and its override).
    fn in_left_scope<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = mem::replace(&mut self.right_binders, self.left_binders.clone());
        let result = f(self);
        self.right_binders = saved;
        result
    }

    /// Compare two types from the right operand's scope.
    fn in_right_scope<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let saved = mem::replace(&mut self.left_binders, self.right_binders.clone());
        let result = f(self);
        self.left_binders = saved;
        result
    }

    /// Any ADT param may be used in a function pointer, so we must conservatively treat them as if
    /// they are (except for boxes and tuples).
    fn in_adt_type_args<R>(&mut self, tref: &TypeDeclRef, f: impl FnOnce(&mut Self) -> R) -> R {
        let inside_fn_ptr = self.inside_fn_ptr;
        self.inside_fn_ptr |= !tref.is_box() && !tref.is_tuple();
        let result = f(self);
        self.inside_fn_ptr = inside_fn_ptr;
        result
    }

    fn join_regions(&mut self, left: &Region, right: &Region) -> Region {
        if left == right {
            left.clone()
        } else {
            self.ctx.fresh_region(self.span)
        }
    }

    /// Replace all non-bound regions with fresh ones.
    fn freshen<U: TyVisitable>(&mut self, mut val: U) -> U {
        struct Freshen<F> {
            fresh_region: F,
            depth: DeBruijnId,
        }
        impl<F: FnMut() -> Region> VarsVisitor for Freshen<F> {
            fn visit_static_region(&mut self) -> Option<Region> {
                Some((self.fresh_region)())
            }
            fn visit_erased_region(&mut self) -> Option<Region> {
                Some((self.fresh_region)())
            }
            fn visit_region_var(&mut self, var: RegionDbVar) -> Option<Region> {
                // `visit_vars` already protects binders inside the proof; also protect the
                // enclosing binders we're currently joining under.
                var.move_out_from_depth(self.depth)?;
                Some((self.fresh_region)())
            }
        }
        val.visit_vars(&mut Freshen {
            depth: self.left_binders.depth(),
            fresh_region: || self.ctx.fresh_region(self.span),
        });
        val
    }

    /// Wrap `inner` in a loan, merging directly-nested loans.
    fn wrap_in_loan(&mut self, mut region: Region, mut inner: Ty, mut kind: BorrowKind) -> Ty {
        while let TyKind::Borrowck(BorrowckTy::Loan(inner_region, inner_ty, inner_kind)) =
            inner.kind()
        {
            region = self.join_regions(&region, inner_region);
            kind = kind.strongest(*inner_kind).unwrap_or(BorrowKind::Mut);
            inner = inner_ty.clone();
        }
        inner.take_loan(region, kind)
    }

    /// Freshen the `'a` in `dyn Trait + 'a`, the only non-invariant parameter of a `dyn Trait` type.
    fn freshen_dyn_lifetime(&mut self, pred: &DynPredicate) -> Ty {
        let mut pred = pred.clone();
        for bound in &mut pred.binder.params.outlives {
            if bound.skip_binder.0.is_lub() {
                bound.skip_binder.1 = self.ctx.fresh_region(self.span);
            }
        }
        TyKind::DynTrait(pred).into_ty()
    }

    /// Construct a type `out` such that both `left` and `right` may be subtyped into `out`. This
    /// is only a candidate such type; subtyping still needs to be checked. Extra invariant: the
    /// output type does not contain slice overrides.
    /// FIXME: (actually not fully true but we don't rely on that anyway).
    pub fn join(&mut self, left: &Ty, right: &Ty) -> Result<Ty, (Ty, Ty)> {
        use BorrowckTy::*;
        use TyKind::*;

        let mkerr = || (left.clone(), right.clone());
        if left == right && !left.type_info().has_slice_override() {
            return Ok(left.clone());
        }

        let left_kind = left.skip_overrides().kind();
        let right_kind = right.skip_overrides().kind();
        Ok(match (left_kind, right_kind) {
            // Activate reserved borrows first: we don't want them to end up in a `MaybeMovedOut`.
            (Borrowck(Reserved(_, inner)), _) => self.join(inner, right)?,
            (_, Borrowck(Reserved(_, inner))) => self.join(left, inner)?,

            (Borrowck(Bottom), Borrowck(MovedOut)) | (Borrowck(MovedOut), Borrowck(Bottom)) => {
                Ty::bottom()
            }
            (Borrowck(MovedOut), _) => right.clone().maybe_moved_out(),
            (_, Borrowck(MovedOut)) => left.clone().maybe_moved_out(),
            (Borrowck(MaybeMovedOut(left)), Borrowck(MaybeMovedOut(right))) => {
                self.join(left, right)?.maybe_moved_out()
            }
            (Borrowck(MaybeMovedOut(inner)), _) => self.join(inner, right)?.maybe_moved_out(),
            (_, Borrowck(MaybeMovedOut(inner))) => self.join(left, inner)?.maybe_moved_out(),

            (TraitType(left_ref, left_id, _), TraitType(right_ref, right_id, _))
                if left_id == right_id && left_ref.trait_id() == right_ref.trait_id() =>
            {
                left.clone()
            }

            // We activate on join, for simplicity.
            (Borrowck(TwoPhaseLoan { wrapped, .. }), _) => self.join(wrapped, right)?,
            (_, Borrowck(TwoPhaseLoan { wrapped, .. })) => self.join(left, wrapped)?,
            (
                Borrowck(Loan(left_region, left_ty, left_kind)),
                Borrowck(Loan(right_region, right_ty, right_kind)),
            ) => {
                let kind = left_kind.strongest(*right_kind).unwrap_or(BorrowKind::Mut);
                let region = self.join_regions(left_region, right_region);
                let inner = self.join(left_ty, right_ty)?;
                self.wrap_in_loan(region, inner, kind)
            }
            (Borrowck(Loan(region, inner, kind)), _) => {
                let inner = self.join(inner, right)?;
                self.wrap_in_loan(region.clone(), inner, *kind)
            }
            (_, Borrowck(Loan(region, inner, kind))) => {
                let inner = self.join(left, inner)?;
                self.wrap_in_loan(region.clone(), inner, *kind)
            }

            (Borrowck(Bottom), _) | (_, Borrowck(Bottom)) => Ty::bottom(),

            (
                Ref(left_kind, left_region, left_current, left_promised),
                Ref(right_kind, right_region, right_current, right_promised),
            ) if left_kind == right_kind => {
                let region = self.join_regions(left_region, right_region);
                let current = self.join(left_current, right_current)?;
                let promised = match left_kind {
                    RefKind::Shared => None,
                    RefKind::Mut => {
                        let left_promised = left_promised.as_ref().unwrap_or(left_current);
                        let right_promised = right_promised.as_ref().unwrap_or(right_current);
                        let promised = self.meet(left_promised, right_promised)?;
                        (promised != current).then_some(promised)
                    }
                };
                Ref(*left_kind, region, current, promised).into_ty()
            }
            (RawPtr(left, left_kind), RawPtr(right, right_kind)) if left_kind == right_kind => {
                RawPtr(self.join(left, right)?, *left_kind).into_ty()
            }
            (DynTrait(left), DynTrait(_)) => self.freshen_dyn_lifetime(left),
            (FnPtr(left), FnPtr(right))
                if left.regions.len() == right.regions.len()
                    && fn_sig_shapes_match(&left.skip_binder, &right.skip_binder) =>
            {
                let signature = self.under_fn_ptr_binders(left, right, |this, left, right| {
                    let mut signature = left.clone();
                    for (left, right) in signature.inputs.iter_mut().zip(&right.inputs) {
                        *left = this.meet(left, right)?;
                    }
                    signature.output = this.join(&signature.output, &right.output)?;
                    Ok(signature)
                })?;
                FnPtr(left.map_ref(|_| signature)).into_ty()
            }
            (Adt(left_ref), Adt(right_ref)) if left_ref.id == right_ref.id => {
                let left_override = left.adt_override();
                let right_override = right.adt_override();
                let type_decl = self.ctx.get_item(left_ref.id).ok();
                let type_params = type_decl.map(|decl| &decl.generics);
                let mut joined_ref = left_ref.clone();
                for ((region_id, joined), right) in joined_ref
                    .generics
                    .regions
                    .iter_mut_enumerated()
                    .zip(&right_ref.generics.regions)
                {
                    let param_variance = type_params
                        .map(|params| params[region_id].variance)
                        .unwrap_or(Variance::Covariant);
                    match param_variance {
                        Variance::Covariant
                        | Variance::Contravariant
                        | Variance::Invariant
                        | Variance::Unknown => *joined = self.join_regions(joined, right),
                        Variance::Bivariant => panic!("found a bivariant type param"),
                    }
                }
                for ((type_id, joined), right) in joined_ref
                    .generics
                    .types
                    .iter_mut_enumerated()
                    .zip(&right_ref.generics.types)
                {
                    let param_variance = type_params
                        .map(|params| params[type_id].variance)
                        .unwrap_or(Variance::Covariant);
                    *joined = self.in_adt_type_args(left_ref, |this| {
                        Ok(match param_variance {
                            Variance::Covariant => this.join(joined, right)?,
                            Variance::Contravariant => this.meet(joined, right)?,
                            Variance::Invariant | Variance::Unknown => {
                                if joined == right {
                                    joined.clone()
                                } else {
                                    return Err((joined.clone(), right.clone()));
                                }
                            }
                            Variance::Bivariant => panic!("found a bivariant type param"),
                        })
                    })?;
                }
                if joined_ref.generics.regions != left_ref.generics.regions
                    || joined_ref.generics.types != left_ref.generics.types
                {
                    // The generics changed so the proofs may need changing too. We freshen the
                    // regions and let wf checking constrain them later.
                    joined_ref.generics.trait_refs = self.freshen(joined_ref.generics.trait_refs);
                }
                if left_override.is_none() && right_override.is_none() {
                    Adt(joined_ref).into_ty()
                } else {
                    let type_decl =
                        type_decl.expect("an overridden ADT should have a type declaration");
                    let left_variant = left_override
                        .as_ref()
                        .and_then(|adt_override| adt_override.variant);
                    let right_variant = right_override
                        .as_ref()
                        .and_then(|adt_override| adt_override.variant);
                    let joined_base = Adt(joined_ref.clone()).into_ty();
                    if left_variant == right_variant {
                        let variant = left_variant;
                        let field_ids: Vec<_> = match &type_decl.kind {
                            // The overrides of a Box apply to its pointee, not the fields of the
                            // opaque struct it is made of.
                            _ if left_ref.is_box() => vec![FieldId::ZERO],
                            TypeDeclKind::Struct(fields) | TypeDeclKind::Union(fields) => {
                                fields.indices().collect()
                            }
                            TypeDeclKind::Enum(variants) => {
                                variants[variant.unwrap()].fields.indices().collect()
                            }
                            TypeDeclKind::Opaque
                            | TypeDeclKind::Alias(_)
                            | TypeDeclKind::Error(_) => return Err(mkerr()),
                        };
                        let mut field_types = IndexMap::new();
                        for field_id in field_ids {
                            let proj = if left_ref.is_box() {
                                ProjectionElem::Deref
                            } else {
                                ProjectionElem::Field(variant, field_id)
                            };
                            let base_field = TypeChecker::in_scope(
                                self.ctx,
                                self.span,
                                self.inside_fn_ptr,
                                &mut self.left_binders,
                                |checker| checker.project_type(&joined_base, &proj),
                            )
                            .map_err(|_| mkerr())?;
                            let left_field = TypeChecker::in_scope(
                                self.ctx,
                                self.span,
                                self.inside_fn_ptr,
                                &mut self.left_binders,
                                |checker| checker.project_type(left, &proj),
                            )
                            .map_err(|_| mkerr())?;
                            let right_field = TypeChecker::in_scope(
                                self.ctx,
                                self.span,
                                self.inside_fn_ptr,
                                &mut self.right_binders,
                                |checker| checker.project_type(right, &proj),
                            )
                            .map_err(|_| mkerr())?;
                            let joined = self.join(&left_field, &right_field)?;
                            if joined != base_field {
                                field_types.insert(field_id, joined);
                            }
                        }
                        if variant.is_some() || !field_types.is_empty() {
                            Borrowck(AdtOverride(
                                joined_base,
                                crate::ast::AdtOverride {
                                    variant,
                                    field_types,
                                },
                            ))
                            .into_ty()
                        } else {
                            joined_base
                        }
                    } else {
                        let hoisted_left = left.hoist_loans(|| self.ctx.fresh_region(self.span));
                        let hoisted_right = right.hoist_loans(|| self.ctx.fresh_region(self.span));
                        if &hoisted_left == left && &hoisted_right == right {
                            if left.type_info().has_moved_out()
                                || right.type_info().has_moved_out()
                                || left.type_info().has_bottom()
                                || right.type_info().has_bottom()
                            {
                                Ty::bottom()
                            } else {
                                joined_base
                                    .replace_erased_regions(|| self.ctx.fresh_region(self.span))
                            }
                        } else {
                            self.join(&hoisted_left, &hoisted_right)?
                        }
                    }
                }
            }
            (Array(left_ty, left_len, left_sized), Array(right_ty, right_len, _))
                if left_len == right_len =>
            {
                let mut left_ty = left_ty.clone();
                if let Some(override_) = left.slice_override() {
                    left_ty = self.in_left_scope(|this| this.join(&left_ty, &override_.value))?;
                }
                let mut right_ty = right_ty.clone();
                if let Some(override_) = right.slice_override() {
                    right_ty =
                        self.in_right_scope(|this| this.join(&right_ty, &override_.value))?;
                }
                Array(
                    self.join(&left_ty, &right_ty)?,
                    left_len.clone(),
                    left_sized.clone(),
                )
                .into_ty()
            }
            (Slice(left_ty, left_sized), Slice(right_ty, _)) => {
                let mut left_ty = left_ty.clone();
                if let Some(override_) = left.slice_override() {
                    left_ty = self.in_left_scope(|this| this.join(&left_ty, &override_.value))?;
                }
                let mut right_ty = right_ty.clone();
                if let Some(override_) = right.slice_override() {
                    right_ty =
                        self.in_right_scope(|this| this.join(&right_ty, &override_.value))?;
                }
                Slice(self.join(&left_ty, &right_ty)?, left_sized.clone()).into_ty()
            }
            _ => return Err(mkerr()),
        })
    }

    /// The dual of `join`: construct a candidate type `out` that may subtype into both `left` and
    /// `right`.
    // FIXME: can this be deduplicated with join?
    fn meet(&mut self, left: &Ty, right: &Ty) -> Result<Ty, (Ty, Ty)> {
        use BorrowckTy::*;
        use TyKind::*;

        let mkerr = || (left.clone(), right.clone());
        if left == right && !left.type_info().has_slice_override() {
            return Ok(left.clone());
        }

        let left_kind = left.skip_overrides().kind();
        let right_kind = right.skip_overrides().kind();
        Ok(match (left_kind, right_kind) {
            (Borrowck(Bottom), _) => right.clone(),
            (_, Borrowck(Bottom)) => left.clone(),
            (Borrowck(MovedOut), Borrowck(MaybeMovedOut(_)))
            | (Borrowck(MaybeMovedOut(_)), Borrowck(MovedOut)) => Ty::moved_out(),
            (Borrowck(MaybeMovedOut(left)), Borrowck(MaybeMovedOut(right))) => {
                self.meet(left, right)?.maybe_moved_out()
            }
            (Borrowck(MaybeMovedOut(inner)), _) => self.meet(inner, right)?,
            (_, Borrowck(MaybeMovedOut(inner))) => self.meet(left, inner)?,

            (
                Borrowck(Loan(left_region, left_ty, left_kind)),
                Borrowck(Loan(right_region, right_ty, right_kind)),
            ) if let Some(kind) = left_kind.weakest(*right_kind) => {
                let region = self.join_regions(left_region, right_region);
                let inner = self.meet(left_ty, right_ty)?;
                self.wrap_in_loan(region, inner, kind)
            }
            (Borrowck(Loan(_, inner, _)), _) => self.meet(inner, right)?,
            (_, Borrowck(Loan(_, inner, _))) => self.meet(left, inner)?,

            (
                Ref(left_kind, left_region, left_current, left_promised),
                Ref(right_kind, right_region, right_current, right_promised),
            ) if left_kind == right_kind => {
                let region = self.join_regions(left_region, right_region);
                let current = self.meet(left_current, right_current)?;
                let promised = match left_kind {
                    RefKind::Shared => None,
                    RefKind::Mut => {
                        let left_promised = left_promised.as_ref().unwrap_or(left_current);
                        let right_promised = right_promised.as_ref().unwrap_or(right_current);
                        let promised = self.join(left_promised, right_promised)?;
                        (promised != current).then_some(promised)
                    }
                };
                Ref(*left_kind, region, current, promised).into_ty()
            }
            (DynTrait(left), DynTrait(_)) => self.freshen_dyn_lifetime(left),
            (FnPtr(left), FnPtr(right))
                if left.regions.len() == right.regions.len()
                    && fn_sig_shapes_match(&left.skip_binder, &right.skip_binder) =>
            {
                let signature = self.under_fn_ptr_binders(left, right, |this, left, right| {
                    let mut signature = left.clone();
                    for (left, right) in signature.inputs.iter_mut().zip(&right.inputs) {
                        *left = this.join(left, right)?;
                    }
                    signature.output = this.meet(&signature.output, &right.output)?;
                    Ok(signature)
                })?;
                FnPtr(left.map_ref(|_| signature)).into_ty()
            }
            (RawPtr(left_ty, RefKind::Shared), RawPtr(right_ty, RefKind::Shared)) => {
                RawPtr(self.meet(left_ty, right_ty)?, RefKind::Shared).into_ty()
            }

            (Adt(left_ref), Adt(right_ref))
                if left_ref.id == right_ref.id
                    && left.adt_override().is_none()
                    && right.adt_override().is_none() =>
            {
                let type_decl = self.ctx.get_item(left_ref.id).ok();
                let type_params = type_decl.map(|decl| &decl.generics);
                let mut met_ref = left_ref.clone();
                for ((region_id, met), right) in met_ref
                    .generics
                    .regions
                    .iter_mut_enumerated()
                    .zip(&right_ref.generics.regions)
                {
                    let variance = type_params
                        .map(|params| params[region_id].variance)
                        .unwrap_or(Variance::Covariant);
                    if variance != Variance::Bivariant {
                        *met = self.join_regions(met, right);
                    }
                }
                for ((type_id, met), right) in met_ref
                    .generics
                    .types
                    .iter_mut_enumerated()
                    .zip(&right_ref.generics.types)
                {
                    let variance = type_params
                        .map(|params| params[type_id].variance)
                        .unwrap_or(Variance::Covariant);
                    *met = self.in_adt_type_args(left_ref, |this| {
                        Ok(match variance {
                            Variance::Covariant => this.meet(met, right)?,
                            Variance::Contravariant => this.join(met, right)?,
                            Variance::Invariant | Variance::Unknown => {
                                if met == right {
                                    met.clone()
                                } else {
                                    return Err((met.clone(), right.clone()));
                                }
                            }
                            Variance::Bivariant => met.clone(),
                        })
                    })?;
                }
                if met_ref.generics.regions != left_ref.generics.regions
                    || met_ref.generics.types != left_ref.generics.types
                {
                    // The generics changed so the proofs may need changing too. We freshen the
                    // regions and let wf checking constrain them later.
                    met_ref.generics.trait_refs = self.freshen(met_ref.generics.trait_refs);
                }
                Adt(met_ref).into_ty()
            }
            (Array(left_ty, left_len, left_sized), Array(right_ty, right_len, _))
                if left_len == right_len =>
            {
                let mut left_ty = left_ty.clone();
                if let Some(override_) = left.slice_override() {
                    left_ty = self.in_left_scope(|this| this.meet(&left_ty, &override_.value))?;
                }
                let mut right_ty = right_ty.clone();
                if let Some(override_) = right.slice_override() {
                    right_ty =
                        self.in_right_scope(|this| this.meet(&right_ty, &override_.value))?;
                }
                Array(
                    self.meet(&left_ty, &right_ty)?,
                    left_len.clone(),
                    left_sized.clone(),
                )
                .into_ty()
            }
            (Slice(left_ty, left_sized), Slice(right_ty, _)) => {
                let mut left_ty = left_ty.clone();
                if let Some(override_) = left.slice_override() {
                    left_ty = self.in_left_scope(|this| this.meet(&left_ty, &override_.value))?;
                }
                let mut right_ty = right_ty.clone();
                if let Some(override_) = right.slice_override() {
                    right_ty =
                        self.in_right_scope(|this| this.meet(&right_ty, &override_.value))?;
                }
                Slice(self.meet(&left_ty, &right_ty)?, left_sized.clone()).into_ty()
            }
            _ => return Err(mkerr()),
        })
    }
}
