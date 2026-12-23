use itertools::Itertools;
use petgraph::{
    graphmap::DiGraphMap,
    visit::{Dfs, Walker},
};
use std::{
    borrow::Cow,
    mem,
    ops::{
        ControlFlow::{self, Break, Continue},
        Index,
    },
};

use crate::ast::*;
use crate::formatter::{AstFormatter, IntoFormatter};
use crate::pretty::FmtWithCtx;
use crate::transform::add_missing_info::borrow_check::{Error, ResultExt};
use crate::utils::result_to_flow;

use super::{SubtypeChecker, TypeJoiner};

/// The context needed to typecheck values. Always check for well-formedness before computing the
/// type or normalizing a value. We maintain the invariant that values are normalized.
///
/// This context has two kinds of implementers: "check" style implementers understand
/// `require_outlives`, `end_lifetime` etc as checks: the postcondition of the call must already
/// hold in the current state. "inference" style implementers understand these are constraints:
/// they may change the current state in order to make the postcondition hold.
///
/// Some input types may be "inference variables" (we use the term loosely), represented as
/// `Free(..)` type variables. We treat them as fixed inputs for type/subtype-checking, resolved
/// using `read_inference_var`. As environment changes in e.g. `end_lifetime` can affect these
/// types, they should be resolved as late as possible and re-resolved after an environment change.
/// That's not soundness-critical but affects precision.
pub trait TypecheckCtx<'krate>: Sized {
    fn krate(&self) -> &'krate TranslatedCrate;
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

    fn ambient_generics(&self) -> &GenericParams;
    fn type_of_local(&self, local_id: LocalId) -> Ty;
    fn raise_incompatible_types(&mut self, subtype: &Ty, supertype: &Ty) -> Result<!, Error>;

    /// Read an inference variable's value, expressed in the body's outer scope. Returned values
    /// must not themselves contain inference variables.
    fn read_inference_var(&self, id: TypeVarId) -> Ty;
    /// Hold a value in an anonymous local so reorganizations like ending lifetimes affect its
    /// type. **Must** be used whenever a type is held across an operation that can affect the
    /// current state, like `check_subtype`.
    ///
    /// The callback receives a `Free` type variable that resolves to the local's current type.
    /// Inference variables in the returned value are resolved before removing the local; the
    /// variable must not otherwise escape the callback. Types are expressed in the body's outer
    /// scope, as with `read_inference_var`.
    fn make_type_updateable<R: TyVisitable>(
        &mut self,
        ty: Ty,
        f: impl FnOnce(&mut Self, Ty) -> Result<R, Error>,
    ) -> Result<R, Error>;
    /// The opposite of `make_type_updateable`: replaces any `Free` type variables in `value` with
    /// their current value. Warning: the returned value is only valid until the next
    /// reorganization, e.g. `check_subtype`. Types are expressed in the body's outer
    /// scope, as with `read_inference_var`.
    fn make_inspectable<U: TyVisitable>(&self, mut value: U) -> U {
        struct Resolve<'a, T>(&'a T);
        impl<'k, T: TypecheckCtx<'k>> VarsVisitor for Resolve<'_, T> {
            fn visit_type_var(&mut self, var: TypeDbVar) -> Option<Ty> {
                match var {
                    DeBruijnVar::Free(id) => Some(self.0.read_inference_var(id)),
                    DeBruijnVar::Bound(..) => None,
                }
            }
        }
        value.visit_vars(&mut Resolve(self));
        value
    }

    /// Generate a new region, unique among the current function body..
    fn fresh_region(&mut self, span: Span) -> Region;
    /// Ensure the input lifetime is live.
    fn start_lifetime(&mut self, span: Span, lifetime: &Region) -> Result<(), Error>;
    /// Ensure the selected regions are live and ensure they stay live for the duration of the operation.
    fn with_live_lifetimes<R>(
        &mut self,
        span: Span,
        regions: &SeqHashSet<Region>,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error>;
    /// Ensure the input lifetime is dead, and ensure there are no borrows/loans/types that mention
    /// it left in the state.
    fn end_lifetime(&mut self, span: Span, lifetime: &Region) -> Result<(), Error>;
    /// Check whether this outlives relation holds. This does not change the environment.
    fn does_outlive(&self, longer: &Region, shorter: &Region) -> bool;
    /// Require that this outlives relation hold.
    fn require_outlives(
        &mut self,
        span: Span,
        longer: &Region,
        shorter: &Region,
    ) -> Result<(), Error>;
    /// Take a borrow of the given place. This changes the environment even in "check" mode, by
    /// storing a new loan at place `place`.
    fn take_borrow(
        &mut self,
        span: Span,
        place: &Place,
        lifetime: Region,
        kind: BorrowKind,
        promised: Option<&Ty>,
        shared_for: Option<&Region>,
    ) -> Result<Ty, Error>;

    /// Get a hold of a Typechecker object, that can perform various checks.
    fn typecheck(&mut self, span: Span) -> TypeChecker<'_, Self> {
        TypeChecker::new(self, span)
    }
    /// Typecheck this value.
    fn check_wf<U: AstVisitable>(&mut self, span: Span, value: &U) -> Result<(), Error> {
        self.typecheck(span).check_wf(value)
    }
    /// Compute the output of projecting this type.
    fn project_type(
        &mut self,
        span: Span,
        ty: &Ty,
        projection: &ProjectionElem,
    ) -> Result<Ty, Error> {
        self.typecheck(span).project_type(ty, projection)
    }
    /// Forget an index override on a slice/array by joining it back into the element type.
    fn fold_slice_override(&mut self, span: Span, ty: &Ty) -> Result<Ty, (Ty, Ty)> {
        self.typecheck(span).fold_slice_override(ty)
    }
    /// Compute the type of this place.
    fn type_of_place(&mut self, span: Span, place: &Place) -> Result<Ty, Error> {
        self.typecheck(span).type_of_place(place)
    }
    /// Compute the type of this rvalue.
    fn type_of_rvalue(&mut self, span: Span, rvalue: &Rvalue) -> Result<Ty, Error> {
        self.check_wf(span, rvalue)?;
        self.typecheck(span).type_of_rvalue(rvalue)
    }
    /// Compute the output type of this call.
    fn type_of_call_output(&mut self, span: Span, call: &Call) -> Result<Ty, Error> {
        self.check_wf(span, call)?;
        self.typecheck(span).type_of_call_output(call)
    }

    /// Get a hold of a SubtypeChecker object, that can perform various checks.
    fn subtypecheck(&mut self, span: Span) -> SubtypeChecker<'_, Self> {
        SubtypeChecker::new(self, span)
    }
    fn ensure_subtype(&mut self, span: Span, subtype: &Ty, supertype: &Ty) -> Result<(), Error> {
        self.subtypecheck(span).relate_covariant(subtype, supertype)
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
        if outer_shorters
            .iter()
            .any(|(_, a)| outer_longers.iter().any(|(_, b)| self.does_outlive(a, b)))
        {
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

    fn join_tys(
        &mut self,
        span: Span,
        left: &Ty,
        right: &Ty,
        error_context: &str,
    ) -> Result<Ty, Error> {
        TypeJoiner::new(self, span)
            .join(left, right)
            .map_err(|(left, right)| {
                let fmt = self.krate().into_fmt();
                let fmt = fmt.push_binder(Cow::Borrowed(self.ambient_generics()));
                Error::unsupported(format!(
                    "unsupported type join {error_context}: {} ^ {}",
                    left.with_ctx(&fmt),
                    right.with_ctx(&fmt),
                ))
            })
    }
}

/// A type context just for normalizing values. Panics if an unsupported operation is tried.
pub struct NormalizationCtx<'a> {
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

    fn read_inference_var(&self, _: TypeVarId) -> Ty {
        panic!("`NormalizationCtx` has no inference variables")
    }

    fn make_type_updateable<R: TyVisitable>(
        &mut self,
        ty: Ty,
        f: impl FnOnce(&mut Self, Ty) -> Result<R, Error>,
    ) -> Result<R, Error> {
        // Normalization does not reorganize values.
        f(self, ty)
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
    fn take_borrow(
        &mut self,
        _: Span,
        _: &Place,
        _: Region,
        _: BorrowKind,
        _: Option<&Ty>,
        _: Option<&Region>,
    ) -> Result<Ty, Error> {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn does_outlive(&self, _: &Region, _: &Region) -> bool {
        panic!("`NormalizationCtx` should only be used for normalization")
    }
    fn raise_incompatible_types(&mut self, _: &Ty, _: &Ty) -> Result<!, Error> {
        panic!("`NormalizationCtx` should only be used for normalization")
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
    pub fn in_scope<R>(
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

    /// Keep these lifetimes live during the operation. Regions are expressed in the current
    /// binder scope and must not depend on a local binder.
    fn with_live_lifetimes<R>(
        &mut self,
        regions: &SeqHashSet<Region>,
        f: impl FnOnce(&mut TypeChecker<'_, T>) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let regions = regions
            .iter()
            .map(|region| {
                region
                    .clone()
                    .move_from_under_binders(self.binders.depth())
                    .ok_or_else(|| Error::unsupported("lifetime depends on a local binder"))
            })
            .collect::<Result<SeqHashSet<_>, _>>()?;
        self.ctx.with_live_lifetimes(self.span, &regions, |ctx| {
            TypeChecker::in_scope(ctx, self.span, self.inside_fn_ptr, &mut self.binders, f)
        })
    }

    /// Hold the value in an anonymous local so reorganizations like ending lifetimes affect its
    /// type. **Must** be used whenever a type is held across an operation that can affect the
    /// current state, like `check_subtype`. The type must not mention inner bound variables.
    fn make_type_updateable<R: TyVisitable>(
        &mut self,
        ty: Ty,
        f: impl FnOnce(&mut TypeChecker<'_, T>, Ty) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let depth = self.binders.depth();
        let ty = ty
            .move_from_under_binders(depth)
            .ok_or_else(|| Error::unsupported("temporary type depends on a local binder"))?;
        let result = self.ctx.make_type_updateable(ty, |ctx, ty| {
            let result = TypeChecker::in_scope(
                ctx,
                self.span,
                self.inside_fn_ptr,
                &mut self.binders,
                |this| f(this, ty.move_under_binders(depth)),
            )?;
            result
                .move_from_under_binders(depth)
                .ok_or_else(|| Error::unsupported("temporary result depends on a local binder"))
        })?;
        Ok(result.move_under_binders(depth))
    }

    /// Normalize this type enough to reveal the head constructor.
    /// FIXME(completeness): do more than just assoc types: metadata, instanciated type outlives, constants.
    fn whnf(&self, ty: &Ty) -> Result<Ty, Error> {
        struct Whnf<'a, 't, T> {
            tck: &'t TypeChecker<'a, T>,
            steps: usize,
        }
        impl<'k, T: TypecheckCtx<'k>> Whnf<'_, '_, T> {
            /// Increment a counter to catch runaway normalization loops.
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
                            // Don't try handling higher-ranked predicates.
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
                TyKind::Borrowck(BorrowckTy::Loan(_, inner, kind)) if !kind.is_unique() => {
                    ty = inner
                }
                TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { current, .. }) => ty = current,
                _ => break,
            }
        }
        let mut projected = projection.project_type(self.krate(), ty)?;
        // Field and metadata projections can instantiate types from declarations.
        let instantiates_type = match (ty.skip_overrides().kind(), projection) {
            (TyKind::Adt(_), ProjectionElem::Field(_, field_id)) => ty
                .adt_override()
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
        use BorrowckTy::*;
        use TyKind::*;
        Ok(match ty.kind() {
            Borrowck(Loan(region, inner, kind)) => Borrowck(Loan(
                region.clone(),
                self.fold_slice_override(inner)?,
                *kind,
            ))
            .into_ty(),
            Borrowck(TwoPhaseLoan {
                shared_for,
                current,
                promised,
                wrapped,
            }) => Borrowck(TwoPhaseLoan {
                shared_for: shared_for.clone(),
                current: self.fold_slice_override(current)?,
                promised: promised.clone(),
                wrapped: wrapped.clone(),
            })
            .into_ty(),
            Borrowck(SliceOverride(base, override_)) => {
                let mut base = base.clone();
                let mut kind = base.as_mut();
                let inner = kind
                    .as_array_or_slice_mut()
                    .expect("slice override on non-slice type");
                *inner = self.join_tys(inner, &override_.value)?;
                drop(kind);
                base
            }
            _ => ty.clone(),
        })
    }

    pub fn require_outlives(&mut self, longer: &Region, shorter: &Region) -> Result<(), Error> {
        self.ctx
            .prove_outlives_in_scope(self.span, &self.binders, longer, shorter)
    }

    pub fn require_outlives_preds(&mut self, predicates: &[PolyOutlivesPred]) -> Result<(), Error> {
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
        let ty = self.type_of_operand(operand)?;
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
                promised,
                shared_for,
                // FIXME(completeness): check the metadata type
                ptr_metadata: _,
            } => self.ctx.take_borrow(
                span,
                place,
                lifetime.clone(),
                *kind,
                promised.as_ref(),
                shared_for.as_ref(),
            )?,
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
                let base_ty = TyKind::Adt(tref.clone()).into_ty();
                // Do the necessary reorganizations first.
                for (index, op) in operands.iter().enumerate() {
                    let operand_ty = self.type_of_operand(op)?.clone();
                    let field_id = union_field_id.unwrap_or(FieldId::from_usize(index));
                    let projection = ProjectionElem::Field(*variant_id, field_id);
                    let field_ty = self.project_type(&base_ty, &projection)?;
                    self.ensure_subtype(&operand_ty, &field_ty)?;
                }
                // Construct the override.
                let mut adt_override = AdtOverride {
                    variant: *variant_id,
                    field_types: IndexMap::new(),
                };
                for (index, op) in operands.iter().enumerate() {
                    let operand_ty = self.type_of_operand(op)?;
                    if !operand_ty.has_borrowck_subtype() {
                        continue;
                    }
                    let field_id = union_field_id.unwrap_or(FieldId::from_usize(index));
                    adt_override.field_types.insert(field_id, operand_ty);
                }
                if adt_override.variant.is_some() || !adt_override.field_types.is_empty() {
                    TyKind::Borrowck(BorrowckTy::AdtOverride(base_ty, adt_override)).into_ty()
                } else {
                    base_ty
                }
            }
            Rvalue::Aggregate(AggregateKind::Array(elem_ty, len, sized), operands) => {
                // FIXME(completeness): check the proof is for the right thing
                // FIXME(completeness): check the length is the number of operands
                for operand in operands {
                    let ty = self.type_of_operand(operand)?;
                    self.ensure_subtype(&ty, elem_ty)?;
                }
                TyKind::Array(elem_ty.clone(), len.clone(), sized.clone()).into_ty()
            }
            Rvalue::Aggregate(AggregateKind::RawPtr(pointee_ty, kind), operands) => {
                // FIXME(completeness): check the type of the metadata
                let [pointer, _metadata] = operands.as_slice() else {
                    return Err(Error::malformed(
                        "raw pointer aggregate without exactly two operands",
                    ));
                };
                let pointer_ty = self.type_of_operand(pointer)?;
                let Some(_) = pointer_ty
                    .skip_overrides()
                    .builtin_deref(self.krate())
                    .cloned()
                else {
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
                TyKind::Array(operand_ty, count.clone(), elem_is_sized.clone()).into_ty()
            }
            Rvalue::BinaryOp(op, ty, lhs, rhs) => {
                // FIXME(completeness): check the types of the operands are compatible with the
                // operation
                let lhs_ty = self.type_of_operand(lhs)?;
                self.ensure_subtype(&lhs_ty, ty)?;
                let rhs_ty = self.type_of_operand(rhs)?;
                // Shifts allow a different integer type for the right operand.
                if !matches!(op, BinOp::Shl(_) | BinOp::Shr(_)) {
                    self.ensure_subtype(&rhs_ty, ty)?;
                }
                match op {
                    BinOp::Eq | BinOp::Lt | BinOp::Le | BinOp::Ne | BinOp::Ge | BinOp::Gt => {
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
                    | BinOp::Shr(_) => ty.clone(),
                }
            }
            Rvalue::UnaryOp(UnOp::Not | UnOp::Neg(_), operand) => {
                // FIXME(completeness): check that the operand type supports this operation
                self.type_of_operand(operand)?.clone()
            }
            Rvalue::UnaryOp(UnOp::Cast(kind), operand) => {
                let mut operand_ty = self.type_of_operand(operand)?.clone();
                if matches!(kind, CastKind::Unsize(..)) {
                    // Unsizing wants to look at the base ADT/array types.
                    operand_ty = self.make_type_updateable(
                        operand_ty.clone().without_overrides(),
                        |this, base_ty| {
                            this.check_wf(&base_ty)?;
                            this.ensure_subtype(&operand_ty, &base_ty)?;
                            Ok(base_ty)
                        },
                    )?;
                }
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
                                (Array(inner, _, sized), Slice(..)) => {
                                    Slice(inner.clone(), sized.clone()).into_ty()
                                }
                                (Ref(kind, region, inner, promised), Ref(_, _, target, _)) => {
                                    let promised = promised.as_ref().map(|ty| unsize(ty, target));
                                    Ref(*kind, region.clone(), unsize(inner, target), promised)
                                        .into_ty()
                                }
                                (RawPtr(inner, kind), RawPtr(target, _)) => {
                                    RawPtr(unsize(inner, target), *kind).into_ty()
                                }
                                (Adt(source), Adt(target)) if source.id == target.id => {
                                    let mut source = source.clone();
                                    for (source, target) in
                                        source.generics.types.iter_mut().zip(&target.generics.types)
                                    {
                                        *source = unsize(source, target);
                                    }
                                    source.generics.trait_refs = target.generics.trait_refs.clone();
                                    Adt(source).into_ty()
                                }
                                _ => source.clone(),
                            }
                        }
                        let coerced = unsize(&operand_ty, target);
                        self.make_type_updateable(coerced, |this, coerced| {
                            this.check_wf(&coerced)?;
                            this.ensure_subtype(&coerced, target)?;
                            Ok(coerced)
                        })?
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
        // The lifetimes of `call` are kept live, but those of `signature` may not be. Checking one
        // argument must not invalidate the signature.
        self.with_live_lifetimes(&signature.collect_regions(), |this| {
            for (operand, expected_ty) in call.args.iter().zip(&signature.inputs) {
                let operand_ty = this.type_of_operand(operand)?;
                this.ensure_subtype(&operand_ty, expected_ty)?;
            }
            Ok(signature.output)
        })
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
        // Resolve inference vars to their recorded value.
        if let TyKind::TypeVar(DeBruijnVar::Free(id)) = ty {
            let ty = self
                .ctx
                .read_inference_var(*id)
                .move_under_binders(self.binders.depth());
            return self.visit(&ty);
        }

        let old_inside_fn_ptr = self.inside_fn_ptr;
        self.inside_fn_ptr |= matches!(ty, TyKind::FnPtr(_));
        let result = self.visit_inner(ty);
        self.inside_fn_ptr = old_inside_fn_ptr;
        result?;

        match ty {
            TyKind::Borrowck(BorrowckTy::Reserved(_, inner))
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
            let ty = self.type_of_place(place)?.without_unindirected_loans();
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
