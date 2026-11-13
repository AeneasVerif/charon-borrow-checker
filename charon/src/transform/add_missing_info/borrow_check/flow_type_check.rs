use itertools::Itertools;
use petgraph::{
    graphmap::DiGraphMap,
    visit::{Dfs, Walker},
};
use std::{
    mem,
    ops::{
        ControlFlow::{self, Break, Continue},
        Index,
    },
};

use crate::{ast::*, formatter::IntoFormatter, pretty::FmtWithCtx};

use super::{Error, ResultExt, result_to_flow};

fn fn_sig_shapes_match(left: &FunSig, right: &FunSig) -> bool {
    left.is_unsafe == right.is_unsafe
        && left.abi == right.abi
        && left.is_variadic == right.is_variadic
        && left.inputs.len() == right.inputs.len()
}

/// The context needed to typecheck values. Always check for well-formedness before computing the
/// type or normalizing a value. We maintain the invariant that values are normalized.
pub(super) trait TypecheckCtx<'krate>: Sized {
    fn krate(&self) -> &'krate TranslatedCrate;
    fn ambient_generics(&self) -> &GenericParams;

    fn get_item<Id>(&self, id: Id) -> Result<&'krate <TranslatedCrate as Index<Id>>::Output, Error>
    where
        Id: Idx + Into<ItemId>,
        TranslatedCrate: HasIdxMapOf<Id>,
    {
        self.krate()
            .get_idx_map()
            .get(id)
            .ok_or_else(|| Error::Missing(id.into()))
    }

    fn fresh_region(&mut self, span: Span) -> Region;
    fn start_lifetime(&mut self, span: Span, lifetime: &Region) -> Result<(), Error>;
    /// Mark the selected regions as live and ensure they stay live for the duration of the operation.
    fn with_live_lifetimes<R>(
        &mut self,
        span: Span,
        regions: &SeqHashSet<Region>,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error>;
    fn end_lifetime(&mut self, span: Span, lifetime: &Region) -> Result<(), Error>;
    fn require_outlives(
        &mut self,
        span: Span,
        longer: &Region,
        shorter: &Region,
    ) -> Result<(), Error>;

    fn type_of_local(&self, local_id: LocalId) -> Ty;
    fn take_borrow(
        &mut self,
        span: Span,
        place: &Place,
        lifetime: Region,
        kind: BorrowKind,
    ) -> Result<Ty, Error>;
    fn lifetime_outlives_dont_observe_absent(&self, longer: &Region, shorter: &Region) -> bool;
    fn raise_incompatible_types(&mut self, subtype: &Ty, supertype: &Ty) -> Result<!, Error>;

    fn project_type(
        &mut self,
        span: Span,
        ty: &Ty,
        projection: &ProjectionElem,
    ) -> Result<Ty, Error> {
        self.typecheck(span).project_type(ty, projection)
    }

    /// Reset every type stored in `place` to the corresponding type in the current state,
    /// except with loans removed.
    fn reset_place_types(&mut self, span: Span, place: &mut Place) -> Result<(), Error> {
        // TODO: add inference vars at all subplaces so we don't have to mutate them.
        if let PlaceKind::Projection(subplace, ..) = &mut place.kind {
            self.reset_place_types(span, subplace)?;
        }
        place.ty = self
            .type_of_place(span, place)?
            .without_unindirected_loans();
        Ok(())
    }

    fn typecheck(&mut self, span: Span) -> TypeChecker<'_, Self> {
        TypeChecker::new(self, span)
    }
    fn subtypecheck(&mut self, span: Span) -> SubtypeChecker<'_, Self> {
        SubtypeChecker::new(self, span)
    }

    fn ensure_subtype(&mut self, span: Span, subtype: &Ty, supertype: &Ty) -> Result<(), Error> {
        self.subtypecheck(span).relate_covariant(subtype, supertype)
    }

    /// Typecheck this value.
    fn check_wf<U: AstVisitable>(&mut self, span: Span, value: &U) -> Result<(), Error> {
        self.typecheck(span).check_wf(value)
    }

    /// Prove an outlives predicate using the assumptions in scope. Obligations involving outer
    /// regions will use `require_outlives` instead.
    fn prove_outlives_in_scope(
        &mut self,
        span: Span,
        binders: &BindingStack<GenericParams>,
        longer: &Region,
        shorter: &Region,
    ) -> Result<(), Error> {
        if shorter.is_lub() {
            return Err(Error::malformed(
                "a LUB lifetime cannot appear on the right-hand side of an outlives predicate",
            ));
        }
        if longer.is_erased() || shorter.is_erased() {
            return Err(Error::borrow_check(
                "can't relate erased lifetimes to other lifetimes",
            ));
        }
        let mut normalizer = TypeChecker {
            ctx: self,
            span,
            binders: binders.clone(),
            // This checker only normalizes; it does not perform subtyping.
            inside_fn_ptr: false,
        };

        if let Region::Lub(ty) = longer
            && !matches!(ty.kind(), TyKind::TypeVar(_) | TyKind::TraitType(..))
        {
            let predicates =
                normalizer.normalize_outlives(&OutlivesPred(longer.clone(), shorter.clone()))?;
            for OutlivesPred(longer, shorter) in predicates {
                self.prove_outlives_in_scope(span, binders, &longer, &shorter)?;
            }
            return Ok(());
        }

        let mut assumptions = Vec::new();

        assumptions.extend(binders.iter_enumerated().flat_map(|(depth, params)| {
            params.outlives.iter().filter_map(move |pred| {
                pred.clone()
                    .move_under_binders(depth)
                    .skip_binder
                    .move_from_under_binder()
            })
        }));

        if let Region::Lub(ty) = longer
            && let TyKind::TraitType(proof, type_id, args) = ty.kind()
            && let Ok(decl) = normalizer.ctx.get_item(proof.trait_id())
        {
            // The type being outlived is an associated type, which may have some outlives
            // constraints coming from the trait.
            // FIXME(completeness): Very partial, we don't do any kind of clever searching here.
            let mut declared_outlives = decl.generics.outlives.clone().substitute_with_tref(proof);
            if let Some(assoc) = decl.types.get(*type_id) {
                let assoc = assoc.clone().substitute_with_tref(proof);
                declared_outlives.extend(assoc.params.outlives.substitute(args));
            }
            normalizer.normalize(&mut declared_outlives)?;
            assumptions.extend(
                declared_outlives
                    .into_iter()
                    .filter_map(|pred| pred.skip_binder.move_from_under_binder()),
            );
        }

        let assumptions: Vec<_> = assumptions
            .iter()
            .map(|pred| normalizer.normalize_outlives(pred))
            .flatten_ok()
            .try_collect()?;

        // Using the outlives in scope, find lifetimes known to be shorter than this one.
        // FIXME(completeness): This is partial: for<'a where 'a: 'x> for <'b where 'y: 'b> could
        // use `'x: 'y` coming from the body outlives graph, but we don't.
        // Warning: for<'a> fn(&'a &'x (), &'y &'a ()) implies `'x: 'y` within the binder, but not
        // outside! there could be no such `'a`. So we can't use TransitiveGraph to incrementally
        // compute the full outlives, as it doesn't support removing edges.
        let graph: DiGraphMap<&Region, ()> = {
            let mut graph = DiGraphMap::new();
            graph.add_node(longer);
            for OutlivesPred(longer, shorter) in &assumptions {
                graph.add_edge(longer, shorter, ());
            }
            for region in graph.nodes().collect_vec() {
                graph.add_edge(&Region::Static, region, ());
            }
            graph
        };

        // Lifetimes shorter than `longer`.
        let shorters = Dfs::new(&graph, longer)
            .iter(&graph)
            .cloned()
            .collect::<SeqHashSet<_>>();
        // Lifetimes longer than `shorter`.
        let reversed = petgraph::visit::Reversed(&graph);
        let longers = Dfs::new(reversed, shorter)
            .iter(reversed)
            .cloned()
            .collect::<SeqHashSet<_>>();

        if shorters.contains(shorter) || shorters.contains(&Region::Static) {
            return Ok(());
        }

        // Now we move to the level of the outer binder.
        let depth = binders.depth();
        let outer_shorters = shorters
            .iter()
            .filter_map(|r| Some((r, r.clone().move_from_under_binders(depth)?)))
            .collect_vec();
        let outer_longers = longers
            .iter()
            .filter_map(|r| Some((r, r.clone().move_from_under_binders(depth)?)))
            .collect_vec();

        // Here we tentatively combine the body outlives graph with the in-scope outlives. Still
        // not complete.
        if outer_shorters.iter().any(|(_, a)| {
            outer_longers
                .iter()
                .any(|(_, b)| self.lifetime_outlives_dont_observe_absent(a, b))
        }) {
            return Ok(());
        }

        // Infer an outer obligation only if there is a weakest choice. For example, if `'a` is
        // bound then proving 'x: 'a under 'y: 'a reduces to 'x: 'y. With incomparable bounds 'y:
        // 'a and 'z: 'a, we must not arbitrarily require 'x: 'y or 'x: 'z.
        let reaches = |a, b| petgraph::algo::has_path_connecting(&graph, a, b, None);
        let longer = outer_shorters
            .iter()
            .find(|(a, _)| outer_shorters.iter().all(|(b, _)| reaches(*a, *b)));
        let shorter = outer_longers
            .iter()
            .find(|(a, _)| outer_longers.iter().all(|(b, _)| reaches(*b, *a)));
        let (Some((_, longer)), Some((_, shorter))) = (longer, shorter) else {
            return Err(Error::unsupported("higher-ranked outlives predicates"));
        };
        self.require_outlives(span, longer, shorter)
    }

    fn join_tys(&mut self, span: Span, left: &Ty, right: &Ty) -> Result<Ty, (Ty, Ty)> {
        TypeJoiner::new(self, span).join(left, right)
    }

    /// Forget an index override on a slice/array by joining it back into the element type.
    fn fold_slice_override(&mut self, span: Span, ty: &Ty) -> Result<Ty, (Ty, Ty)> {
        self.typecheck(span).fold_slice_override(ty)
    }

    fn type_of_place(&mut self, span: Span, place: &Place) -> Result<Ty, Error> {
        self.typecheck(span)
            .type_of_place(place)
            .ignore_missing(place.ty().clone())
    }

    fn type_of_rvalue(
        &mut self,
        span: Span,
        rvalue: &Rvalue,
        expected_ty: &Ty,
    ) -> Result<Ty, Error> {
        self.check_wf(span, rvalue)?;
        self.typecheck(span)
            .type_of_rvalue(rvalue)
            .ignore_missing(expected_ty.clone())
    }

    fn type_of_call_output(
        &mut self,
        span: Span,
        call: &Call,
        expected_ty: &Ty,
    ) -> Result<Ty, Error> {
        self.check_wf(span, call)?;
        self.typecheck(span)
            .type_of_call_output(call)
            .ignore_missing(expected_ty.clone())
    }
}

/// A type context just for normalizing values. Panics if an unsupported operation is tried.
pub(super) struct NormalizationCtx<'a> {
    pub krate: &'a TranslatedCrate,
    pub generics: &'a GenericParams,
}

impl<'krate> TypecheckCtx<'krate> for NormalizationCtx<'krate> {
    fn krate(&self) -> &'krate TranslatedCrate {
        self.krate
    }
    fn ambient_generics(&self) -> &GenericParams {
        self.generics
    }

    fn fresh_region(&mut self, _: Span) -> Region {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn start_lifetime(&mut self, _: Span, _: &Region) -> Result<(), Error> {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn with_live_lifetimes<R>(
        &mut self,
        _: Span,
        _: &SeqHashSet<Region>,
        _: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn end_lifetime(&mut self, _: Span, _: &Region) -> Result<(), Error> {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn require_outlives(&mut self, _: Span, _: &Region, _: &Region) -> Result<(), Error> {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn type_of_local(&self, _: LocalId) -> Ty {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn take_borrow(&mut self, _: Span, _: &Place, _: Region, _: BorrowKind) -> Result<Ty, Error> {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn lifetime_outlives_dont_observe_absent(&self, _: &Region, _: &Region) -> bool {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn raise_incompatible_types(&mut self, _: &Ty, _: &Ty) -> Result<!, Error> {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
}

impl Ty {
    /// Whether this type has any borrow-checker-relevant subtypes.
    pub(super) fn has_borrowck_subtype(&self) -> bool {
        let type_info = self.type_info();
        type_info.has_erased_or_body_regions()
            || type_info.has_static_region()
            || type_info.has_borrowck_override()
            || self.has_escaping_region_var()
            // An unresolved projection may hide lifetimes supplied by an equality assumption.
            // Potentially normalizable trait proofs alone don't make the type relevant.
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
                while let TyKind::Loan(_, inner, kind) = ty.kind() {
                    self.kind = Some(self.kind.map_or(*kind, |previous| {
                        previous.strongest(*kind).unwrap_or(BorrowKind::Mut)
                    }));
                    *ty = inner.clone();
                }
            }
        }

        let mut ty = self;
        let mut wrap_mmo = false;
        if let TyKind::MaybeMovedOut(inner) = ty.kind() {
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

pub struct TypeChecker<'a, T: ?Sized> {
    ctx: &'a mut T,
    span: Span,
    binders: BindingStack<GenericParams>,
    /// Subtyping behaves differently inside a function pointer type.
    inside_fn_ptr: bool,
}

impl<'a, 'k, T: TypecheckCtx<'k>> TypeChecker<'a, T> {
    fn new(ctx: &'a mut T, span: Span) -> Self {
        let binders = BindingStack::new(ctx.ambient_generics().clone());
        Self {
            ctx,
            span,
            binders,
            inside_fn_ptr: false,
        }
    }

    /// Create a temporary typechecker that uses the provided binder scope.
    fn in_scope<R>(
        ctx: &'a mut T,
        span: Span,
        inside_fn_ptr: bool,
        binders: &mut BindingStack<GenericParams>,
        f: impl FnOnce(&mut Self) -> R,
    ) -> R {
        let mut checker = Self {
            ctx,
            span,
            binders: mem::replace(binders, BindingStack::empty()),
            inside_fn_ptr,
        };
        let result = f(&mut checker);
        *binders = checker.binders;
        result
    }

    fn krate(&self) -> &'k TranslatedCrate {
        self.ctx.krate()
    }

    fn under_binder<U, R>(
        &mut self,
        binder: &RegionBinder<U>,
        f: impl FnOnce(&mut Self, &U) -> R,
    ) -> R {
        self.binders.push(binder.to_params());
        let result = f(self, &binder.skip_binder);
        self.binders.pop();
        result
    }

    /// Normalize this type enough to reveal the head constructor.
    /// FIXME: do more than just assoc types: metadata, instanciated type outlives, constants.
    fn whnf(&self, ty: &Ty) -> Result<Ty, Error> {
        struct Whnf<'a, 't, T> {
            tck: &'t TypeChecker<'a, T>,
            steps: usize,
        }
        impl<'k, T: TypecheckCtx<'k>> Whnf<'_, '_, T> {
            fn step(&mut self) -> Result<(), Error> {
                self.steps += 1;
                if self.steps > 128 {
                    return Err(Error::unsupported("associated type normalization overflow"));
                }
                Ok(())
            }

            fn trait_ref(&mut self, tref: &TraitRef) -> Result<TraitRef, Error> {
                self.step()?;
                use TraitRefKind::*;
                let replacement = match &tref.kind {
                    ParentClause(parent, id, args) => {
                        let parent = self.trait_ref(parent)?;
                        let proof = match &parent.kind {
                            TraitImpl(impl_ref) => {
                                let impl_ = self.tck.ctx.get_item(impl_ref.id)?;
                                Some(
                                    impl_.implied_trait_refs[*id]
                                        .clone()
                                        .substitute(&impl_ref.generics),
                                )
                            }
                            BuiltinOrAuto {
                                parent_trait_refs, ..
                            } => Some(parent_trait_refs[*id].clone()),
                            _ => None,
                        };
                        if let Some(proof) = proof {
                            if args.regions.iter().contains(&Region::Erased) {
                                return Err(Error::unsupported("higher-ranked trait predicates"));
                            }
                            Some(proof.0.apply(args.clone()))
                        } else {
                            return Ok(TraitRef::new(
                                ParentClause(parent, *id, args.clone()),
                                tref.trait_decl_ref.clone(),
                            ));
                        }
                    }
                    ItemClause {
                        trait_ref,
                        type_id,
                        generics,
                        clause_id,
                        clause_args,
                    } => {
                        let parent = self.trait_ref(trait_ref)?;
                        if let TraitImpl(impl_ref) = &parent.kind {
                            let impl_ = self.tck.ctx.get_item(impl_ref.id)?;
                            let assoc =
                                impl_.types[*type_id].clone().substitute(&impl_ref.generics);
                            let assoc = assoc.apply(generics);
                            let proof = assoc.implied_trait_refs[*clause_id].clone();
                            if clause_args.regions.iter().contains(&Region::Erased) {
                                return Err(Error::unsupported("higher-ranked trait predicates"));
                            }
                            Some(proof.0.apply(clause_args.clone()))
                        } else {
                            return Ok(TraitRef::new(
                                ItemClause {
                                    trait_ref: parent,
                                    type_id: *type_id,
                                    generics: generics.clone(),
                                    clause_id: *clause_id,
                                    clause_args: clause_args.clone(),
                                },
                                tref.trait_decl_ref.clone(),
                            ));
                        }
                    }
                    _ => None,
                };
                match replacement {
                    Some(replacement) => self.trait_ref(&replacement),
                    None => Ok(tref.clone()),
                }
            }

            // Compare proof paths without their cached predicates: as lifetimes can differ in
            // them.
            fn same_proof(left: &TraitRef, right: &TraitRef) -> bool {
                use TraitRefKind::*;
                match (&left.kind, &right.kind) {
                    (ParentClause(l, li, la), ParentClause(r, ri, ra)) => {
                        li == ri && la == ra && Self::same_proof(l, r)
                    }
                    (Dyn, Dyn) => left == right,
                    _ => left.kind == right.kind,
                }
            }

            fn ty(&mut self, ty: &Ty) -> Result<Ty, Error> {
                let TyKind::TraitType(tref, id, args) = ty.kind() else {
                    return Ok(ty.clone());
                };
                self.step()?;
                let tref = self.trait_ref(tref)?;
                let replacement = match &tref.kind {
                    TraitRefKind::TraitImpl(impl_ref) => {
                        let impl_ = self.tck.ctx.get_item(impl_ref.id)?;
                        let assoc = impl_.types[*id].clone().substitute(&impl_ref.generics);
                        Some(assoc.apply(args).value)
                    }
                    TraitRefKind::BuiltinOrAuto { types, .. } if args.is_empty() => {
                        Some(types[*id].value.clone())
                    }
                    // A bit of best-effort resolution with the constraints in scope.
                    _ if args.is_empty() => 'a: {
                        // Check if this type constraint can be used to normalize our type.
                        let apply = |this: &mut Self,
                                     pred: &RegionBinder<TraitTypeConstraint>,
                                     depth|
                         -> Result<_, Error> {
                            Ok(
                                if pred.skip_binder.trait_ref.trait_id() == tref.trait_id()
                                    && pred.skip_binder.type_id == *id
                                    && let Some(pred) =
                                        pred.skip_binder.clone().move_from_under_binder()
                                    && let pred = pred.move_under_binders(depth)
                                    && Self::same_proof(&this.trait_ref(&pred.trait_ref)?, &tref)
                                {
                                    Some(pred.ty)
                                } else {
                                    None
                                },
                            )
                        };
                        for (depth, params) in self.tck.binders.iter_enumerated() {
                            for pred in &params.trait_type_constraints {
                                if let Some(ty) = apply(self, pred, depth)? {
                                    break 'a Some(ty);
                                }
                            }
                        }
                        // Also look into equalities declared on the traits themselves.
                        let mut ancestor = &tref;
                        while let TraitRefKind::ParentClause(parent, ..) = &ancestor.kind {
                            self.step()?;
                            let decl = self.tck.ctx.get_item(parent.trait_id())?;
                            for pred in decl
                                .generics
                                .trait_type_constraints
                                .clone()
                                .substitute_with_tref(parent)
                            {
                                if let Some(ty) = apply(self, &pred, DeBruijnId::ZERO)? {
                                    break 'a Some(ty);
                                }
                            }
                            ancestor = parent;
                        }
                        // A trait object carries its own equalities.
                        if ancestor.kind.is_dyn()
                            && let Some(self_ty) = ancestor.trait_decl_ref.self_ty(self.tck.krate())
                            && let TyKind::DynTrait(dyn_pred) = self_ty.kind()
                        {
                            let params = &dyn_pred.binder.params;
                            // Only the principal predicate can have assoc type constraints.
                            let principal_pred = &params.trait_clauses[0].trait_;
                            // Don't try handling higher-kinded predicates.
                            if principal_pred.regions.is_empty() {
                                let mut dyn_args = params.identity_args();
                                dyn_args.types[0] = self_ty.clone();
                                dyn_args.trait_refs[0] = PolyTraitRef::empty(ancestor.clone());
                                let predicate =
                                    principal_pred.clone().no_bound_vars().substitute(&dyn_args);
                                if predicate == ancestor.trait_decl_ref {
                                    for pred in
                                        params.trait_type_constraints.clone().substitute(&dyn_args)
                                    {
                                        if let Some(ty) = apply(self, &pred, DeBruijnId::ZERO)? {
                                            break 'a Some(ty);
                                        }
                                    }
                                }
                            }
                        }
                        None
                    }
                    _ => None,
                };
                match replacement {
                    Some(replacement) => self.ty(&replacement),
                    None => Ok(TyKind::TraitType(tref, *id, args.clone()).into_ty()),
                }
            }
        }
        Whnf {
            tck: self,
            steps: 0,
        }
        .ty(ty)
    }

    /// Normalize an outlives predicate. We can be more precise than than `OutlivesPred::normalize`
    /// thanks to crate information.
    fn normalize_outlives(&mut self, pred: &OutlivesPred) -> Result<Vec<OutlivesPred>, Error> {
        struct ExpandSignatures<'a, 'b, T>(&'a mut TypeChecker<'b, T>);
        impl<T> Visitor for ExpandSignatures<'_, '_, T> {
            type Break = Error;
        }
        impl<T> VisitorWithBinderStack for ExpandSignatures<'_, '_, T> {
            fn binder_stack_mut(&mut self) -> &mut BindingStack<GenericParams> {
                &mut self.0.binders
            }
        }
        impl<'k, T: TypecheckCtx<'k>> VisitAstMut for ExpandSignatures<'_, '_, T> {
            fn visit<U: AstVisitable>(&mut self, value: &mut U) -> ControlFlow<Error> {
                VisitWithBinderStack::new(self).visit(value)
            }

            fn visit_ty(&mut self, ty: &mut Ty) -> ControlFlow<Error> {
                match ty.kind() {
                    TyKind::TypeVar(_) | TyKind::TraitType(..) => return Continue(()),
                    TyKind::FnDef(fn_ref) => {
                        let sig = result_to_flow(self.0.under_binder(fn_ref, |this, f| {
                            let sig = this.sig_of_fn_ptr(f)?;
                            Ok(fn_ref.map_ref(|_| sig))
                        }))?;
                        *ty = TyKind::FnPtr(sig).into_ty();
                    }
                    _ => {}
                }
                self.visit_inner(ty)
            }
        }
        let mut pred = pred.clone();
        // Turn `FnDef` into its signature, to get more precise outlives relations.
        ExpandSignatures(self).visit(&mut pred).continue_ok()?;
        Ok(pred.normalize().collect())
    }

    /// Recursively normalize the types inside this value.
    pub fn normalize(&mut self, value: &mut impl AstVisitable) -> Result<(), Error> {
        struct Normalize<'a, 'b, T>(&'a mut TypeChecker<'b, T>);
        impl<T> Visitor for Normalize<'_, '_, T> {
            type Break = Error;
        }
        impl<T> VisitorWithBinderStack for Normalize<'_, '_, T> {
            fn binder_stack_mut(&mut self) -> &mut BindingStack<GenericParams> {
                &mut self.0.binders
            }
        }
        impl<'k, T: TypecheckCtx<'k>> VisitAstMut for Normalize<'_, '_, T> {
            fn visit<U: AstVisitable>(&mut self, value: &mut U) -> ControlFlow<Error> {
                VisitWithBinderStack::new(self).visit(value)
            }
            fn visit_ty(&mut self, ty: &mut Ty) -> ControlFlow<Error> {
                if ty.type_info().is_normalized() {
                    return ControlFlow::Continue(());
                }
                // Normalize before visiting children.
                *ty = result_to_flow(self.0.whnf(ty).ignore_missing(ty.clone()))?;
                self.visit_inner(ty)
            }
        }
        Normalize(self).visit(value).continue_ok()
    }

    /// Substitute generic arguments and normalize the result.
    fn substitute<U: TyVisitable>(&mut self, value: U, generics: &GenericArgs) -> Result<U, Error> {
        let mut value = value.substitute(generics);
        self.normalize(&mut value)?;
        Ok(value)
    }

    /// Compute the type of the selected subplace ot `ty`. The output is normalized if the input is.
    pub fn project_type(&mut self, mut ty: &Ty, projection: &ProjectionElem) -> Result<Ty, Error> {
        loop {
            match ty.kind() {
                TyKind::Loan(_, inner, kind) if !kind.is_unique() => ty = inner,
                TyKind::TwoPhaseLoan { current, .. } => ty = current,
                _ => break,
            }
        }
        let mut projected = projection.project_type(self.krate(), ty)?;
        // Field and metadata projections can instantiate types from declarations.
        let instantiates_type = match (ty.kind(), projection) {
            (TyKind::Adt(_, overrides), ProjectionElem::Field(_, field_id)) => overrides
                .as_ref()
                .and_then(|overrides| overrides.field_types.get(*field_id))
                .is_none(),
            (_, ProjectionElem::PtrMetadata) => true,
            // Other projections extract a subtype that is already normalized.
            _ => false,
        };
        if instantiates_type {
            self.normalize(&mut projected)?;
        }
        Ok(projected)
    }

    fn subtypecheck(&mut self) -> SubtypeChecker<'_, T> {
        SubtypeChecker::with_binders(
            self.ctx,
            self.span,
            self.inside_fn_ptr,
            self.binders.clone(),
            self.binders.clone(),
        )
    }

    fn ensure_subtype(&mut self, subtype: &Ty, supertype: &Ty) -> Result<(), Error> {
        self.subtypecheck().relate_covariant(subtype, supertype)
    }

    fn join_tys(&mut self, left: &Ty, right: &Ty) -> Result<Ty, (Ty, Ty)> {
        TypeJoiner::with_binders(
            self.ctx,
            self.span,
            self.inside_fn_ptr,
            self.binders.clone(),
            self.binders.clone(),
        )
        .join(left, right)
    }

    /// Forget an index override on a slice/array by joining it back into the element type. Loans
    /// are transparent to projection, so look through them too.
    fn fold_slice_override(&mut self, ty: &Ty) -> Result<Ty, (Ty, Ty)> {
        use TyKind::*;
        Ok(match ty.kind() {
            Loan(region, inner, kind) => {
                Loan(region.clone(), self.fold_slice_override(inner)?, *kind).into_ty()
            }
            TwoPhaseLoan {
                shared_for,
                current,
                promised,
                mut_region,
                mut_loaned,
            } => TwoPhaseLoan {
                shared_for: shared_for.clone(),
                current: self.fold_slice_override(current)?,
                promised: promised.clone(),
                mut_region: mut_region.clone(),
                mut_loaned: mut_loaned.clone(),
            }
            .into_ty(),
            Array(inner, len, sized, Some(override_)) => Array(
                self.join_tys(inner, &override_.value)?,
                len.clone(),
                sized.clone(),
                None,
            )
            .into_ty(),
            Slice(inner, sized, Some(override_)) => {
                Slice(self.join_tys(inner, &override_.value)?, sized.clone(), None).into_ty()
            }
            _ => ty.clone(),
        })
    }

    pub(super) fn require_outlives(
        &mut self,
        longer: &Region,
        shorter: &Region,
    ) -> Result<(), Error> {
        self.ctx
            .prove_outlives_in_scope(self.span, &self.binders, longer, shorter)
    }

    fn require_outlives_preds(&mut self, predicates: &[PolyOutlivesPred]) -> Result<(), Error> {
        for pred in predicates {
            self.under_binder(pred, |this, OutlivesPred(longer, shorter)| {
                this.require_outlives(longer, shorter)
            })?;
        }
        Ok(())
    }

    /// Check the well-formedness of this value.
    fn check_wf<U: AstVisitable>(&mut self, value: &U) -> Result<(), Error> {
        match self.visit(value) {
            Continue(()) => Ok(()),
            Break(error) => Err(error),
        }
    }

    fn check_instantiation(
        &mut self,
        params: &GenericParams,
        args: &GenericArgs,
    ) -> Result<(), Error> {
        if !args.matches(params) {
            return Err(Error::malformed("invalid generic arguments"));
        }
        // FIXME(completeness): check that each const generic has the type of its parameter
        for (param, proof) in params.trait_clauses.iter().zip(&args.trait_refs) {
            let expected = self.substitute(param.trait_.clone(), args)?;
            if proof.0.regions.len() != expected.regions.len() {
                return Err(Error::malformed("mismatched trait proof binders"));
            }
            self.subtypecheck().relate_poly_trait_preds(
                &proof.0.map_ref(|tref| tref.trait_decl_ref.clone()),
                &expected,
            )?;
        }
        for pred in &params.trait_type_constraints {
            let pred = self.substitute(pred.clone(), args)?;
            self.under_binder(&pred, |this, pred| {
                let mut projection =
                    TyKind::TraitType(pred.trait_ref.clone(), pred.type_id, GenericArgs::empty())
                        .into_ty();
                this.normalize(&mut projection)?;
                this.subtypecheck().relate_invariant(&projection, &pred.ty)
            })?;
        }
        let outlives = self.substitute(params.outlives.clone(), args)?;
        self.require_outlives_preds(&outlives)?;
        Ok(())
    }

    fn check_item_ref(&mut self, id: impl Into<ItemId>, args: &GenericArgs) -> Result<(), Error> {
        let id = id.into();
        let Some(item) = self.krate().get_item(id) else {
            return Err(Error::Missing(id)).ignore_missing(());
        };
        let params = item.generic_params();
        if matches!(id, ItemId::TraitDecl(_)) {
            // The predicates on a trait are actually implied rather than required, so we don't
            // check them. And in fact `check_instantiation` can't check them because substitution
            // would also need a replacement for `SelfId`.
            return if !args.matches(params) {
                Err(Error::malformed("invalid trait arguments"))
            } else {
                Ok(())
            };
        }
        self.check_instantiation(params, args)
    }

    fn apply_region_args<U: TyVisitable>(
        &mut self,
        binder: RegionBinder<U>,
        args: &RegionArgs,
    ) -> Result<U, Error> {
        self.check_wf(args)?;
        // In most cases we can't infer proper instantiations of higher-ranked stuff, and put
        // erased regions instead. Would be unsound to accept that.
        if args.regions.iter().contains(&Region::Erased) {
            return Err(Error::unsupported(
                "higher-ranked predicates or function pointers",
            ));
        }
        if binder.regions.len() != args.regions.len() {
            return Err(Error::malformed("invalid binder region arguments"));
        }
        let mut instantiated = binder.apply_keep_params(args.clone());
        self.normalize(&mut instantiated)?;
        let (val, outlives) = instantiated;
        self.require_outlives_preds(&outlives)?;
        Ok(val)
    }

    pub fn type_of_place(&mut self, place: &Place) -> Result<Ty, Error> {
        Ok(match &place.kind {
            PlaceKind::Local(local_id) => self.ctx.type_of_local(*local_id),
            PlaceKind::Projection(subplace, pj) => {
                let ty = self.type_of_place(subplace)?;
                self.project_type(&ty, pj)?
            }
            PlaceKind::Global(gref) => {
                let ty = self.ctx.get_item(gref.id)?.ty.clone();
                self.substitute(ty, &gref.generics)?
            }
        })
    }

    pub fn type_of_constant_expr(&mut self, constant: &ConstantExpr) -> Result<Ty, Error> {
        // FIXME(completeness): compute the expected type of that constant
        Ok(constant.ty().clone())
    }

    pub fn type_of_operand(&mut self, operand: &Operand) -> Result<Ty, Error> {
        match operand {
            Operand::Copy(place, _) | Operand::Read(place) | Operand::Move(place) => {
                Ok(self.type_of_place(place)?.without_unindirected_loans())
            }
            Operand::Const(constant) => self.type_of_constant_expr(constant),
        }
    }

    /// Check that the trait proof indeed proves `T: Copy` where `T` is the type of the operand.
    fn check_copy_proof(&mut self, operand: &Operand, proof: &TraitRef) -> Result<(), Error> {
        let pred = &proof.trait_decl_ref;
        if let Ok(decl) = self.ctx.get_item(pred.id)
            && decl.item_meta.lang_item != Some(from_rustc::LangItem::Copy)
        {
            return Err(Error::malformed("expected a Copy proof"));
        }
        let Some(self_ty) = pred.generics.types.get(TypeVarId::ZERO) else {
            return Err(Error::malformed("trait proof without a Self type"));
        };
        let ty = self
            .type_of_operand(operand)
            .ignore_missing(operand.ty().clone())?;
        self.ensure_subtype(&ty, self_ty)
    }

    /// Compute the type of this rvalue, after typechecking it.
    fn type_of_rvalue(&mut self, rvalue: &Rvalue) -> Result<Ty, Error> {
        let span = self.span;
        Ok(match rvalue {
            Rvalue::Use(operand, _) => self.type_of_operand(operand)?.clone(),
            Rvalue::Ref {
                place,
                lifetime,
                kind,
                // FIXME(completeness): check the metadata type
                ptr_metadata: _,
            } => self.ctx.take_borrow(span, place, lifetime.clone(), *kind)?,
            Rvalue::RawPtr {
                place,
                kind,
                // FIXME(completeness): check the metadata type
                ptr_metadata: _,
            } => {
                let ty = self
                    .type_of_place(place)?
                    .without_unindirected_loans()
                    .clone();
                TyKind::RawPtr(ty, *kind).into_ty()
            }
            Rvalue::Aggregate(AggregateKind::Adt(tref, variant_id, union_field_id), operands) => {
                self.check_wf(tref)?;
                let base_ty = TyKind::Adt(tref.clone(), None).into_ty();
                let mut adt_override = AdtOverride {
                    variant: *variant_id,
                    field_types: IndexMap::new(),
                };
                for (index, op) in operands.iter().enumerate() {
                    let operand_ty = self.type_of_operand(op)?.clone();
                    let field_id = union_field_id.unwrap_or(FieldId::from_usize(index));
                    let projection = ProjectionElem::Field(*variant_id, field_id);
                    let field_ty = self
                        .project_type(&base_ty, &projection)
                        .ignore_missing(operand_ty.clone())?;
                    self.ensure_subtype(&operand_ty, &field_ty)?;
                    if !operand_ty.has_borrowck_subtype() {
                        continue;
                    }
                    adt_override.field_types.insert(field_id, operand_ty);
                }
                let overrides = (!tref.is_tuple() || !adt_override.field_types.is_empty())
                    .then_some(adt_override);
                TyKind::Adt(tref.clone(), overrides).into_ty()
            }
            Rvalue::Aggregate(AggregateKind::Array(elem_ty, len, sized), operands) => {
                // FIXME(completeness): check the proof is for the right thing
                // FIXME(completeness): check the length is the number of operands
                let operand_tys = operands
                    .iter()
                    .map(|operand| self.type_of_operand(operand))
                    .collect::<Result<Vec<_>, _>>()?;
                let mut operand_ty = elem_ty.clone();
                for ty in &operand_tys {
                    operand_ty = self
                        .join_tys(&operand_ty, ty)
                        .map_err(|_| Error::unsupported("array element type join"))?;
                }
                for ty in &operand_tys {
                    self.ensure_subtype(ty, &operand_ty)?;
                }
                TyKind::Array(operand_ty, len.clone(), sized.clone(), None).into_ty()
            }
            Rvalue::Aggregate(AggregateKind::RawPtr(pointee_ty, kind), operands) => {
                // FIXME(completeness): check the type of the metadata
                let [pointer, _metadata] = operands.as_slice() else {
                    return Err(Error::malformed(
                        "raw pointer aggregate without exactly two operands",
                    ));
                };
                let pointer_ty = self.type_of_operand(pointer)?;
                let Some(_) = pointer_ty.builtin_deref(self.krate()).cloned() else {
                    return Err(Error::malformed("raw pointer aggregate from a non-pointer"));
                };
                TyKind::RawPtr(pointee_ty.clone(), *kind).into_ty()
            }
            Rvalue::Repeat {
                operand,
                count,
                elem_is_sized,
                elem_is_copy: _,
            } => {
                let operand_ty = self.type_of_operand(operand)?;
                TyKind::Array(operand_ty, count.clone(), elem_is_sized.clone(), None).into_ty()
            }
            Rvalue::BinaryOp(op, lhs, rhs) => {
                // FIXME(completeness): check the types of the operands
                let lhs_ty = self.type_of_operand(lhs)?;
                let rhs_ty = self.type_of_operand(rhs)?;
                match op {
                    BinOp::Eq | BinOp::Lt | BinOp::Le | BinOp::Ne | BinOp::Ge | BinOp::Gt => {
                        // Require a common supertype to exist. This can matter when comparing
                        // pointers like `*mut &'a T`.
                        let common_ty = match self.join_tys(&lhs_ty, &rhs_ty) {
                            Ok(mut ty) => {
                                // We want the common supertype to be a real Rust type. Keeping
                                // current/promised distinct would relax the lifetime invariance.
                                ty.dyn_visit_mut(|kind: &mut TyKind| {
                                    if let TyKind::Ref(_, _, _, promised) = kind {
                                        *promised = None;
                                    }
                                });
                                ty
                            }
                            Err((left, right)) => {
                                self.ctx.raise_incompatible_types(&left, &right)?
                            }
                        };
                        self.ensure_subtype(&lhs_ty, &common_ty)?;
                        self.ensure_subtype(&rhs_ty, &common_ty)?;
                        Ty::mk_bool()
                    }
                    BinOp::Cmp => {
                        TyKind::Scalar(ScalarTy::Integer(IntegerTy::Unsigned(UIntTy::U8))).into_ty()
                    }
                    BinOp::BitXor
                    | BinOp::BitAnd
                    | BinOp::BitOr
                    | BinOp::Add(_)
                    | BinOp::Sub(_)
                    | BinOp::Mul(_)
                    | BinOp::Div(_)
                    | BinOp::Rem(_)
                    | BinOp::Shl(_)
                    | BinOp::Shr(_) => lhs_ty.clone(),
                }
            }
            Rvalue::UnaryOp(UnOp::Not | UnOp::Neg(_), operand) => {
                // FIXME(completeness): check that the operand type supports this operation
                self.type_of_operand(operand)?.clone()
            }
            Rvalue::UnaryOp(UnOp::Cast(kind), operand) => {
                let operand_ty = self.type_of_operand(operand)?.clone();
                match kind {
                    CastKind::Scalar(target) => TyKind::Scalar(*target).into_ty(),
                    // FIXME(completeness): check the source is a pointer
                    CastKind::PtrExposeProvenance(target) => {
                        TyKind::Scalar(ScalarTy::Integer(*target)).into_ty()
                    }
                    // FIXME(completeness): check the source and target form a valid pointer cast
                    CastKind::RawPtr(target) => target.clone(),
                    // FIXME(completeness): check the target is a raw pointer
                    CastKind::PtrWithExposedProvenance(target) => target.clone(),
                    CastKind::Transmute(target) => target.clone(),
                    // FIXME(completeness): check the metadata path
                    CastKind::Concretize(target, _) => target.clone(),
                    CastKind::FnDefToFnPtr => {
                        let TyKind::FnDef(fn_ref) = operand_ty.kind() else {
                            return Err(Error::malformed(
                                "function pointer cast of non-function item",
                            ));
                        };
                        let sig =
                            self.under_binder(fn_ref, |this, fn_def| this.sig_of_fn_ptr(fn_def))?;
                        let source = fn_ref.map_ref(|_| sig);
                        TyKind::FnPtr(source).into_ty()
                    }
                    CastKind::FnPtrToUnsafe => {
                        let TyKind::FnPtr(source) = operand_ty.kind() else {
                            return Err(Error::malformed("safety cast of non-function pointer"));
                        };
                        let mut source = source.clone();
                        source.skip_binder.is_unsafe = true;
                        TyKind::FnPtr(source).into_ty()
                    }
                    CastKind::Subtype(target) => {
                        self.ensure_subtype(&operand_ty, target)?;
                        target.clone()
                    }
                    // FIXME(completeness): check the metadata path
                    CastKind::Unsize(target, UnsizingMetadata::Length(_), _) => {
                        fn unsize(source: &Ty, target: &Ty) -> Ty {
                            use TyKind::*;
                            match (source.kind(), target.kind()) {
                                (Array(inner, _, sized, None), Slice(..)) => {
                                    Slice(inner.clone(), sized.clone(), None).into_ty()
                                }
                                (Ref(kind, region, inner, promised), Ref(_, _, target, _)) => {
                                    let promised = promised.as_ref().map(|ty| unsize(ty, target));
                                    Ref(*kind, region.clone(), unsize(inner, target), promised)
                                        .into_ty()
                                }
                                (RawPtr(inner, kind), RawPtr(target, _)) => {
                                    RawPtr(unsize(inner, target), *kind).into_ty()
                                }
                                (Adt(source, None), Adt(target, None))
                                    if source.id == target.id =>
                                {
                                    let mut source = source.clone();
                                    for (source, target) in
                                        source.generics.types.iter_mut().zip(&target.generics.types)
                                    {
                                        *source = unsize(source, target);
                                    }
                                    source.generics.trait_refs = target.generics.trait_refs.clone();
                                    Adt(source, None).into_ty()
                                }
                                _ => source.clone(),
                            }
                        }
                        let coerced = unsize(&operand_ty, target);
                        self.check_wf(&coerced)?;
                        self.ensure_subtype(&coerced, target)?;
                        coerced
                    }
                    CastKind::Unsize(target, UnsizingMetadata::VTableUpcast(fields), path) => {
                        if fields.is_empty() && path.is_empty() {
                            self.ensure_subtype(&operand_ty, target)?;
                            target.clone()
                        } else {
                            return Err(Error::unsupported("non-trivial `dyn Trait` upcasting"));
                        }
                    }
                    CastKind::Unsize(target, UnsizingMetadata::VTable(proof, _), path)
                        if path.is_empty() =>
                    {
                        // FIXME(completeness): check the metadata type
                        // FIXME(completeness): support more pointers
                        // FIXME(completeness): support promised types, e.g. unsizing a reborrowed
                        // mut ref
                        let (
                            TyKind::Ref(kind, region, source_ty, None),
                            TyKind::Ref(target_kind, _, target_ty, None),
                        ) = (operand_ty.kind(), target.kind())
                        else {
                            return Err(Error::unsupported("can't unsize non-reference pointer"));
                        };

                        let TyKind::DynTrait(pred) = target_ty.kind() else {
                            return Err(Error::malformed("unsizing target must be `dyn Trait`"));
                        };
                        // FIXME(completeness): support auto traits
                        let params = &pred.binder.params;
                        if !(kind == target_kind
                            && params.types.len() == 1
                            && params.trait_clauses.len() == 1
                            && params.regions.is_empty()
                            && params.const_generics.is_empty())
                        {
                            return Err(Error::unsupported(
                                "only basic `dyn Trait` unsizing is supported",
                            ));
                        }
                        // Check that the binder is valid for these arguments. This checks the
                        // associated types and outlives predicate.
                        let mut args = GenericArgs::empty();
                        args.types.push(source_ty.clone());
                        args.trait_refs.push(proof.clone());
                        self.check_instantiation(params, &args)?;

                        let coerced =
                            TyKind::Ref(*kind, region.clone(), target_ty.clone(), None).into_ty();
                        self.ensure_subtype(&coerced, target)?;
                        target.clone()
                    }
                    CastKind::Unsize(_, UnsizingMetadata::VTable(..), _) => {
                        return Err(Error::unsupported("can't unsize non-reference pointer"));
                    }
                    CastKind::Unsize(_, UnsizingMetadata::Unknown, _) => {
                        return Err(Error::malformed("unknown unsizing metadata"));
                    }
                }
            }
            Rvalue::NullaryOp(op) => match op {
                NullOp::UbChecks | NullOp::OverflowChecks | NullOp::ContractChecks => Ty::mk_bool(),
            },
            Rvalue::Discriminant(place) => {
                let place_ty = self.type_of_place(place)?.without_unindirected_loans();
                let Some(tref) = place_ty.as_adt() else {
                    return Err(Error::malformed("discriminant read on a non-ADT"));
                };
                let type_decl = self.ctx.get_item(tref.id)?;
                let TypeDeclKind::Enum(variants) = &type_decl.kind else {
                    return Err(Error::malformed("discriminant read on a non-enum"));
                };
                let Some(variant) = variants.first() else {
                    return Err(Error::malformed("discriminant read on an empty enum"));
                };
                TyKind::Scalar(ScalarTy::Integer(variant.discriminant.ty())).into_ty()
            }
        })
    }

    /// Compute the output of this call.
    fn type_of_call_output(&mut self, call: &Call) -> Result<Ty, Error> {
        let signature = match &call.func {
            FnOperand::Regular(fn_ptr) => self.sig_of_fn_ptr(fn_ptr)?,
            FnOperand::Dynamic(operand, regions) => {
                let operand_ty = self.type_of_operand(operand)?;
                let TyKind::FnPtr(signature) = operand_ty.kind() else {
                    return Err(Error::malformed("dynamic call of non-function pointer"));
                };
                self.apply_region_args(signature.clone(), regions)?
            }
        };

        // FIXME(completeness): account for variadic calls
        if call.args.len() != signature.inputs.len() {
            return Err(Error::malformed("wrong number of call arguments"));
        }
        for (operand, expected_ty) in call.args.iter().zip(&signature.inputs) {
            let operand_ty = self.type_of_operand(operand)?;
            self.ensure_subtype(&operand_ty, expected_ty)?;
        }
        Ok(signature.output)
    }

    /// Look up the signature of the target function, still bound by the function's generic parameters.
    fn bound_sig_of_fn_ptr(&self, kind: &FnPtrKind) -> Result<Binder<FunSig>, Error> {
        match kind {
            FnPtrKind::Fun(fun_id) => {
                let fun = self.ctx.get_item(*fun_id)?;
                Ok(Binder::new(
                    BinderKind::Other,
                    fun.generics.clone(),
                    fun.signature.as_ref().clone(),
                ))
            }
            FnPtrKind::Trait(trait_ref, method_id) => {
                let trait_decl = self.ctx.get_item(trait_ref.trait_id())?;
                let Some(method_decl) = trait_decl.methods.get(*method_id) else {
                    return Err(Error::malformed("missing trait method declaration"));
                };
                let method = method_decl
                    .clone()
                    .try_substitute_with_tref(trait_ref)
                    .map_err(|_| Error::malformed("invalid trait generics"))?;
                Ok(method.map(|method| method.signature))
            }
        }
    }

    /// Compute the signature of the target function.
    fn sig_of_fn_ptr(&mut self, fn_ptr: &FnPtr) -> Result<FunSig, Error> {
        let sig = self.bound_sig_of_fn_ptr(&fn_ptr.kind)?;
        self.substitute(sig.skip_binder, &fn_ptr.generics)
    }

    /// Check the type of the `drop_glue` function to be called by a `Drop` terminator. We overrode
    /// it to take `&mut (bottom | T)`.
    pub fn check_drop_glue_call(&mut self, place: &Place, fn_ptr: &FnPtr) -> Result<(), Error> {
        self.check_wf(place)?;
        self.check_wf(fn_ptr)?;
        let signature = self.sig_of_fn_ptr(fn_ptr)?;
        let [input] = signature.inputs.as_slice() else {
            return Err(Error::malformed("drop glue must take exactly one argument"));
        };
        let TyKind::Ref(RefKind::Mut, region, _, _) = input.kind() else {
            return Err(Error::malformed("drop glue must take a mutable reference"));
        };
        if !signature.output.is_unit() {
            return Err(Error::malformed("drop glue must return unit"));
        }
        let current = self.type_of_place(place)?;
        let argument =
            TyKind::Ref(RefKind::Mut, region.clone(), current, Some(Ty::bottom())).into_ty();
        self.ensure_subtype(&argument, input)
    }

    /// Typecheck this trait proof.
    fn check_trait_proof(&mut self, proof: &TraitRef) -> Result<(), Error> {
        self.pred_of_trait_proof(proof)
            .map(|_| ())
            .ignore_missing(())
    }

    /// Compute the predicate proven by this proof, after typechecking it.
    fn pred_of_trait_proof(&mut self, trait_ref: &TraitRef) -> Result<TraitDeclRef, Error> {
        let pred = match &trait_ref.kind {
            TraitRefKind::TraitImpl(impl_ref) => {
                let timpl = self.ctx.get_item(impl_ref.id)?;
                self.substitute(timpl.impl_trait.clone(), &impl_ref.generics)?
            }
            TraitRefKind::Clause(var, args) => {
                let pred = self
                    .binders
                    .get_var_and_shift(*var, |clause| clause.trait_.clone())
                    .ok_or_else(|| Error::malformed("missing trait clause"))?;
                self.apply_region_args(pred, args)?
            }
            TraitRefKind::ParentClause(parent, clause_id, args) => {
                let tdecl = self.ctx.get_item(parent.trait_id())?;
                let Some(clause) = tdecl.implied_clauses.get(*clause_id) else {
                    return Err(Error::malformed("missing parent trait clause"));
                };
                let clause = clause
                    .trait_
                    .clone()
                    .try_substitute_with_tref(parent)
                    .map_err(|_| Error::malformed("invalid parent trait generics"))?;
                self.apply_region_args(clause, args)?
            }
            TraitRefKind::ItemClause {
                trait_ref: parent,
                type_id,
                generics,
                clause_id,
                clause_args,
            } => {
                let tdecl = self.ctx.get_item(parent.trait_id())?;
                let Some(assoc_ty) = tdecl.types.get(*type_id) else {
                    return Err(Error::malformed("missing associated type declaration"));
                };
                let assoc_ty = assoc_ty
                    .clone()
                    .try_substitute_with_tref(parent)
                    .map_err(|_| Error::malformed("invalid associated type generics"))?;
                self.check_instantiation(&assoc_ty.params, generics)?;
                let Some(clause) = assoc_ty.skip_binder.implied_clauses.get(*clause_id) else {
                    return Err(Error::malformed("missing associated type trait clause"));
                };
                let clause = clause
                    .trait_
                    .clone()
                    .try_substitute_with_self(generics, &parent.kind)
                    .map_err(|_| Error::malformed("invalid associated type clause generics"))?;
                self.apply_region_args(clause, clause_args)?
            }
            TraitRefKind::SelfId => {
                return Err(Error::malformed("Self trait proof in a function body"));
            }
            // FIXME(completeness): check the rest of the data
            TraitRefKind::BuiltinOrAuto {
                parent_trait_refs, ..
            } => {
                let tdecl = self.ctx.get_item(trait_ref.trait_id())?;
                if parent_trait_refs.len() != tdecl.implied_clauses.len() {
                    return Err(Error::malformed("mismatched builtin parent proof count"));
                }
                for (clause, proof) in tdecl.implied_clauses.iter().zip(parent_trait_refs) {
                    let mut expected = clause
                        .trait_
                        .clone()
                        .try_substitute_with_tref(trait_ref)
                        .map_err(|_| Error::malformed("invalid builtin trait generics"))?;
                    self.normalize(&mut expected)?;
                    self.subtypecheck()
                        .relate_poly_trait_preds(&proof.pred(), &expected)?;
                }
                trait_ref.trait_decl_ref.clone()
            }
            // FIXME(completeness): check that the predicate is one of the predicates implemented
            // by its dyn `Self` type
            TraitRefKind::Dyn => trait_ref.trait_decl_ref.clone(),
            TraitRefKind::Unknown(_) => {
                return Err(Error::malformed("unknown trait proof"));
            }
        };
        self.subtypecheck()
            .relate_trait_preds(&pred, &trait_ref.trait_decl_ref)?;
        Ok(pred)
    }
}

impl<T: ?Sized> Visitor for TypeChecker<'_, T> {
    type Break = Error;
}

impl<T: ?Sized> VisitorWithBinderStack for TypeChecker<'_, T> {
    fn binder_stack_mut(&mut self) -> &mut BindingStack<GenericParams> {
        &mut self.binders
    }
}

impl<'a, 'k, T: TypecheckCtx<'k>> VisitAst for TypeChecker<'a, T> {
    fn visit<U: AstVisitable>(&mut self, value: &U) -> ControlFlow<Self::Break> {
        VisitWithBinderStack::new(self).visit(value)
    }

    fn visit_region(&mut self, region: &Region) -> ControlFlow<Self::Break> {
        if region.is_erased() {
            Break(Error::borrow_check("erased lifetime"))
        } else {
            self.visit_inner(region)
        }
    }

    fn visit_de_bruijn_var<Id: TypeLevelVar>(
        &mut self,
        var: &DeBruijnVar<Id>,
    ) -> ControlFlow<Self::Break> {
        if let DeBruijnVar::Bound(..) = var
            && self.binders.get_var(*var).is_none()
        {
            return Break(Error::malformed("unbound variable {var:?}"));
        }
        Continue(())
    }

    fn visit_ty_kind(&mut self, ty: &TyKind) -> ControlFlow<Self::Break> {
        let old_inside_fn_ptr = self.inside_fn_ptr;
        self.inside_fn_ptr |= matches!(ty, TyKind::FnPtr(_));
        let result = self.visit_inner(ty);
        self.inside_fn_ptr = old_inside_fn_ptr;
        result?;
        match ty {
            TyKind::Reserved(_, inner)
                if !matches!(inner.kind(), TyKind::Ref(RefKind::Mut, ..)) =>
            {
                return Break(Error::malformed(
                    "Reserved must contain a mutable reference",
                ));
            }
            // FIXME(completeness): check the length and the sized proof
            TyKind::Array(..) => {}
            // FIXME(completeness): check the `Sized` proof
            TyKind::Slice(..) => {}
            TyKind::TraitType(trait_ref, type_id, generics) => {
                result_to_flow(
                    (|| {
                        let tdecl = self.ctx.get_item(trait_ref.trait_id())?;
                        let Some(assoc_ty) = tdecl.types.get(*type_id) else {
                            return Err(Error::malformed("missing associated type declaration"));
                        };
                        let assoc_ty = assoc_ty
                            .clone()
                            .try_substitute_with_tref(trait_ref)
                            .map_err(|_| Error::malformed("invalid associated type generics"))?;
                        self.check_instantiation(&assoc_ty.params, generics)?;
                        Ok(())
                    })()
                    .ignore_missing(()),
                )?;
            }
            _ => {}
        }
        Continue(())
    }

    fn visit_place(&mut self, place: &Place) -> ControlFlow<Self::Break> {
        // FIXME(completeness): check that types/proof in `ProjectionElem` are correct
        self.visit_inner(place)?;
        result_to_flow((|| {
            let ty = self
                .type_of_place(place)
                .ignore_missing(place.ty().clone())?
                .without_unindirected_loans();
            self.ensure_subtype(&ty, place.ty())?;
            Ok(())
        })())?;
        Continue(())
    }

    fn visit_constant_expr(&mut self, constant: &ConstantExpr) -> ControlFlow<Self::Break> {
        // FIXME(completeness): check that all the things match
        self.visit_inner(constant)?;
        result_to_flow((|| {
            let ty = self.type_of_constant_expr(constant)?;
            self.ensure_subtype(&ty, constant.ty())?;
            Ok(())
        })())?;
        Continue(())
    }

    fn visit_operand(&mut self, operand: &Operand) -> ControlFlow<Self::Break> {
        self.visit_inner(operand)?;
        if let Operand::Copy(_, proof) = operand {
            result_to_flow(self.check_copy_proof(operand, proof))?;
        }
        Continue(())
    }

    fn visit_rvalue(&mut self, rvalue: &Rvalue) -> ControlFlow<Self::Break> {
        self.visit_inner(rvalue)?;
        if let Rvalue::Repeat {
            operand,
            elem_is_copy,
            elem_is_sized: _,
            ..
        } = rvalue
        {
            // FIXME(completeness): check the Sized proof is for the right thing
            result_to_flow(self.check_copy_proof(operand, elem_is_copy))?;
        }
        Continue(())
    }

    fn visit_type_decl_ref(&mut self, tref: &TypeDeclRef) -> ControlFlow<Self::Break> {
        self.visit_inner(tref)?;
        result_to_flow(self.check_item_ref(tref.id, &tref.generics))
    }
    fn visit_fun_decl_ref(&mut self, fref: &FunDeclRef) -> ControlFlow<Self::Break> {
        self.visit_inner(fref)?;
        result_to_flow(self.check_item_ref(fref.id, &fref.generics))
    }
    fn visit_global_decl_ref(&mut self, gref: &GlobalDeclRef) -> ControlFlow<Self::Break> {
        self.visit_inner(gref)?;
        result_to_flow(self.check_item_ref(gref.id, &gref.generics))
    }
    fn visit_trait_decl_ref(&mut self, pred: &TraitDeclRef) -> ControlFlow<Self::Break> {
        self.visit_inner(pred)?;
        result_to_flow(self.check_item_ref(pred.id, &pred.generics))
    }
    fn visit_trait_impl_ref(&mut self, impl_ref: &TraitImplRef) -> ControlFlow<Self::Break> {
        self.visit_inner(impl_ref)?;
        result_to_flow(self.check_item_ref(impl_ref.id, &impl_ref.generics))
    }

    fn visit_fn_ptr(&mut self, fn_ptr: &FnPtr) -> ControlFlow<Self::Break> {
        self.visit_inner(fn_ptr)?;
        result_to_flow(
            (|| {
                let sig = self.bound_sig_of_fn_ptr(&fn_ptr.kind)?;
                self.check_instantiation(&sig.params, &fn_ptr.generics)
            })()
            .ignore_missing(()),
        )
    }

    fn visit_trait_ref(&mut self, proof: &TraitRef) -> ControlFlow<Self::Break> {
        self.visit_inner(proof)?;
        result_to_flow(self.check_trait_proof(proof))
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
    fn new(ctx: &'a mut T, span: Span) -> Self {
        let left_binders = BindingStack::new(ctx.ambient_generics().clone());
        let right_binders = left_binders.clone();
        Self::with_binders(ctx, span, false, left_binders, right_binders)
    }

    fn with_binders(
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
        // No absence observation is needed here: if in the future one of these outlives
        // does occur, we wouldn't remove the `longer >= shorter` relation anyway.
        if !self.can_be_assumed_dead.is_empty()
            && let Some(shorter) = shorter
                .clone()
                .move_from_under_binders(self.right_binders.depth())
            && self.can_be_assumed_dead.iter().any(|killed| {
                self.ctx
                    .lifetime_outlives_dont_observe_absent(killed, &shorter)
            })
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

    fn relate_tys(&mut self, variance: Variance, sub: &Ty, sup: &Ty) -> Result<(), Error> {
        match variance {
            _ if sub == sup => {}
            Variance::Covariant => self.relate_covariant(sub, sup)?,
            Variance::Contravariant => self.relate_contravariant(sub, sup)?,
            Variance::Invariant | Variance::Unknown => self.relate_invariant(sub, sup)?,
            Variance::Bivariant => panic!("found a bivariant type param"),
        }
        Ok(())
    }

    fn forgettable(&mut self, ty: &Ty, inside_mut: bool) -> Result<(), Error> {
        use TyKind::{Adt, Array, Bottom, Loan, MovedOut, Ref, Reserved, Slice, TwoPhaseLoan};
        match ty.kind() {
            // Forgettable-Bot
            Bottom
            | MovedOut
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

            Array(inner, _, _, override_) | Slice(inner, _, override_) => {
                self.forgettable(inner, inside_mut)?;
                if let Some(override_) = override_ {
                    self.forgettable(&override_.value, inside_mut)?;
                }
                Ok(())
            }

            TyKind::Pattern(inner, _) | TyKind::PtrMetadata(inner) | TyKind::MaybeMovedOut(inner) => {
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

            Loan(region, inner, kind) => {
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
            TwoPhaseLoan {
                shared_for,
                current,
                promised,
                mut_region,
                mut_loaned,
            } => {
                let borrow = Ref(
                    RefKind::Mut,
                    shared_for.clone(),
                    current.clone(),
                    Some(promised.clone()),
                )
                .into_ty();
                self.forgettable(&borrow, inside_mut)?;
                let loan = Loan(mut_region.clone(), mut_loaned.clone(), BorrowKind::Mut).into_ty();
                self.forgettable(&loan, inside_mut)
            }
            // Forgettable-ReservedBorrow
            Reserved(_, inner) => self.forgettable(inner, inside_mut),

            Adt(tref, adt_override) => {
                // Forgettable-Box/Tuple/Adt/Cons/Struct
                self.without_shared_loans(|this| {
                    for ty in &tref.generics.types {
                        this.forgettable(ty, inside_mut)?;
                    }
                    Ok(())
                })?;
                if let Some(adt_override) = adt_override {
                    for field in &adt_override.field_types {
                        self.forgettable(field, inside_mut)?;
                    }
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
        let result = match variance {
            Variance::Covariant => self.relate_covariant(ty, annotated_ty),
            Variance::Contravariant => self.relate_contravariant(ty, annotated_ty),
            Variance::Invariant => self.relate_invariant(ty, annotated_ty),
            Variance::Bivariant => Ok(()),
            Variance::Unknown => Err(Error::malformed("type constraint with unknown variance")),
        };
        self.modulo_loans_and_bottoms = previous;
        result
    }

    fn relate_covariant(&mut self, mut subtype: &Ty, mut supertype: &Ty) -> Result<(), Error> {
        use TyKind::{
            Adt, Array, Bottom, FnPtr, Loan, MaybeMovedOut, MovedOut, RawPtr, Ref, Reserved, Slice,
            TwoPhaseLoan,
        };
        if self.modulo_loans_and_bottoms {
            while let Loan(_, inner, _)
            | MaybeMovedOut(inner)
            | Reserved(_, inner)
            | TwoPhaseLoan { current: inner, .. } = subtype.kind()
            {
                subtype = inner;
            }
            while let Loan(_, inner, _)
            | MaybeMovedOut(inner)
            | Reserved(_, inner)
            | TwoPhaseLoan { current: inner, .. } = supertype.kind()
            {
                supertype = inner;
            }
            if matches!(subtype.kind(), Bottom | MovedOut)
                || matches!(supertype.kind(), Bottom | MovedOut)
            {
                return Ok(());
            }
        }
        // Structurally from how we modify types, they can't differ too much: we won't e.g.
        // end up comparing an ADT with a different one. We generally trust that here.
        match (subtype.kind(), supertype.kind()) {
            // Subtype-Refl
            _ if subtype == supertype => {}

            // Subtype-Bot.
            (_, Bottom) if !self.inside_fn_ptr => self.forgettable(subtype, false)?,

            // `MaybeMovedOut(T)` is the join of `MovedOut` and `T`, used to track values that
            // still need to be (conditionally) dropped. We try to treat is as a `T`.
            (MaybeMovedOut(sub), _) => {
                self.relate_covariant(&Ty::moved_out(), supertype)?;
                self.relate_covariant(sub, supertype)?;
            }
            (MovedOut, MaybeMovedOut(_)) => {}
            (_, MaybeMovedOut(sup)) => self.relate_covariant(subtype, sup)?,

            (
                TwoPhaseLoan {
                    shared_for: sub_shared_for,
                    current: sub_current,
                    promised: sub_promised,
                    mut_region: sub_mut_region,
                    mut_loaned: sub_mut_loaned,
                },
                TwoPhaseLoan {
                    shared_for: sup_shared_for,
                    current: sup_current,
                    promised: sup_promised,
                    mut_region: sup_mut_region,
                    mut_loaned: sup_mut_loaned,
                },
            ) => {
                // Subtype-ReservedLoan
                self.relate_regions(Variance::Covariant, sub_shared_for, sup_shared_for)?;
                self.relate_regions(Variance::Contravariant, sub_mut_region, sup_mut_region)?;
                self.without_shared_loans(|this| {
                    this.relate_contravariant(sub_promised, sup_promised)?;
                    this.relate_covariant(sub_current, sup_current)
                })?;
                self.relate_covariant(sub_mut_loaned, sup_mut_loaned)?;
            }
            (
                TwoPhaseLoan {
                    shared_for,
                    current,
                    promised,
                    mut_region,
                    mut_loaned,
                },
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
                let loan = Loan(mut_region.clone(), mut_loaned.clone(), BorrowKind::Mut).into_ty();
                self.relate_covariant(&loan, supertype)?;
            }
            (Reserved(sub_shared_for, sub), Reserved(sup_shared_for, sup)) => {
                // Subtype-ReservedBorrow
                self.relate_regions(Variance::Contravariant, sub_shared_for, sup_shared_for)?;
                self.relate_covariant(sub, sup)?;
            }
            (Reserved(shared_for, inner), _) => {
                // Subtype-ReservedBorrow-Activate
                self.require_dead(shared_for)?;
                self.relate_covariant(inner, supertype)?;
            }
            (_, Reserved(_, inner)) => {
                // Subtype-ReservedBorrow-Right
                self.relate_covariant(subtype, inner)?;
            }

            (Loan(sub_region, sub_ty, sub_kind), Loan(super_region, super_ty, super_kind))
                if sub_kind == super_kind =>
            {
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
                Loan(sub_region, sub_ty, BorrowKind::Shared),
                Loan(super_region, super_ty, BorrowKind::Mut),
            ) if !self.inside_fn_ptr => {
                // We can subtype a shared loan into a mutable loan. Justified via a couple
                // of rules.
                self.relate_regions(Variance::Contravariant, sub_region, super_region)?;
                self.relate_covariant(sub_ty, super_ty)?;
            }
            (Loan(loan_region, inner, kind), _) => {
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
            (_, Loan(region, inner, BorrowKind::Shared)) => {
                // Subtype-SharedLoan-Right
                self.inside_shared_loan(region.clone(), |this| {
                    this.relate_covariant(subtype, inner)
                })?
            }
            (_, Loan(region, inner, BorrowKind::Mut)) if !self.inside_fn_ptr => {
                // Subtype-MutableLoan-RightForget
                self.forgettable(subtype, true)?;
                self.with_assumed_dead(region.clone(), |this| {
                    this.relate_covariant(subtype, inner)
                })?;
            }
            // Subtype-MutableLoan-Right
            (_, Loan(_, inner, _)) => self.relate_covariant(subtype, inner)?,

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
            (Bottom | MovedOut, Ref(_, region, _, _)) if !self.inside_fn_ptr => {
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
                // TODO: proper lifetime unification if their bound variables don't match.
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
            (Adt(sub_ref, sub_override), Adt(super_ref, super_override)) => {
                let type_decl = self.ctx.get_item(sub_ref.id).ok();
                let type_params = type_decl.map(|decl| &decl.generics);
                if sub_override.is_none() && super_override.is_none() {
                    // Compare generic args.
                    let sub_generics = &sub_ref.generics;
                    let super_generics = &super_ref.generics;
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
                    // TODO: check if keep shared loans?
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
                } else {
                    // TODO: check with the formalism
                    // Compare field types. This is guaranteed to be more precise than
                    // comparing generic args because every generic arg needs to be
                    // mentioned in the ADT fields.
                    // FIXME: uhh that's not true for enums. that's sound but maybe too
                    // precise...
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
            (Array(sub_elem, _, _, sub_override), Array(super_elem, _, _, super_override))
            | (Slice(sub_elem, _, sub_override), Slice(super_elem, _, super_override)) => {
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
    fn relate_invariant(&mut self, a: &Ty, b: &Ty) -> Result<(), Error> {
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
    fn relate_trait_preds(
        &mut self,
        left: &TraitDeclRef,
        right: &TraitDeclRef,
    ) -> Result<(), Error> {
        if left.id != right.id {
            return Err(Error::malformed("mismatched trait predicates"));
        }
        self.relate_generic_args(&left.generics, &right.generics)
    }

    fn relate_poly_trait_preds(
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
struct TypeJoiner<'a, T: ?Sized> {
    ctx: &'a mut T,
    span: Span,
    inside_fn_ptr: bool,
    left_binders: BindingStack<GenericParams>,
    right_binders: BindingStack<GenericParams>,
}

impl<'a, 'k, T: TypecheckCtx<'k>> TypeJoiner<'a, T> {
    fn new(ctx: &'a mut T, span: Span) -> Self {
        let left_binders = BindingStack::new(ctx.ambient_generics().clone());
        let right_binders = left_binders.clone();
        Self::with_binders(ctx, span, false, left_binders, right_binders)
    }

    fn with_binders(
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

    /// Wrap `inner` in a loan, merging directly-nested loans.
    fn wrap_in_loan(&mut self, mut region: Region, mut inner: Ty, mut kind: BorrowKind) -> Ty {
        while let TyKind::Loan(inner_region, inner_ty, inner_kind) = inner.kind() {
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

    fn join(&mut self, left: &Ty, right: &Ty) -> Result<Ty, (Ty, Ty)> {
        use TyKind::*;

        let mkerr = || (left.clone(), right.clone());
        if left == right {
            return Ok(left.clone());
        }

        Ok(match (left.kind(), right.kind()) {
            (Bottom, MovedOut) | (MovedOut, Bottom) => Ty::bottom(),
            (MovedOut, _) => right.clone().maybe_moved_out(),
            (_, MovedOut) => left.clone().maybe_moved_out(),
            (MaybeMovedOut(left), MaybeMovedOut(right)) => {
                self.join(left, right)?.maybe_moved_out()
            }
            (MaybeMovedOut(inner), _) => self.join(inner, right)?.maybe_moved_out(),
            (_, MaybeMovedOut(inner)) => self.join(left, inner)?.maybe_moved_out(),

            (TraitType(left_ref, left_id, _), TraitType(right_ref, right_id, _))
                if left_id == right_id && left_ref.trait_id() == right_ref.trait_id() =>
            {
                left.clone()
            }

            // We activate on join, for simplicity.
            (
                TwoPhaseLoan {
                    mut_region,
                    mut_loaned,
                    ..
                },
                _,
            ) => {
                let loan = Loan(mut_region.clone(), mut_loaned.clone(), BorrowKind::Mut).into_ty();
                self.join(&loan, right)?
            }
            (
                _,
                TwoPhaseLoan {
                    mut_region,
                    mut_loaned,
                    ..
                },
            ) => {
                let loan = Loan(mut_region.clone(), mut_loaned.clone(), BorrowKind::Mut).into_ty();
                self.join(left, &loan)?
            }
            (Reserved(_, inner), _) => self.join(inner, right)?,
            (_, Reserved(_, inner)) => self.join(left, inner)?,

            (Loan(left_region, left_ty, left_kind), Loan(right_region, right_ty, right_kind)) => {
                let kind = left_kind.strongest(*right_kind).unwrap_or(BorrowKind::Mut);
                let region = self.join_regions(left_region, right_region);
                let inner = self.join(left_ty, right_ty)?;
                self.wrap_in_loan(region, inner, kind)
            }
            (Loan(region, inner, kind), _) => {
                let inner = self.join(inner, right)?;
                self.wrap_in_loan(region.clone(), inner, *kind)
            }
            (_, Loan(region, inner, kind)) => {
                let inner = self.join(left, inner)?;
                self.wrap_in_loan(region.clone(), inner, *kind)
            }

            (Bottom, _) | (_, Bottom) => Ty::bottom(),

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
            (Adt(left_ref, left_override), Adt(right_ref, right_override))
                if left_ref.id == right_ref.id =>
            {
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
                if left_override.is_none() && right_override.is_none() {
                    Adt(joined_ref, None).into_ty()
                } else {
                    let type_decl =
                        type_decl.expect("an overridden ADT should have a type declaration");
                    let left_variant = left_override
                        .as_ref()
                        .and_then(|adt_override| adt_override.variant);
                    let right_variant = right_override
                        .as_ref()
                        .and_then(|adt_override| adt_override.variant);
                    let joined_base = Adt(joined_ref.clone(), None).into_ty();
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
                        let adt_override = (variant.is_some() || !field_types.is_empty())
                            .then_some(AdtOverride {
                                variant,
                                field_types,
                            });
                        Adt(joined_ref.clone(), adt_override).into_ty()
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
            (
                Array(left_ty, left_len, left_sized, left_override),
                Array(right_ty, right_len, _, right_override),
            ) if left_len == right_len => {
                let mut left_ty = left_ty.clone();
                if let Some(override_) = left_override {
                    left_ty = self.in_left_scope(|this| this.join(&left_ty, &override_.value))?;
                }
                let mut right_ty = right_ty.clone();
                if let Some(override_) = right_override {
                    right_ty =
                        self.in_right_scope(|this| this.join(&right_ty, &override_.value))?;
                }
                Array(
                    self.join(&left_ty, &right_ty)?,
                    left_len.clone(),
                    left_sized.clone(),
                    None,
                )
                .into_ty()
            }
            (Slice(left_ty, left_sized, left_override), Slice(right_ty, _, right_override)) => {
                let mut left_ty = left_ty.clone();
                if let Some(override_) = left_override {
                    left_ty = self.in_left_scope(|this| this.join(&left_ty, &override_.value))?;
                }
                let mut right_ty = right_ty.clone();
                if let Some(override_) = right_override {
                    right_ty =
                        self.in_right_scope(|this| this.join(&right_ty, &override_.value))?;
                }
                Slice(self.join(&left_ty, &right_ty)?, left_sized.clone(), None).into_ty()
            }
            _ => return Err(mkerr()),
        })
    }

    // FIXME: maybe dedup with join
    fn meet(&mut self, left: &Ty, right: &Ty) -> Result<Ty, (Ty, Ty)> {
        use TyKind::*;

        let mkerr = || (left.clone(), right.clone());
        if left == right {
            return Ok(left.clone());
        }

        Ok(match (left.kind(), right.kind()) {
            (Bottom, ty) | (ty, Bottom) => ty.clone().into_ty(),
            (MovedOut, MaybeMovedOut(_)) | (MaybeMovedOut(_), MovedOut) => Ty::moved_out(),
            (MaybeMovedOut(left), MaybeMovedOut(right)) => {
                self.meet(left, right)?.maybe_moved_out()
            }
            (MaybeMovedOut(inner), _) => self.meet(inner, right)?,
            (_, MaybeMovedOut(inner)) => self.meet(left, inner)?,

            (Loan(left_region, left_ty, left_kind), Loan(right_region, right_ty, right_kind))
                if let Some(kind) = left_kind.weakest(*right_kind) =>
            {
                let region = self.join_regions(left_region, right_region);
                let inner = self.meet(left_ty, right_ty)?;
                self.wrap_in_loan(region, inner, kind)
            }
            (Loan(_, inner, _), _) => self.meet(inner, right)?,
            (_, Loan(_, inner, _)) => self.meet(left, inner)?,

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

            (Adt(left_ref, None), Adt(right_ref, None)) if left_ref.id == right_ref.id => {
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
                Adt(met_ref, None).into_ty()
            }
            (
                Array(left_ty, left_len, left_sized, left_override),
                Array(right_ty, right_len, _, right_override),
            ) if left_len == right_len => {
                let mut left_ty = left_ty.clone();
                if let Some(override_) = left_override {
                    left_ty = self.in_left_scope(|this| this.join(&left_ty, &override_.value))?;
                }
                let mut right_ty = right_ty.clone();
                if let Some(override_) = right_override {
                    right_ty =
                        self.in_right_scope(|this| this.join(&right_ty, &override_.value))?;
                }
                Array(
                    self.meet(&left_ty, &right_ty)?,
                    left_len.clone(),
                    left_sized.clone(),
                    None,
                )
                .into_ty()
            }
            (Slice(left_ty, left_sized, left_override), Slice(right_ty, _, right_override)) => {
                let mut left_ty = left_ty.clone();
                if let Some(override_) = left_override {
                    left_ty = self.in_left_scope(|this| this.join(&left_ty, &override_.value))?;
                }
                let mut right_ty = right_ty.clone();
                if let Some(override_) = right_override {
                    right_ty =
                        self.in_right_scope(|this| this.join(&right_ty, &override_.value))?;
                }
                Slice(self.meet(&left_ty, &right_ty)?, left_sized.clone(), None).into_ty()
            }
            _ => return Err(mkerr()),
        })
    }
}
