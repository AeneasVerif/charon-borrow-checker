//! # A borrow-checker based on a flow-dependent type system.
//!
//! This type system expresses loans, borrows, and moved-out places as types. An operation like
//! taking a borrow changes the type of the place to now have a loan type there, linked with the
//! output reference by a lifetime. This type system is flow-dependent, which means that each local
//! can have a different type at each program point. The type system is described in a research
//! paper, linked in the `README.md`.
//!
//! The type system gives us the rules about how these types behave. The role of our borrow-checker
//! is to do type inference: we have to infer a type for each local at each program point, as well
//! as the outlives relationships between the various lifetimes involved.
//!
//! Charon gives us the types of each local as rustc sees them, so we have to infer only the new
//! special borrow-checking types: loans, overrides, promised types, etc.
//!
//! We are free to pick any types/outlives, as long as the final choice is coherent as per the type
//! system and user annotations. Our borrow-checker work like a lazy type-checker: we type-check
//! every node in the function body, and lazily record outlives relationships or cause other state
//! changes if needed to make the current node be type-valid.
//!
//! The core operation of this type system is subtyping. Is it written "T <= U" and is involved in
//! most of the operations. So the most soudness-sensitive part of our borrow-checker is the
//! subtype checker, over in the [`crate::typecheck`] module. The typechecking logic and the order
//! in which we execute operations is also sensitive. The least sensitive part is joins: they are
//! an untrusted heuristic that can at worst cause a valid program to be rejected.
//!
//! The implementation is structured a bit like an abstract interpreter: the core step is the
//! "execution" (really: lazy type-checking) of a statement in a given state, which produces an
//! updated state. We then do borrow-checking in three phases:
//! - the inference phase executes the body in a loop until the states at join points converge;
//! - the tracing phase then does a single execution pass using these join states and records the
//!   needed environment reorganizations as statements in the body;
//! - the checking phase then does another execution pass, checking that the trace does indeed
//!   provide justification for each statement.
//!
//! A state is represented by `State`. Executing a statement is `run_statement`/`run_terminator`.
//! The entrypoint of the module is the `transform_ctx` method, which gets called by our
//! transformation pass manager; see also `transform/mod.rs`.
//!
//! ## Correspondance with the formalism
//!
//! The exact relationship between this and the formalism is intended as follows: take a program
//! that passed this borrow-checking. The final program has a recorded trace of
//! `BorrowckStatement`s. Each consecutive series of such statements is understood as a single
//! "environment reorganization" of the formalism. Using the trace we can thus reconstruct complete
//! environments at each program point. If our implementation is correct, this admits a valid
//! derivation in the formalism's type system.
//!
//! Some extra details of this correspondance:
//! - Our types go beyond what the formalism can represent, e.g. it has traits and slice indexing
//!   etc. One may easily imagine how the formalism would be extended to support those.
//! - Drop flags should be handled specially: for any local that is labeled as a drop flag
//!   (`Local.drop_flag_for`), record a symbolic boolean, and update that boolean whenever that local
//!   is updated. We checked already that this local is only ever assigned constant values. Then,
//!   each `MaybeMovedOut(T)` becomes `if b then T else bottom`, where `b` is the symbolic drop flag
//!   boolean corresponding to the place where the `MaybeMovedOut` is found. If there is no such drop
//!   flag, then this becomes just `Bottom`.
//! - We distinguish `MovedOut` and `Bottom` in order to only introduce `MaybeMovedOut` when this
//!   is justified by drop flags; this is an implementation detail and they can both be mapped to
//!   `Bottom` in the final derivation.
//! - To check the body in one go, one must first choose a state at each join point; to make this
//!   easy we start every join block with a series of `CheckType`/`CheckOutlives` statements that
//!   fully constrain the state. Valid join states can be recovered from these.
//!
//! ## A note abound closures
//!
//! Closures are special in Rust: they are borrow-checked together with their parent. Concretely
//! this means that Charon translation gives us incomplete information: we represent closures like
//! structs together with explicit impls for the `Fn*` traits, but these impls actually may not
//! have enough outlives constraints for the closure body to typecheck.
//!
//! We therefore borrow-check them as follows: when borrow-checking the closure body (which is the
//! body of one of the `Fn::call/FnMut::call_mut/FnOnce::call_once` methods), if we require an
//! outlives constraint between the lifetime parameters that doesn't exist, we add it to the
//! `GenericParams` of the closure impls. Then, when the closure is mentioned by its parent, we'll
//! use this fleshed-out `GenericParams`. In this sense, we're doing a bit of cross-body
//! borrow-checking.
//!
//! For this to work, we must borrow-check each closure before any of its impls is mentioned by its
//! parent. Thankfully closures cannot be recursive so this works by a simple sort.
use derive_generic_visitor::*;
use itertools::Itertools;
use petgraph::graphmap::DiGraphMap;
use petgraph::visit::{DfsPostOrder, Walker};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::mem;

use crate::formatter::{AstFormatter, FmtCtx, IntoFormatter};
use crate::pretty::FmtWithCtx;
use crate::transform::{TransformCtx, ctx::TransformPass};
use crate::typecheck::{NormalizationCtx, TypeJoiner, TypecheckCtx};
use crate::ullbc_ast::*;
use crate::utils::transitive_graph::{Relation, TransitiveGraph};
use crate::utils::vec_cursor::VecCursor;

mod place_access;

use place_access::{PlaceAccess, VisitBorrowckPlaces};

pub struct Transform;
impl TransformPass for Transform {
    fn should_run(&self, options: &crate::options::TranslateOptions) -> bool {
        options.charon_borrow_check
    }
    fn transform_ctx(&self, ctx: &mut TransformCtx) {
        // All lifetimes in globals are static.
        for global in &mut ctx.translated.global_decls {
            global.ty = global.ty.clone().replace_erased_regions(|| Region::Static);
        }
        for fun in &mut ctx.translated.fun_decls {
            if let FunSource::GlobalInitializer(global_ref) = &fun.src {
                fun.signature.output = ctx.translated.global_decls[global_ref.id]
                    .ty
                    .clone()
                    .substitute(&global_ref.generics);
            }
        }

        // Gather info about the closures of this crate. See the module docs for why closures are
        // special.
        let closures: SeqHashMap<FunDeclId, ClosureBorrowCheckInfo> = ctx
            .translated
            .type_decls
            .iter()
            .filter_map(|tdecl| {
                let TypeSource::Closure { info } = &tdecl.src else {
                    return None;
                };
                let impls = [
                    Some(info.fn_once_impl.skip_binder.id),
                    info.fn_mut_impl.as_ref().map(|r| r.skip_binder.id),
                    info.fn_impl.as_ref().map(|r| r.skip_binder.id),
                ]
                .into_iter()
                .flatten()
                .collect_vec();
                // These are the signature regions between which we may infer extra outlives
                // requirements. These are the struct lifetimes, not the impl ones, as we musn't
                // infer outlives with the higher-ranked regions.
                let regions: SeqHashSet<_> = tdecl
                    .generics
                    .identity_args()
                    .regions
                    .into_iter()
                    .chain([Region::Static])
                    .collect();
                Some((
                    info.closure_body.id,
                    ClosureBorrowCheckInfo { impls, regions },
                ))
            })
            .collect();

        // Borrow-check closures first.
        let fun_order = {
            // Closures have incomplete information: we must infer some outlives relationships
            // between the lifetimes of their ADT before they get used (see module docs). We
            // construct a dependency graph in order to borrow-check each closure before its
            // parent, which may itself be a closure.
            let mut closure_dependencies = DiGraphMap::<FunDeclId, ()>::new();
            for id in closures.keys().copied() {
                let Some(fun) = ctx.translated.fun_decls.get(id) else {
                    continue;
                };
                fun.body.dyn_visit(|type_ref: &TypeDeclRef| {
                    if let Some(TypeDecl {
                        src: TypeSource::Closure { info },
                        ..
                    }) = ctx.translated.type_decls.get(type_ref.id)
                    {
                        closure_dependencies.add_edge(id, info.closure_body.id, ());
                    }
                });
                fun.body.dyn_visit(|dependency: &FunDeclId| {
                    if closures.contains_key(dependency) {
                        closure_dependencies.add_edge(id, *dependency, ());
                    }
                });
            }

            let mut dfs = DfsPostOrder::empty(&closure_dependencies);
            dfs.stack = closures.keys().copied().collect();
            (&mut dfs)
                .iter(&closure_dependencies)
                .chain(
                    ctx.translated
                        .fun_decls
                        .all_indices()
                        .filter(|id| !closures.contains_key(id)),
                )
                .collect_vec()
        };

        for fun_id in fun_order {
            if let Some(fun) = ctx.translated.fun_decls.get(fun_id) {
                let span = fun.item_meta.span;
                let is_local = fun.item_meta.is_local;
                ctx.with_def_id(fun_id, is_local, span, |ctx| {
                    Transform::borrow_check(ctx, fun_id, &closures);
                })
            }
        }
    }
}

struct ClosureBorrowCheckInfo {
    impls: Vec<TraitImplId>,
    regions: SeqHashSet<Region>,
}

impl Transform {
    /// Borrow-check the selected function. If successful, this records in the function body a
    /// trace that exhibits a valid derivation in the formalism of the paper (see `README.md`). For
    /// closures, this may also record extra closures outlives predicates to the `Fn*` impls and
    /// methods of the closure.
    fn borrow_check(
        ctx: &mut TransformCtx,
        fun_id: FunDeclId,
        closures_info: &SeqHashMap<FunDeclId, ClosureBorrowCheckInfo>,
    ) {
        let Some(fun) = ctx.translated.fun_decls.get_mut(fun_id) else {
            return;
        };
        if !fun.body.is_unstructured() {
            return;
        }

        // Extract all the info we need from `fun` so we can release the borrow on `ctx`.
        let span = fun.item_meta.span;
        let is_global_initializer = matches!(fun.src, FunSource::GlobalInitializer(_));
        let fun_generics = fun.generics.clone();
        let mut signature = fun.signature.as_ref().clone();
        let mut fun_body = mem::replace(&mut fun.body, Body::Opaque);
        let body = fun_body.as_unstructured_mut().unwrap();

        let mut inferred_types = RefCell::new(InferredTypes::default());
        let result = (|| -> Result<_, Error> {
            let (start_state, return_state, panic_state, signature_outlives) = Self::prepare_body(
                ctx,
                span,
                &fun_generics,
                &mut signature,
                body,
                inferred_types.get_mut(),
            )?;

            let is_join_block = {
                let mut predecessors = body.body.map_ref(|_| 0usize);
                for block in &body.body {
                    for target in block.targets() {
                        predecessors[target] += 1;
                    }
                }
                predecessors.map(|count| count > 1)
            };

            let fmt_ctx = ctx.into_fmt();
            let fmt_ctx = fmt_ctx.set_generics(&fun_generics);
            let fmt_ctx = fmt_ctx.set_locals(&body.locals);
            let original_body_region_count = body.bound_body_regions;
            let mut body_ctx = BodyCtxt {
                ctx,
                fmt_ctx: &fmt_ctx,
                locals: &body.locals,
                item_generics: &fun_generics,
                bound_body_regions: Cell::from_mut(&mut body.bound_body_regions),
                original_body_region_count,
                inferred_types: &inferred_types,
                join_states: RefCell::new(SeqHashMap::new()),
                is_join_block,
                block_kinds: body.body.map_ref(|block| block.kind),
                signature_outlives,
                is_global_initializer,
                return_state,
                panic_state,
            };

            // Check that the argument types satisfy their local annotations.
            let mut start_state = {
                let mut initial = BorrowCheckCtxt::new(
                    &body_ctx,
                    start_state,
                    BorrowckPhase::Infer,
                    VecCursor::owned(),
                );
                for (i, ty) in signature.inputs.iter().enumerate() {
                    let local_id = LocalId::new(i + 1);
                    if let Some(annotated_ty) = initial.candidate_local_type(span, local_id)? {
                        initial.subtypecheck(span).relate_modulo_loans_and_bottoms(
                            Variance::Covariant,
                            ty,
                            &annotated_ty,
                        )?;
                    }
                }
                for local in &body.locals.locals {
                    for constraint in &local.borrowck_constraints {
                        initial.check_wf(local.span, &constraint.ty)?;
                    }
                }
                initial.prune_state();
                initial.prune_graph();
                initial.state
            };

            // Run the inference logic to determine the state at each join point. We discard
            // any errors and let validation report them nicely.
            let _ = body_ctx.infer_join_states(&body.body, start_state.clone());

            // Reset the inferred types; we use join states as source of truth instead.
            inferred_types.borrow_mut().reset_types();

            // Use the inferred join states to run once over the body, adding borrowck statements
            // as a trace.
            let new_outlives = body_ctx.run_with_join_states(
                &mut body.body,
                start_state.clone(),
                BorrowckPhase::RecordTrace,
                closures_info.get(&fun_id).map(|info| &info.regions),
            )?;

            // The closure bounds we inferred above are now assumptions. We update the items
            // themselves below, once we can release the borrow on `ctx`.
            for OutlivesPred(longer, shorter) in &new_outlives {
                body_ctx
                    .signature_outlives
                    .add_edge(longer.clone(), shorter.clone());
                start_state
                    .region_graph
                    .add_edge(longer.clone(), shorter.clone());
            }

            // Prepare the final body: resolve inference vars and deduplicate the trace.
            body.body.visit_vars(&mut &*inferred_types.borrow());
            deduplicate_borrowck_statements(&mut body.body, body_ctx.locals);

            // Recover join types and outlives from the trace. This retains the inferred
            // reachability and binding initialization, as recomputing it is not straightforward.
            body_ctx.recover_join_states(&body.body);
            // Run a final time, checking that the trace justifies each statement.
            body_ctx.run_with_join_states(
                &mut body.body,
                start_state,
                BorrowckPhase::Check,
                None,
            )?;

            // If we're in a closure, we record the newly inferred outlives requirements in the
            // impl and methods.
            if let Some(closure_info) = closures_info.get(&fun_id) {
                let new_outlives = new_outlives
                    .iter()
                    .cloned()
                    .map(RegionBinder::empty)
                    .collect_vec();
                for &impl_id in &closure_info.impls {
                    if let Some(timpl) = ctx.translated.trait_impls.get_mut(impl_id) {
                        timpl.generics.outlives.extend(new_outlives.iter().cloned());
                        // Method declarations have the impl generics as a prefix, so we can keep
                        // the same region ids.
                        for method in &timpl.methods {
                            let method_id = method.skip_binder.id;
                            if let Some(method) = ctx.translated.fun_decls.get_mut(method_id) {
                                method
                                    .generics
                                    .outlives
                                    .extend(new_outlives.iter().cloned());
                            }
                        }
                    }
                }
            }

            body.bound_body_regions = renumber_body_regions(body);

            Ok(())
        })()
        .inspect_err(|err| {
            body.body[START_BLOCK_ID]
                .statements
                .insert(0, err.to_statement(span));
            // Inference may have failed before we substituted its results into the body.
            body.body.visit_vars(&mut &*inferred_types.borrow());
        });

        // Put the body back.
        let fun = ctx.translated.fun_decls.get_mut(fun_id).unwrap();
        fun.body = fun_body;

        let expected_success = fun
            .item_meta
            .attr_info
            .attributes
            .iter()
            .find_map(|attr| match attr {
                Attribute::BorrowCheck { does_pass, .. } => Some(*does_pass),
                _ => None,
            })
            .unwrap_or(true);
        match (result, expected_success) {
            (Ok(_), true) | (Err(_), false) => {}
            (Ok(_), false) => {
                crate::register_error!(
                    ctx,
                    span,
                    "borrow checking unexpectedly succeeded despite \
                     `#[charon::borrow_check(..., does_fail)]`"
                );
            }
            (Err(err), true) => {
                crate::register_error!(ctx, span, "borrow checking unexpectedly failed: {err:?}");
            }
        }
    }

    fn prepare_body(
        ctx: &TransformCtx,
        span: Span,
        fun_generics: &GenericParams,
        signature: &mut FunSig,
        body: &mut ExprBody,
        inferred_types: &mut InferredTypes,
    ) -> Result<(State, State, State, TransitiveGraph<Region>), Error> {
        // Erased lifetimes in the function header are missing information; we can't soundly
        // borrow-check such a function.
        error_on_erased_regions(fun_generics)?;
        error_on_erased_regions(signature)?;
        set_static_regions_in_constants(body);

        // Normalize the signature and body before importing their types into the checker.
        let mut normalization_ctx = NormalizationCtx {
            krate: &ctx.translated,
            generics: fun_generics,
        };
        let mut normalizer = normalization_ctx.typecheck(span);
        let _ = normalizer.normalize(signature);
        let _ = normalizer.normalize(body);

        let (start_state, return_state, panic_state, signature_outlives) =
            State::new(fun_generics, signature, body);

        // Put inference variables in all the locations where we need to infer a type.
        body.body.dyn_visit_mut(|place: &mut Place| {
            place.ty = inferred_types.new_variable(place.ty().clone());
        });
        body.body.dyn_visit_mut(|rvalue: &mut Rvalue| match rvalue {
            Rvalue::Aggregate(AggregateKind::Array(elem_ty, ..), _) => {
                *elem_ty = inferred_types.new_variable(elem_ty.clone());
            }
            Rvalue::Ref { promised, kind, .. } if RefKind::from(*kind).is_mut() => {
                *promised = Some(inferred_types.new_variable(promised.as_ref().unwrap().clone()));
            }
            _ => {}
        });

        // Also choose symbolic indices.
        body.body.dyn_visit_mut(|projection: &mut ProjectionElem| {
            if let ProjectionElem::Index { symbolic_index, .. } = projection {
                *symbolic_index = Some(SymbolicVal::fresh());
            }
        });

        assert_eq!(body.locals.arg_count, signature.inputs.len());
        // Types in the signature work like type annotations on the arg/return locals.
        for (local, ty) in body
            .locals
            .locals
            .iter_mut()
            .zip(std::iter::once(&signature.output).chain(&signature.inputs))
        {
            local.borrowck_constraints.push(PlaceTypeConstraint {
                place: Place::new(local.index, local.ty.clone()),
                ty: ty.clone(),
                variance: Variance::Covariant,
                modulo_loans_and_bottoms: true,
            });
        }
        Ok((start_state, return_state, panic_state, signature_outlives))
    }
}

#[derive(Debug, Clone)]
pub enum Error {
    Missing(ItemId),
    MalformedInput(String),
    Unsupported(String),
    BorrowCheck(String),
}

pub trait ResultExt<T> {
    fn ignore_missing(self, default: T) -> Self;
}
impl<T> ResultExt<T> for Result<T, Error> {
    fn ignore_missing(self, default: T) -> Self {
        match self {
            Err(Error::Missing(_)) => Ok(default),
            result => result,
        }
    }
}

impl From<ProjectError> for Error {
    fn from(err: ProjectError) -> Self {
        match err {
            ProjectError::ProjectMovedOut => Self::borrow_check("cannot project a moved-out value"),
            ProjectError::ProjectBottom => Self::borrow_check("cannot project a bottom"),
            ProjectError::ProjectMutLoan => {
                Self::borrow_check("cannot project into a mutable loan")
            }
            ProjectError::InactiveVariant => {
                Self::borrow_check("cannot access a field of an inactive enum variant")
            }
            ProjectError::UnknownIndexOverride => {
                Self::malformed("cannot index into an array or slice override")
            }
            ProjectError::MissingItem
            | ProjectError::InvalidProjection
            | ProjectError::CannotMutate => Self::malformed("invalid projection"),
        }
    }
}

impl Error {
    pub fn malformed(msg: impl Into<String>) -> Self {
        Self::MalformedInput(msg.into())
    }

    pub fn unsupported(msg: impl Into<String>) -> Self {
        Self::Unsupported(msg.into())
    }

    pub fn borrow_check(msg: impl Into<String>) -> Self {
        Self::BorrowCheck(msg.into())
    }

    fn to_statement(&self, span: Span) -> Statement {
        // A nop statement with a comment is displayed as just the comment.
        let mut st = Statement::new(span, StatementKind::Nop);
        st.comments_before.push(format!("error: {self:?}"));
        st
    }
}

use borrowck_state::{State, StateSnapshot};
mod borrowck_state {
    use super::*;

    /// The state of the borrow-checking information at the current program point.
    #[derive(Default, Clone)]
    pub struct State {
        /// The current type of each local. It can differ fr omthe declared type of the local in
        /// borrowck-only details like lifetimes, loans etc. A local has an entry iff it has been
        /// allocated in at least one of the branches leading to the current state (on allocation,
        /// the type is `MovedOut`).
        ///
        /// Invariant: types are normalized. At each type node, we have at most one loan and one
        /// `MaybeMovedOut` (outside the loan). This bounds the size of types and helps guarantee
        /// convergence.
        pub place_tys: IndexMap<LocalId, Ty>,
        /// Lifetimes live at this point.
        pub live_lifetimes: SeqHashSet<Region>,
        /// Outlives constraints at this point. An edge `a -> b` means `'a: 'b`.
        pub region_graph: TransitiveGraph<Region>,
        /// When we evaluate a type, we need it to stay affected by reorganizations. We use
        /// `make_type_updateable` for this, which stores the type in an anonymous local, after
        /// which a `Free(id)` type can be used in its stead and will be resolved to its up-do-date
        /// value when needed.
        pub updateable_types: SeqHashMap<TypeVarId, LocalId>,
        /// Whether this state is reachable from the start of the function. This takes into account
        /// that in a `match` where we know the active variant, only the branch for the active
        /// variant will be taken.
        pub reachable: bool,
        /// Locals initialized on at least one incoming path since their last `StorageLive`. Moving
        /// out does not clear this flag; used to detect bindings that require `mut`.
        pub initialized_locals: IndexVec<LocalId, bool>,
    }

    /// A snapshot of the live state at a point, used to check for convergence.
    pub struct StateSnapshot {
        reachable: bool,
        /// Type of each place.
        place_tys: IndexMap<LocalId, Ty>,
        initialized_locals: IndexVec<LocalId, bool>,
        region_graph: TransitiveGraph<Region>,
    }

    impl State {
        pub fn is_empty(&self) -> bool {
            self.place_tys.is_empty()
                && self
                    .initialized_locals
                    .iter()
                    .all(|initialized| !initialized)
                && self.live_lifetimes.is_empty()
                && self.region_graph.is_empty()
                && !self.reachable
        }

        /// Computes the starting, return and panic states, and the outlives relations declared in
        /// the signature.
        pub fn new(
            generics: &GenericParams,
            signature: &FunSig,
            body: &ExprBody,
        ) -> (Self, Self, Self, TransitiveGraph<Region>) {
            let mut outlives_graph = TransitiveGraph::new();
            outlives_graph.add_node(Region::Static);
            for region in generics.identity_args().regions {
                outlives_graph.add_node(region);
            }
            for OutlivesPred(longer, shorter) in generics
                .outlives
                .iter()
                .filter_map(|pred| pred.skip_binder.clone().move_from_under_binder())
                .flat_map(|pred| pred.normalize().collect_vec())
            {
                outlives_graph.add_edge(longer, shorter);
            }

            // Visit the body for any mention of an associated type, and record its lower bounds.
            // That way we have `'lub<T::Type>: 'lub<T>` in the outlives graph, and can make use of
            // this fact.
            {
                #[derive(Visitor)]
                struct AddProjectionOutlives<'a> {
                    graph: &'a mut TransitiveGraph<Region>,
                    binder_depth: DeBruijnId,
                }
                impl VisitorWithBinderDepth for AddProjectionOutlives<'_> {
                    fn binder_depth_mut(&mut self) -> &mut DeBruijnId {
                        &mut self.binder_depth
                    }
                }
                impl VisitAst for AddProjectionOutlives<'_> {
                    fn visit<U: AstVisitable>(&mut self, value: &U) -> ControlFlow<Self::Break> {
                        VisitWithBinderDepth::new(self).visit(value)
                    }

                    fn enter_ty(&mut self, ty: &Ty) {
                        if matches!(ty.kind(), TyKind::TraitType(..))
                            && !ty.type_info().has_erased_or_body_regions()
                            && let Some(ty) = ty.clone().move_from_under_binders(self.binder_depth)
                        {
                            for (longer, shorter) in
                                std::iter::successors(Some(Region::Lub(ty)), Region::lower_bound)
                                    .tuple_windows()
                            {
                                self.graph.add_edge(longer, shorter);
                            }
                        }
                    }
                }
                AddProjectionOutlives {
                    graph: &mut outlives_graph,
                    binder_depth: DeBruijnId::ZERO,
                }
                .visit_by_val_infallible(generics)
                .visit_by_val_infallible(signature)
                .visit_by_val_infallible(body);
            }

            let base_state = Self {
                reachable: true,
                place_tys: IndexMap::new(),
                updateable_types: SeqHashMap::new(),
                initialized_locals: body.locals.locals.map_ref(|_| false),
                live_lifetimes: outlives_graph.nodes().collect(),
                region_graph: outlives_graph.clone(),
            };

            // We start with the arguments initialized...
            let mut start_state = base_state.clone();
            for (i, ty) in signature.inputs.iter().enumerate() {
                let local_id = LocalId::new(i + 1);
                start_state.place_tys.insert(local_id, ty.clone());
                start_state.initialized_locals[local_id] = true;
            }
            // and end with a valid value in the return place.
            let mut return_state = base_state.clone();
            return_state
                .place_tys
                .insert(LocalId::ZERO, signature.output.clone());
            // Unwinding doesn't preserve any locals.
            let panic_state = base_state;

            start_state.prune();
            return_state.prune();
            (start_state, return_state, panic_state, outlives_graph)
        }

        pub fn deallocate(&mut self, local_id: LocalId) -> Option<Ty> {
            self.initialized_locals[local_id] = false;
            self.place_tys.remove(local_id)
        }

        pub fn type_of_local(&self, local_id: LocalId) -> Ty {
            self.place_tys
                .get(local_id)
                .cloned()
                .unwrap_or_else(Ty::moved_out)
        }

        pub fn is_live(&self, region: &Region) -> bool {
            matches!(region, Region::Lub(_) | Region::Var(_) | Region::Static)
                || self.live_lifetimes.contains(region)
        }

        pub fn live_region_graph(&self) -> TransitiveGraph<Region> {
            let regions = self
                .region_graph
                .nodes()
                .filter(|r| self.is_live(r))
                .collect();
            self.region_graph.restrict_to(&regions)
        }

        /// Drop from the state any lifetimes that aren't mentioned in the local types. We only
        /// forget their names; we keep any outlives relationship that transitively went through
        /// them.
        pub fn prune(&mut self) {
            // Only lifetimes mentioned in a type are live (besides the signature lifetimes).
            let mentioned = self.place_tys.collect_regions();
            self.live_lifetimes
                .retain(|lt| !lt.is_body() || mentioned.contains(lt));
        }

        /// Keep only regions used in the current state or in the body. Keeps any paths between
        /// these regions.
        pub fn prune_graph(&mut self, original_body_region_count: usize) {
            let regions = self
                .region_graph
                .nodes()
                .filter(|region| {
                    !region
                        .as_body()
                        .is_some_and(|id| id.index() >= original_body_region_count)
                        || self.live_lifetimes.contains(region)
                })
                .collect();
            self.region_graph = self.region_graph.restrict_to(&regions);
        }

        /// Snapshot the region graph, restricted to only live, frozen, or fixed regions.
        pub fn snapshot(&self, fixed_regions: &SeqHashSet<Region>) -> StateSnapshot {
            assert!(self.updateable_types.is_empty());
            let mut state = self.clone();
            state.prune();
            let mut regions = state.live_lifetimes.clone();
            regions.extend(fixed_regions.iter().cloned());
            regions.extend(
                state
                    .region_graph
                    .nodes()
                    .filter(|region| !region.is_body()),
            );
            let region_graph = state.region_graph.restrict_to(&regions);

            StateSnapshot {
                reachable: state.reachable,
                place_tys: state.place_tys,
                initialized_locals: state.initialized_locals,
                region_graph,
            }
        }
    }

    impl StateSnapshot {
        /// Whether these states have the same types and outlives constraints. Region names must
        /// match.
        pub fn equivalent_to(&self, other: &Self) -> bool {
            if self.reachable != other.reachable
                || self.initialized_locals != other.initialized_locals
            {
                return false;
            }
            struct RelateRegions {
                relation: Relation<Region, Region>,
            }
            impl Visitor for RelateRegions {
                type Break = ();
            }

            // Check the two types for full equality, and record the regions they mention.
            impl ZipAst for RelateRegions {
                fn visit_region(
                    &mut self,
                    left: &Region,
                    right: &Region,
                ) -> ControlFlow<Self::Break> {
                    if left != right {
                        return Break(());
                    }
                    self.relation.insert(left.clone(), right.clone());
                    Continue(())
                }
            }

            let mut visitor = RelateRegions {
                relation: Relation::new(),
            };
            let local_ids: SeqHashSet<_> = self
                .place_tys
                .iter_indices()
                .chain(other.place_tys.iter_indices())
                .collect();
            let moved_out = Ty::moved_out();
            for local in local_ids {
                let left_ty = self.place_tys.get(local).unwrap_or(&moved_out);
                let right_ty = other.place_tys.get(local).unwrap_or(&moved_out);
                if visitor.visit(left_ty, right_ty).is_break() {
                    return false;
                }
            }
            for region in self.region_graph.nodes() {
                visitor.relation.insert(region.clone(), region);
            }

            // Check that the outlives graphs are equivalent modulo the region mapping.
            self.region_graph
                .equivalent_to(&other.region_graph, &visitor.relation)
        }
    }
}

impl Ty {
    /// Take a loan of this type.
    pub fn take_loan(self, lt: Region, kind: BorrowKind) -> Ty {
        assert!(
            !matches!(
                self.kind(),
                TyKind::Borrowck(BorrowckTy::Loan(..))
                    | TyKind::Borrowck(BorrowckTy::MovedOut)
                    | TyKind::Borrowck(BorrowckTy::MaybeMovedOut(_))
            ),
            "loans must not directly contain loans or moved-out values"
        );
        TyKind::Borrowck(BorrowckTy::Loan(lt, self, kind)).into_ty()
    }

    /// Make a `MaybeMovedOut(Self)`.
    pub fn maybe_moved_out(self) -> Self {
        match self.kind() {
            TyKind::Borrowck(BorrowckTy::MovedOut)
            | TyKind::Borrowck(BorrowckTy::MaybeMovedOut(_)) => self,
            _ => TyKind::Borrowck(BorrowckTy::MaybeMovedOut(self)).into_ty(),
        }
    }

    /// If the type is a loan, return its contents.
    fn skip_loans(&self) -> &Ty {
        let mut ty = self;
        while let TyKind::Borrowck(BorrowckTy::Loan(_, inner, _))
        | TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { current: inner, .. }) = ty.kind()
        {
            ty = inner;
        }
        ty
    }

    /// Remove loans in the value that aren't under an indirection and match the predicate.
    fn without_select_unindirected_loans(mut self, remove: impl Fn(BorrowKind) -> bool) -> Self {
        #[derive(Visitor)]
        struct SkipLoans<F> {
            remove: F,
        }

        impl<F: Fn(BorrowKind) -> bool> VisitAstMut for SkipLoans<F> {
            fn visit_ty(&mut self, ty: &mut Ty) -> ControlFlow<Self::Break> {
                loop {
                    match ty.kind() {
                        TyKind::Borrowck(BorrowckTy::Loan(_, inner, kind))
                            if (self.remove)(*kind) =>
                        {
                            *ty = inner.clone();
                        }
                        // Counts as a shared loan until activated.
                        TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { current, .. })
                            if (self.remove)(BorrowKind::Shared) =>
                        {
                            *ty = current.clone();
                        }
                        _ => break,
                    }
                }
                // While reserved, only the current contents are accessible; don't visit the
                // wrapped type.
                if let TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { current, .. }) =
                    &mut *ty.as_mut()
                {
                    return self.visit(current);
                }
                match ty.skip_overrides().kind() {
                    TyKind::Ref(..)
                    | TyKind::RawPtr(..)
                    | TyKind::Borrowck(BorrowckTy::Reserved(..)) => ControlFlow::Continue(()),
                    TyKind::Adt(tref) if tref.is_box() => ControlFlow::Continue(()),
                    _ => self.visit_inner(ty),
                }
            }
        }

        SkipLoans { remove }.visit(&mut self);
        self
    }

    pub fn without_unindirected_loans(self) -> Self {
        self.without_select_unindirected_loans(|_| true)
    }

    fn without_unindirected_unique_loans(self) -> Self {
        self.without_select_unindirected_loans(|kind| kind.is_mut())
    }

    /// Remove loans through owned fields and mutable references.
    fn without_exclusively_owned_loans(mut self) -> Self {
        #[derive(Visitor)]
        struct SkipLoans;

        impl VisitAstMut for SkipLoans {
            fn visit_ty(&mut self, ty: &mut Ty) -> ControlFlow<Self::Break> {
                use BorrowckTy::*;
                use TyKind::*;
                // SKip loans
                while let Borrowck(Loan(_, inner, _))
                | Borrowck(TwoPhaseLoan { wrapped: inner, .. }) = ty.kind()
                {
                    *ty = inner.clone();
                }
                match &mut *ty.as_mut() {
                    Ref(RefKind::Shared, ..) | RawPtr(..) | FnPtr(..) => ControlFlow::Continue(()),
                    // Only look inside the current type.
                    Ref(RefKind::Mut, _, current, promised) => {
                        let old_current = current.clone();
                        self.visit(current)?;
                        if promised.is_none() && *current != old_current {
                            *promised = Some(old_current);
                        }
                        ControlFlow::Continue(())
                    }
                    kind => self.visit(kind),
                }
            }
        }

        SkipLoans.visit(&mut self);
        self
    }

    /// The same type but with all loans and overrides removed.
    fn without_loans_and_overrides(mut self) -> Self {
        #[derive(Visitor)]
        struct SkipLoansAndOverrides;

        impl VisitAstMut for SkipLoansAndOverrides {
            fn enter_ty(&mut self, ty: &mut Ty) {
                while let TyKind::Borrowck(BorrowckTy::Loan(_, inner, _))
                | TyKind::Borrowck(BorrowckTy::Reserved(_, inner))
                | TyKind::Borrowck(
                    BorrowckTy::AdtOverride(inner, _) | BorrowckTy::SliceOverride(inner, _),
                )
                | TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { current: inner, .. }) =
                    ty.kind()
                {
                    *ty = inner.clone();
                }
            }
        }

        SkipLoansAndOverrides.visit(&mut self);
        self
    }

    /// Return the type with the given lifetimes bottomed-out.
    fn without_lifetimes(mut self, lifetimes: &SeqHashSet<Region>) -> Ty {
        struct EndLifetimesVisitor<'a> {
            lifetimes: &'a SeqHashSet<Region>,
        }

        impl Visitor for EndLifetimesVisitor<'_> {
            type Break = std::convert::Infallible;
        }

        impl EndLifetimesVisitor<'_> {
            fn mentions_dead_region(&self, ty: &Ty) -> bool {
                ty.collect_regions()
                    .iter()
                    .any(|r| self.lifetimes.contains(r))
            }
        }

        impl VisitAstMut for EndLifetimesVisitor<'_> {
            fn visit_ty(&mut self, ty: &mut Ty) -> ControlFlow<Self::Break> {
                // Kill loans that use one of the lifetimes.
                loop {
                    match ty.kind() {
                        TyKind::Borrowck(BorrowckTy::Loan(region, inner, _))
                        | TyKind::Borrowck(BorrowckTy::Reserved(region, inner))
                            if self.lifetimes.contains(region) =>
                        {
                            *ty = inner.clone();
                        }
                        TyKind::Borrowck(BorrowckTy::TwoPhaseLoan {
                            shared_for,
                            wrapped,
                            ..
                        }) if self.lifetimes.contains(shared_for) => {
                            *ty = wrapped.clone();
                        }
                        _ => break,
                    }
                }

                let pre_visit_ty = ty.clone();

                self.visit_inner(ty)?;

                let turn_into_bottom = match ty.kind() {
                    // Kill a borrow that uses a dead lifetime.
                    TyKind::Ref(_, region, ..) => self.lifetimes.contains(region),
                    // Also bottom-out `reserved bottom`, so that `reserved` always wraps a `&mut`.
                    TyKind::Borrowck(BorrowckTy::Reserved(_, inner)) => {
                        matches!(inner.kind(), TyKind::Borrowck(BorrowckTy::Bottom))
                    }
                    // If visiting the base invalidated it, invalidate the whole override.
                    TyKind::Borrowck(
                        BorrowckTy::SliceOverride(base, _) | BorrowckTy::AdtOverride(base, _),
                    ) if matches!(base.kind(), TyKind::Borrowck(BorrowckTy::Bottom)) => true,
                    // We can't partially invalidate a function pointer.
                    TyKind::FnPtr(_) => self.mentions_dead_region(&pre_visit_ty),
                    // Therefore not an ADT either as one of its parameters may be mentioned in a
                    // fn ptr.
                    TyKind::Adt(tref) if !tref.is_box() && !tref.is_tuple() => {
                        self.mentions_dead_region(&pre_visit_ty)
                    }
                    // Kill any other type that mentions the lifetime.
                    _ => self.mentions_dead_region(ty),
                };
                if turn_into_bottom {
                    *ty = Ty::bottom();
                }
                ControlFlow::Continue(())
            }
        }

        EndLifetimesVisitor { lifetimes }.visit_by_val_infallible(&mut self);
        self
    }
}

/// Our borrow-checking algorithm is an inference algorithm; it infers a type for each local at
/// each program point as well as a couple more.
///
/// At the start of borrow-checking we replace each such type with an inference variable (using
/// `DeBruijnVar::Free`), then use the types here during inference. At the end of borrow-checking
/// we put the inferred types back into the function bodies.
#[derive(Default)]
struct InferredTypes {
    /// The type that each variable had before inference.
    original: IndexMap<TypeVarId, Ty>,
    /// The current inferred type.
    inferred: IndexMap<TypeVarId, Ty>,
}

impl InferredTypes {
    /// Reserve an id without a recorded type, e.g. for a temporary variable backed by a local.
    fn fresh_id(&mut self) -> TypeVarId {
        self.original.reserve_slot()
    }

    fn new_variable(&mut self, original: Ty) -> Ty {
        let id = self.fresh_id();
        self.original.insert(id, original.clone());
        self.inferred.insert(id, original);
        TypeDbVar::Free(id).into()
    }

    fn record(&mut self, variable: &Ty, ty: Ty) {
        let TyKind::TypeVar(DeBruijnVar::Free(id)) = variable.kind() else {
            panic!("expected an inference variable");
        };
        self.inferred[*id] = ty;
    }

    fn reset_type(&mut self, id: TypeVarId) {
        self.inferred[id] = self.original[id].clone();
    }

    fn reset_types(&mut self) {
        self.inferred.clone_from(&self.original);
    }
}

impl VarsVisitor for &InferredTypes {
    fn visit_type_var(&mut self, var: TypeDbVar) -> Option<Ty> {
        match var {
            DeBruijnVar::Free(id) => Some(self.inferred[id].clone()),
            DeBruijnVar::Bound(..) => None,
        }
    }
}

struct BodyCtxt<'a> {
    ctx: &'a TransformCtx,
    fmt_ctx: &'a FmtCtx<'a>,
    locals: &'a Locals,
    item_generics: &'a GenericParams,
    bound_body_regions: &'a Cell<usize>,
    /// Regions below this index occur in the original body; regions after are fresh regions
    /// introduced during borrow-checking.
    original_body_region_count: usize,
    /// The types inferred for expressions in the body.
    inferred_types: &'a RefCell<InferredTypes>,
    /// State at this point. We infer these during the inference phase, use them during the trace
    /// recording phase, and recover them from the trace for the last checking phase.
    /// An entry exists only if an incoming edge reached this point.
    /// These states contain no array/slice index overrides.
    join_states: RefCell<SeqHashMap<BlockId, State>>,
    /// Blocks that have several incoming edges and therefore participate in `join_states`.
    is_join_block: IndexVec<BlockId, bool>,
    block_kinds: IndexVec<BlockId, UnwindKind>,
    /// The lifetime relationships declared in the function signature. They must be upheld when
    /// exiting the function.
    signature_outlives: TransitiveGraph<Region>,
    /// The state expected when reaching a `return` statement.
    return_state: State,
    /// The state expected when reaching a panic.
    panic_state: State,
    /// We consider non-deallocated locals in a global initializer to themselves be globals and
    /// live forever.
    is_global_initializer: bool,
}

impl BodyCtxt<'_> {
    /// Execute the whole body several times, skipping blocks that don't need to be retried because
    /// they didn't change.
    fn infer_join_states(&self, blocks: &BodyContents, start_state: State) -> Result<(), Error> {
        let mut fixed_regions: SeqHashSet<Region> = self.signature_outlives.nodes().collect();
        // These are the regions mentioned in locals or the body itself. Keep these regions across
        // program points.
        fixed_regions
            .extend((0..self.original_body_region_count).map(|id| Region::Body(RegionId::new(id))));

        // For each single-predecessor block, record the incoming state.
        let mut incoming: IndexMap<BlockId, State> = IndexMap::new();
        incoming.insert(START_BLOCK_ID, start_state);
        // Record the last state at this join block.
        let mut last: IndexMap<BlockId, StateSnapshot> = IndexMap::new();

        // We arbitrarily bound inference to a quadratic number of block executions.
        for _ in 0..blocks.len() {
            let mut changed = false;
            for (block_id, block) in blocks.iter_enumerated() {
                let state = if self.is_join_block[block_id] {
                    self.join_states.borrow().get(&block_id).cloned()
                } else {
                    incoming.get(block_id).cloned()
                };
                let Some(state) = state else {
                    // `update_block_indices` sorts the blocks in reverse postorder, which guarantees
                    // we'll have reached the block with some state when we encounter it here.
                    panic!("reached a block with no inferred state");
                };
                let snapshot = state.snapshot(&fixed_regions);
                // Compare with the last run.
                if let Some(old) = last.get(block_id)
                    && old.equivalent_to(&snapshot)
                {
                    continue;
                }
                last.insert(block_id, snapshot);
                changed = true;

                // Reset the inferred types in this block.
                block.dyn_visit(|var: &TypeDbVar| {
                    if let DeBruijnVar::Free(id) = var {
                        self.inferred_types.borrow_mut().reset_type(*id);
                    }
                });
                let span = block.terminator.span;
                let outgoing = {
                    let mut runner =
                        BorrowCheckCtxt::new(self, state, BorrowckPhase::Infer, VecCursor::owned());
                    for statement in &block.statements {
                        runner.run_statement(statement)?;
                    }
                    runner.run_terminator(&block.terminator)?
                };
                for (target, mut edge) in outgoing {
                    if self.is_join_block[target] {
                        edge.goto_join(span, target)?
                    } else {
                        edge.prune_graph();
                        incoming.insert(target, edge.state);
                    }
                }
            }

            if !changed {
                break;
            }
        }
        Ok(())
    }

    /// Replace the inferred join types and lifetime contexts with those recorded in the trace.
    ///
    /// This doesn't discard all join state data: we keep reachability and binding initialization
    /// data, which isn't easily recoverable from the trace. The first is used for checking the
    /// unreachability of `UndefinedBehavior` statements, and the second for checking binding
    /// mutability. Neither of these is part of the formalism, so keeping that around does not
    /// affect the claim that the trace is complete for the purposes of type-checking with the
    /// formalism.
    fn recover_join_states(&self, blocks: &BodyContents) {
        for (&block_id, state) in self.join_states.borrow_mut().iter_mut() {
            assert!(state.updateable_types.is_empty());
            state.place_tys.clear();
            state.live_lifetimes = self.signature_outlives.nodes().collect();
            state.region_graph = self.signature_outlives.clone();
            // Each join block starts with a series of `CheckType`/`CheckOutlives` statements that
            // record the state at block entry.
            for statement in &blocks[block_id].statements {
                match &statement.kind {
                    StatementKind::Borrowck(BorrowckStatement::CheckType(constraint))
                        if let Some(local) = constraint.place.as_local()
                            && constraint.variance == Variance::Invariant
                            && !constraint.modulo_loans_and_bottoms =>
                    {
                        state.place_tys.insert(local, constraint.ty.clone());
                    }
                    StatementKind::Borrowck(BorrowckStatement::CheckOutlives(OutlivesPred(
                        longer,
                        shorter,
                    ))) => {
                        state.region_graph.add_edge(longer.clone(), shorter.clone());
                    }
                    StatementKind::Nop => {}
                    _ => break,
                }
            }
            // We pick the smallest set of live lifetimes namely the ones mentioned in the types;
            // this does just like `prune_state()`.
            for region in state.place_tys.collect_regions() {
                if region.is_body() {
                    state.live_lifetimes.insert(region.clone());
                    state.region_graph.add_edge(Region::Static, region);
                } else {
                    state.region_graph.add_node(region);
                }
            }
        }
    }

    /// Execute every block once using the candidate join states. `RecordTrace` records the trace,
    /// while `Check` replays it without inferring any new facts.
    fn run_with_join_states(
        &self,
        blocks: &mut BodyContents,
        start_state: State,
        phase: BorrowckPhase,
        constrainable_lifetimes: Option<&SeqHashSet<Region>>,
    ) -> Result<Vec<OutlivesPred>, Error> {
        let mut new_outlives = SeqHashSet::new();
        // For each single-predecessor block, record the incoming state and statements needed to
        // reach that state.
        let mut incoming: IndexMap<BlockId, (State, Vec<Statement>)> = IndexMap::new();
        incoming.insert(START_BLOCK_ID, (start_state, Vec::new()));
        for (block_id, block) in blocks.iter_mut_enumerated() {
            let incoming_state = if self.is_join_block[block_id] {
                self.join_states
                    .borrow()
                    .get(&block_id)
                    .cloned()
                    .map(|state| (state, Vec::new()))
            } else {
                incoming.remove(block_id)
            };
            let Some((state, incoming_statements)) = incoming_state else {
                // `update_block_indices` sorts the blocks in reverse postorder, which guarantees
                // we'll have reached the block with some state when we encounter it here.
                return Err(Error::borrow_check(
                    "reached a block with no inferred state",
                ));
            };
            let span = block.terminator.span;
            let mut cursor = VecCursor::new(&mut block.statements);
            cursor.extend(incoming_statements);
            let mut block_runner = BorrowCheckCtxt::new(self, state, phase, cursor);
            block_runner
                .run_block(&block.terminator)
                .and_then(|outgoing| {
                    // FIXME: find a cleaner place to do this check
                    new_outlives.extend(self.check_signature_compatibility(
                        &block_runner.state.region_graph,
                        constrainable_lifetimes,
                    )?);
                    for (target, mut edge_runner) in outgoing {
                        let status = if self.is_join_block[target] {
                            // `split_merge_edges` ensures that the current block is a goto, which
                            // allows adding the transition statements to the current block.
                            assert!(block.terminator.kind.is_goto());
                            edge_runner.goto_join(span, target)
                        } else {
                            edge_runner.prune_graph();
                            Ok(())
                        };
                        let status = status.and_then(|()| {
                            self.check_signature_compatibility(
                                &edge_runner.state.region_graph,
                                constrainable_lifetimes,
                            )
                        });
                        if self.is_join_block[target] {
                            block_runner
                                .statements
                                .extend(edge_runner.statements.take());
                        } else {
                            // Record the target state and the statements needed to get there.
                            incoming
                                .insert(target, (edge_runner.state, edge_runner.statements.take()));
                        }
                        new_outlives.extend(status?);
                    }
                    Ok(())
                })
                .inspect_err(|err| block_runner.push_statement(err.to_statement(span)))?;
        }
        Ok(new_outlives.into_iter().collect())
    }

    /// Check that we don't require the lifetimes mentioned in the signature to be more constrained
    /// than they are in the signature.
    ///
    /// The exception is the `constrainable_lifetimes` set: these may be more constrained than
    /// declared, and we return these constraints as `OutlivesPred`. This is used for closures,
    /// for which rustc does not give us the full lifetime information.
    fn check_signature_compatibility(
        &self,
        graph: &TransitiveGraph<Region>,
        constrainable_lifetimes: Option<&SeqHashSet<Region>>,
    ) -> Result<Vec<OutlivesPred>, Error> {
        let regions = graph
            .nodes()
            .filter(|region| !region.is_body())
            .collect_vec();
        let mut new_constraints = Vec::new();
        for longer in &regions {
            // 'static, and any lifetime declared to outlive it, outlives every lifetime.
            if *longer == Region::Static
                || self.signature_outlives.has_edge(longer, &Region::Static)
            {
                continue;
            }
            for shorter in &regions {
                if longer != shorter
                    && !self.signature_outlives.has_edge(longer, shorter)
                    && graph.has_edge(longer, shorter)
                {
                    let pred = OutlivesPred(longer.clone(), shorter.clone());
                    if constrainable_lifetimes.is_some_and(|regions| {
                        regions.contains(longer) && regions.contains(shorter)
                    }) {
                        new_constraints.push(pred);
                    } else {
                        return Err(Error::borrow_check(format!(
                            "undeclared outlives relation {}",
                            pred.with_ctx(self.fmt_ctx),
                        )));
                    }
                }
            }
        }
        Ok(new_constraints)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BorrowckPhase {
    /// Compute join states without recording statements.
    Infer,
    /// Execute the body once using the inferred join states, and record transitions as statements
    /// to form a trace.
    RecordTrace,
    /// Execute the body once using the reconstructed join states, and check that the trace
    /// statements suffice to justify each state transition.
    Check,
}

/// Data to perform borrow-checking at a given program point.
struct BorrowCheckCtxt<'a, 'b, 'c> {
    body: &'b BodyCtxt<'a>,
    /// Current borrow-checking state.
    state: State,
    /// Lifetimes that must stay live for the duration of the current operation.
    frozen_lifetimes: SeqHashSet<Region>,
    /// Temporarily disable ending any lifetimes; used to try a fast path in joins.
    allow_lifetime_end: bool,
    /// Lifetimes currently being ended. They have already been removed from the live set, and
    /// must not be re-added while we're adjusting types.
    dying_lifetimes: HashSet<Region>,
    /// Locals whose new types must be recorded after the current statement has executed, together
    /// with the fresh type used to check the type annotations, if any.
    updated_locals: SeqHashMap<LocalId, Option<Ty>>,
    /// This cursor keeps the yet-unprocessed statements of the current block (if any), and allows
    /// interspersing new statements during trace recording.
    statements: VecCursor<'c, Statement>,
    phase: BorrowckPhase,
}

impl<'krate> TypecheckCtx<'krate> for BorrowCheckCtxt<'krate, '_, '_> {
    fn krate(&self) -> &'krate TranslatedCrate {
        &self.body.ctx.translated
    }

    fn ambient_generics(&self) -> &GenericParams {
        self.body.item_generics
    }

    fn read_inference_var(&self, id: TypeVarId) -> Ty {
        if let Some(local) = self.state.updateable_types.get(&id) {
            self.state.place_tys[*local].clone()
        } else {
            self.body
                .inferred_types
                .borrow()
                .inferred
                .get(id)
                .expect("temporary inference variable used outside its scope")
                .clone()
        }
    }

    fn make_type_updateable<R: TyVisitable>(
        &mut self,
        ty: Ty,
        f: impl FnOnce(&mut Self, Ty) -> Result<R, Error>,
    ) -> Result<R, Error> {
        let var_id = self.body.inferred_types.borrow_mut().fresh_id();

        // Add a temporary local with this type.
        let local = self.state.initialized_locals.push(true);
        let ty = self.make_inspectable(ty);
        self.state.place_tys.insert(local, ty);
        self.state.updateable_types.insert(var_id, local);

        let result =
            f(self, TypeDbVar::Free(var_id).into()).map(|value| self.make_inspectable(value));

        assert_eq!(self.state.updateable_types.pop(), Some((var_id, local)));
        self.state.deallocate(local);
        self.updated_locals.shift_remove(&local);
        assert_eq!(self.state.initialized_locals.len(), local.index() + 1);
        self.state.initialized_locals.pop();
        result
    }

    fn fresh_region(&mut self, span: Span) -> Region {
        assert!(
            self.phase != BorrowckPhase::Check,
            "cannot create a fresh region while checking the borrow-checking trace"
        );
        let r = Region::Body(RegionId::from_usize(self.body.bound_body_regions.get()));
        self.body.bound_body_regions.update(|x| x + 1);
        self.state.region_graph.add_edge(Region::Static, r.clone());
        self.state.live_lifetimes.insert(r.clone());
        self.record(span, BorrowckStatement::LifetimeStart(r.clone()));
        r
    }

    fn start_lifetime(&mut self, span: Span, lifetime: &Region) -> Result<(), Error> {
        if self.is_live(lifetime) {
            return Ok(());
        }
        if self.phase == BorrowckPhase::Check {
            return Err(Error::borrow_check(format!(
                "lifetime {} should be live",
                lifetime.with_ctx(self.body.fmt_ctx),
            )));
        }
        self.state.region_graph.add_node(lifetime.clone());
        if self.state.live_lifetimes.insert(lifetime.clone())
            && self.phase == BorrowckPhase::RecordTrace
        {
            self.record(span, BorrowckStatement::LifetimeStart(lifetime.clone()));
            // Inference retains constraints on unused regions. LifetimeStart resets the
            // trace's region, so explicitly restore the inferred constraints that are live now.
            let graph = self.state.live_region_graph();
            for (longer, shorter) in graph.edges_skeleton() {
                if longer != Region::Static && (&longer == lifetime || &shorter == lifetime) {
                    self.record(
                        span,
                        BorrowckStatement::SetOutlives(OutlivesPred(longer, shorter)),
                    );
                }
            }
        }
        Ok(())
    }

    fn end_lifetime(&mut self, span: Span, lifetime: &Region) -> Result<(), Error> {
        if lifetime.is_lub() {
            return Err(Error::borrow_check(format!(
                "cannot end lifetime {}",
                lifetime.with_ctx(self.body.fmt_ctx)
            )));
        }
        if !self.is_live(lifetime) {
            return Ok(());
        }
        if self.phase == BorrowckPhase::Check {
            return Err(Error::borrow_check(format!(
                "lifetime {} should be dead",
                lifetime.with_ctx(self.body.fmt_ctx),
            )));
        }
        if !self.allow_lifetime_end {
            return Err(Error::borrow_check("lifetime ending is disabled"));
        }

        let lifetimes_to_end: SeqHashSet<Region> = self
            .state
            .region_graph
            .reachables(lifetime, self.state.live_lifetimes.iter().cloned())
            .into_iter()
            .sorted()
            .collect();
        self.state
            .live_lifetimes
            .retain(|lt| !lifetimes_to_end.contains(lt));
        self.dying_lifetimes
            .extend(lifetimes_to_end.iter().cloned());

        for lifetime in &lifetimes_to_end {
            match lifetime {
                Region::Var(_) => {
                    return Err(Error::borrow_check(format!(
                        "cannot end lifetime {} which comes from the function signature",
                        lifetime.with_ctx(self.body.fmt_ctx)
                    )));
                }
                Region::Static => return Err(Error::borrow_check("cannot end lifetime 'static")),
                _ if self.frozen_lifetimes.contains(lifetime) => {
                    return Err(Error::borrow_check(format!(
                        "cannot end lifetime {} required by the current operation",
                        lifetime.with_ctx(self.body.fmt_ctx)
                    )));
                }
                _ => {}
            }
        }
        for lifetime in &lifetimes_to_end {
            self.record(span, BorrowckStatement::LifetimeEnd(lifetime.clone()));
        }
        for local in self.state.place_tys.iter_indices().collect_vec() {
            let ty = self.type_of_local(local);
            let place = Place::new(local, ty.clone().without_unindirected_loans());
            let new_ty = ty.clone().without_lifetimes(&lifetimes_to_end);
            if new_ty != ty {
                self.set_place_subtype(span, &place, new_ty)?;
            }
        }
        for lifetime in lifetimes_to_end {
            self.dying_lifetimes.remove(&lifetime);
        }
        Ok(())
    }

    fn with_live_lifetimes<R>(
        &mut self,
        span: Span,
        regions: &SeqHashSet<Region>,
        f: impl FnOnce(&mut Self) -> Result<R, Error>,
    ) -> Result<R, Error> {
        for region in regions {
            self.start_lifetime(span, region)?;
        }
        let old_len = self.frozen_lifetimes.len();
        self.frozen_lifetimes.extend(regions.iter().cloned());
        let result = f(self);
        self.frozen_lifetimes.truncate(old_len);
        result
    }

    fn require_outlives(
        &mut self,
        span: Span,
        longer: &Region,
        shorter: &Region,
    ) -> Result<(), Error> {
        if longer.is_erased() || shorter.is_erased() {
            return Err(Error::borrow_check(
                "can't relate erased lifetimes to other lifetimes",
            ));
        }
        if shorter.is_lub() {
            return Err(Error::malformed(
                "a LUB lifetime cannot appear on the right-hand side of an outlives predicate",
            ));
        }
        if self.phase == BorrowckPhase::Check {
            if !self.is_live(shorter)
                || (self.is_live(longer) && self.does_outlive(longer, shorter))
            {
                return Ok(());
            }
            return Err(Error::borrow_check(format!(
                "outlives relation {} is required to hold but doesn't",
                OutlivesPred(longer.clone(), shorter.clone()).with_ctx(self.body.fmt_ctx),
            )));
        }
        if self.dying_lifetimes.contains(shorter) {
            // Everything is longer than a dead region.
        } else if self.dying_lifetimes.contains(longer) {
            // Only dead regions are shorter than a dead region.
            self.end_lifetime(span, shorter)?;
        } else {
            self.start_lifetime(span, shorter)?;
            self.start_lifetime(span, longer)?;
            let added = self
                .state
                .region_graph
                .add_edge(longer.clone(), shorter.clone());
            if added && !longer.is_static() {
                self.record(
                    span,
                    BorrowckStatement::SetOutlives(OutlivesPred(longer.clone(), shorter.clone())),
                );
            }
        }
        Ok(())
    }

    fn type_of_local(&self, local_id: LocalId) -> Ty {
        self.state.type_of_local(local_id)
    }

    fn take_borrow(
        &mut self,
        span: Span,
        place: &Place,
        lifetime: Region,
        borrow_kind: BorrowKind,
        promised: Option<&Ty>,
        shared_for: Option<&Region>,
    ) -> Result<Ty, Error> {
        let borrow_kind = match borrow_kind {
            // The only difference between `&uniq` and `&mut` is that `&uniq` does not need the
            // borrowed local to be declared mutable. That's checked in `prepare_place_for_access`,
            // otherwise behaves like `&mut`.
            BorrowKind::UniqueImmutable => BorrowKind::Mut,
            // Model shallow shared borrows as deep shared ones, which is sound but lacks precision.
            BorrowKind::Shallow => BorrowKind::Shared,
            borrow_kind => borrow_kind,
        };
        self.start_lifetime(span, &lifetime)?;
        let ref_kind = RefKind::from(borrow_kind);
        if let Some(global) = place.global_base() {
            // Thread-local statics can't be borrowed for `'static` so we'd have to track a loan
            // for them but we only track loans of locals. For now we simply reject.
            if let Ok(decl) = self.get_item(global.id)
                && matches!(
                    decl.global_kind,
                    GlobalKind::Static {
                        is_thread_local: true,
                        ..
                    }
                )
            {
                return Err(Error::unsupported("borrow of a thread-local static"));
            }
            if ref_kind.is_mut() {
                return Err(Error::unsupported("mutable borrow of a global"));
            }
            let ty = self.recorded_type_of_place(place);
            return Ok(TyKind::Ref(ref_kind, lifetime, ty, None).into_ty());
        }
        if ref_kind.is_shared()
            && let Some(bounds) = self.derefs_inside_shared_borrow(span, place)?
        {
            // Rv-SharedBorrow-Borrow / Rv-SharedBorrow-Loan.
            for source in &bounds {
                self.require_outlives(span, source, &lifetime)?;
            }
            let borrowed_ty = self.recorded_type_of_place(place);
            Ok(TyKind::Ref(ref_kind, lifetime, borrowed_ty, None).into_ty())
        } else {
            // Rv-MutableBorrow / Rv-SharedBorrow-Fresh.
            let borrowed_ty = self.type_of_place(span, place)?;
            let promised_ty = if ref_kind.is_mut() {
                self.make_inspectable(promised.expect("mutable borrow without a promise").clone())
            } else {
                borrowed_ty.clone()
            };
            let (loan, borrow) = if matches!(borrow_kind, BorrowKind::TwoPhaseMut) {
                let shared_for = shared_for.expect("two-phase borrow without a shared lifetime");
                self.start_lifetime(span, shared_for)?;
                self.require_outlives(span, &lifetime, shared_for)?;
                let loan = TyKind::Borrowck(BorrowckTy::TwoPhaseLoan {
                    shared_for: shared_for.clone(),
                    current: borrowed_ty,
                    promised: promised_ty.clone(),
                    wrapped: promised_ty
                        .clone()
                        .take_loan(lifetime.clone(), BorrowKind::Mut),
                })
                .into_ty();
                let borrow = TyKind::Ref(ref_kind, lifetime, promised_ty, None).into_ty();
                let borrow =
                    TyKind::Borrowck(BorrowckTy::Reserved(shared_for.clone(), borrow)).into_ty();
                (loan, borrow)
            } else {
                let loan = promised_ty.clone().take_loan(lifetime.clone(), borrow_kind);
                // Shared references can ignore shared loans inside them.
                let borrowed_ty = if ref_kind.is_shared() {
                    borrowed_ty.without_unindirected_loans()
                } else {
                    borrowed_ty
                };
                let promised_ty =
                    (ref_kind.is_mut() && promised_ty != borrowed_ty).then_some(promised_ty);
                let borrow = TyKind::Ref(ref_kind, lifetime, borrowed_ty, promised_ty).into_ty();
                (loan, borrow)
            };
            self.make_type_updateable(borrow, |this, borrow| {
                this.set_place_type(span, place, loan)?;
                Ok(borrow)
            })
        }
    }

    fn does_outlive(&self, longer: &Region, shorter: &Region) -> bool {
        longer == shorter
            || matches!(longer, Region::Static)
            || (self.is_live(longer)
                && self.is_live(shorter)
                && self.state.region_graph.has_edge(longer, shorter))
    }

    fn raise_incompatible_types(&mut self, subtype: &Ty, supertype: &Ty) -> Result<!, Error> {
        Err(Error::borrow_check(format!(
            "{} is not a subtype of {}",
            subtype.with_ctx(self.body.fmt_ctx),
            supertype.with_ctx(self.body.fmt_ctx),
        )))
    }
}

impl<'a, 'b, 'c> BorrowCheckCtxt<'a, 'b, 'c> {
    fn new(
        body: &'b BodyCtxt<'a>,
        state: State,
        phase: BorrowckPhase,
        statements: VecCursor<'c, Statement>,
    ) -> Self {
        Self {
            body,
            state,
            frozen_lifetimes: SeqHashSet::new(),
            allow_lifetime_end: true,
            dying_lifetimes: HashSet::new(),
            updated_locals: SeqHashMap::new(),
            statements,
            phase,
        }
    }

    fn is_live(&self, region: &Region) -> bool {
        self.state.is_live(region)
    }

    fn record(&mut self, span: Span, kind: BorrowckStatement) {
        self.push_statement(Statement::new(span, StatementKind::Borrowck(kind)));
    }

    fn push_statement(&mut self, statement: Statement) {
        if self.phase == BorrowckPhase::RecordTrace {
            self.statements.push(statement);
        }
    }

    fn prune_state(&mut self) {
        self.state.prune();
    }

    fn prune_graph(&mut self) {
        self.state.prune_graph(self.body.original_body_region_count);
    }

    /// Read the type recorded for this place expression at this point in the program. Differs from
    /// `type_of_place`, which returns the current type of the place. This can differ if e.g. we've
    /// evaluated an `Operand::Move` so the current place type is bottom while the recorded type is
    /// still the contained value.
    fn recorded_type_of_place(&self, place: &Place) -> Ty {
        self.make_inspectable(place.ty().clone())
    }

    /// Iterate over the subplaces inside-out, along with their current type.
    fn type_of_subplaces<'p>(
        &'p mut self,
        span: Span,
        place: &'p Place,
    ) -> impl Iterator<Item = Result<(&'p Place, Ty), Error>> + 'p {
        let mut inner_ty: Option<Ty> = None;
        place
            .subplaces()
            .collect_vec()
            .into_iter()
            .rev()
            .map(move |place| {
                let ty = match &place.kind {
                    PlaceKind::Local(local_id) => self.type_of_local(*local_id),
                    PlaceKind::Projection(_, projection) => {
                        self.project_type(span, inner_ty.as_ref().unwrap(), projection)?
                    }
                    PlaceKind::Global(_) => self.recorded_type_of_place(place),
                };
                inner_ty = Some(ty.clone());
                Ok((place, ty))
            })
    }

    /// Find the innermost enclosing shared loan or borrow to reborrow from (if any), and also list
    /// the lifetimes of all the derefs (shared or mutable) leading up to it. All of these must
    /// outlive the new borrow.
    fn derefs_inside_shared_borrow(
        &mut self,
        span: Span,
        place: &Place,
    ) -> Result<Option<Vec<Region>>, Error> {
        let mut inner_ty: Option<Ty> = None;
        let mut bounds: Option<Vec<Region>> = None;
        let mut inside_shared_deref = false;
        // Pick the last deref/loan, which corresponds to the innermost type.
        for place_and_ty in self.type_of_subplaces(span, place) {
            let (place, ty) = place_and_ty?;
            if matches!(place.as_projection(), Some((_, ProjectionElem::Deref)))
                && let Some(inner_ty) = &inner_ty
                && let TyKind::Ref(kind, region, ..) = inner_ty.skip_loans().kind()
            {
                if kind.is_shared() {
                    // Rv-SharedBorrow-Borrow can start at the innermost shared reference.
                    bounds = Some(vec![region.clone()]);
                    inside_shared_deref = true;
                } else if let Some(bounds) = &mut bounds {
                    // PlaceProj-Deref-MutableBorrow under capability `deref β`.
                    bounds.push(region.clone());
                }
            }
            match ty.kind() {
                // Rv-SharedBorrow-Loan; moreover a loan behind a shared reference cannot restart
                // the bounds.
                TyKind::Borrowck(BorrowckTy::Loan(region, _, BorrowKind::Shared))
                    if !inside_shared_deref =>
                {
                    bounds = Some(vec![region.clone()]);
                }
                // Rv-SharedBorrow-Loan, treating the reservation as a shared loan, or
                // PlaceProj-Enter-ReservedLoan when already reborrowing with capability `deref β`.
                TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { shared_for, .. }) => {
                    bounds.get_or_insert_default().push(shared_for.clone());
                }
                _ => {}
            }
            inner_ty = Some(ty);
        }
        Ok(bounds)
    }

    /// Return a type for this local that's compatible with all the type annotations on the local,
    /// and has fresh lifetimes.
    fn candidate_local_type(&mut self, span: Span, local: LocalId) -> Result<Option<Ty>, Error> {
        if self.phase == BorrowckPhase::Check {
            // In checking phase, the chosen annotation type is already recorded in a type constraint
            // instruction and will be checked.
            return Ok(None);
        }
        let Some(decl) = self.body.locals.locals.get(local) else {
            // Anonymous locals have no annotations.
            return Ok(None);
        };
        if decl.borrowck_constraints.is_empty() {
            return Ok(None);
        }
        // Refresh the type of the local, keeping existing region identities.
        let local_ty = {
            let mut local_ty = decl.ty.clone();
            let mut regions = SeqHashMap::new();
            local_ty.dyn_visit_mut(|region: &mut Region| {
                if region.is_body() {
                    *region = regions
                        .entry(region.clone())
                        .or_insert_with(|| self.fresh_region(span))
                        .clone();
                }
            });
            self.check_wf(span, &local_ty)?;
            local_ty
        };
        // Enforce the type annotations.
        for constraint in &decl.borrowck_constraints {
            if constraint.place.local_id() != Some(local) {
                return Err(Error::malformed("annotation on a different local"));
            }
            let mut place_ty = local_ty.clone();
            for projection in constraint
                .place
                .projections()
                .collect_vec()
                .into_iter()
                .rev()
            {
                self.check_wf(span, projection)?;
                place_ty = self.project_type(span, &place_ty, projection)?;
            }
            self.check_type_constraint(span, &place_ty, constraint)?;
        }
        Ok(Some(local_ty))
    }

    fn check_type_constraint(
        &mut self,
        span: Span,
        place_ty: &Ty,
        constraint: &PlaceTypeConstraint,
    ) -> Result<(), Error> {
        let PlaceTypeConstraint { ty, variance, .. } = constraint;
        if let Variance::Unknown = variance {
            return Err(Error::malformed("type constraint with unknown variance"));
        }
        self.check_wf(span, ty)?;
        if constraint.modulo_loans_and_bottoms {
            self.subtypecheck(span)
                .relate_modulo_loans_and_bottoms(*variance, place_ty, ty)
        } else {
            self.subtypecheck(span).relate_tys(*variance, place_ty, ty)
        }
    }

    /// Record the new type for this place, as justified by some in-progress operation. We record
    /// in the trace a `CheckType` for the new type, as well as an annotation check if the place
    /// has a type annotation.
    fn set_place_type(&mut self, span: Span, place: &Place, new_ty: Ty) -> Result<Ty, Error> {
        fn set_projected_ty<'k>(
            ctx: &mut impl TypecheckCtx<'k>,
            span: Span,
            ty: &mut Ty,
            projs: &[&ProjectionElem],
            new_ty: Ty,
        ) -> Result<Ty, Error> {
            use ProjectionElem::*;
            match projs {
                // Resolve the type at the end, in case projection triggers reorganizations.
                [] => Ok(mem::replace(ty, ctx.make_inspectable(new_ty))),
                _ if let TyKind::Borrowck(BorrowckTy::Loan(_, inner, kind)) = &mut *ty.as_mut() => {
                    if kind.is_unique() {
                        Err(ProjectError::ProjectMutLoan.into())
                    } else {
                        set_projected_ty(ctx, span, inner, projs, new_ty)
                    }
                }
                _ if let TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { current, .. }) =
                    &mut *ty.as_mut() =>
                {
                    set_projected_ty(ctx, span, current, projs, new_ty)
                }
                [projs @ .., proj] => {
                    let projected_ty = ctx.project_type(span, ty, proj)?;

                    // Introduce an override when one may be needed.
                    if let TyKind::Adt(tref) = ty.kind() {
                        let variant = match proj {
                            Deref if tref.is_box() => Some(None),
                            Field(variant, _) => Some(*variant),
                            _ => None,
                        };
                        if let Some(variant) = variant {
                            *ty = TyKind::Borrowck(BorrowckTy::AdtOverride(
                                ty.clone(),
                                AdtOverride {
                                    variant,
                                    field_types: IndexMap::new(),
                                },
                            ))
                            .into_ty();
                        }
                    }
                    if let Index { symbolic_index, .. } = proj {
                        if matches!(ty.kind(), TyKind::Borrowck(BorrowckTy::SliceOverride(..))) {
                            return Err(ProjectError::UnknownIndexOverride.into());
                        }
                        *ty = TyKind::Borrowck(BorrowckTy::SliceOverride(
                            ty.clone(),
                            SliceOverride {
                                index: symbolic_index.unwrap(),
                                value: projected_ty.clone(),
                            },
                        ))
                        .into_ty();
                    }

                    let kind: &mut TyKind = &mut ty.as_mut();
                    let sub_ty = match proj {
                        Deref => {
                            if let TyKind::Borrowck(BorrowckTy::AdtOverride(base, adt_override)) =
                                kind
                                && base.is_box()
                            {
                                adt_override
                                    .field_types
                                    .get_or_insert_with(FieldId::ZERO, || projected_ty)
                            } else {
                                if let TyKind::Ref(RefKind::Mut, _, current, promised @ None) = kind
                                {
                                    *promised = Some(current.clone());
                                }
                                kind.builtin_deref_mut()
                                    .ok_or(ProjectError::InvalidProjection)?
                            }
                        }
                        Field(_, field_id) => {
                            let TyKind::Borrowck(BorrowckTy::AdtOverride(_, adt_override)) = kind
                            else {
                                return Err(ProjectError::InvalidProjection.into());
                            };
                            adt_override
                                .field_types
                                .get_or_insert_with(*field_id, || projected_ty)
                        }
                        PtrMetadata | Offset { .. } => {
                            return Err(ProjectError::CannotMutate.into());
                        }
                        Index { .. } => match kind {
                            TyKind::Borrowck(BorrowckTy::SliceOverride(_, override_)) => {
                                &mut override_.value
                            }
                            _ => return Err(ProjectError::InvalidProjection.into()),
                        },
                        Subslice { .. } => match kind {
                            TyKind::Slice(_, _) => {
                                let mut slice_ty = kind.clone().into_ty();
                                let result =
                                    set_projected_ty(ctx, span, &mut slice_ty, projs, new_ty)?;
                                *kind = slice_ty.kind().clone();
                                return Ok(result);
                            }
                            TyKind::Array(inner, _, sized) => {
                                let mut slice_ty =
                                    TyKind::Slice(inner.clone(), sized.clone()).into_ty();
                                let result =
                                    set_projected_ty(ctx, span, &mut slice_ty, projs, new_ty)?;

                                let mut loans = Vec::new();
                                while let TyKind::Borrowck(BorrowckTy::Loan(region, inner, kind)) =
                                    slice_ty.kind()
                                {
                                    loans.push((region.clone(), *kind));
                                    slice_ty = inner.clone();
                                }
                                let mut override_ = match slice_ty.kind() {
                                    TyKind::Slice(inner, _) => inner.clone(),
                                    TyKind::Borrowck(BorrowckTy::SliceOverride(_, override_)) => {
                                        override_.value.clone()
                                    }
                                    TyKind::Borrowck(BorrowckTy::Bottom) => Ty::bottom(),
                                    _ => return Err(ProjectError::InvalidProjection.into()),
                                };
                                for (region, kind) in loans.into_iter().rev() {
                                    override_ = override_.take_loan(region, kind);
                                }
                                *kind = TyKind::Borrowck(BorrowckTy::SliceOverride(
                                    kind.clone().into_ty(),
                                    SliceOverride {
                                        index: SymbolicVal::fresh(),
                                        value: override_,
                                    },
                                ));
                                return Ok(result);
                            }
                            TyKind::Borrowck(BorrowckTy::SliceOverride(..)) => {
                                return Err(ProjectError::UnknownIndexOverride.into());
                            }
                            _ => return Err(ProjectError::InvalidProjection.into()),
                        },
                    };
                    set_projected_ty(ctx, span, sub_ty, projs, new_ty)
                }
            }
        }
        let mut place = place;
        let mut projs = Vec::new();
        let local_id = loop {
            match &place.kind {
                PlaceKind::Local(local_id) => break *local_id,
                PlaceKind::Projection(subplace, pj) => {
                    projs.push(pj);
                    place = subplace;
                }
                PlaceKind::Global(_) => {
                    return Err(Error::unsupported("global place override"));
                }
            }
        };
        let mut local_ty = self.type_of_local(local_id);
        let old_ty = set_projected_ty(self, span, &mut local_ty, &projs, new_ty.clone())?;
        let annotated_ty = self.candidate_local_type(span, local_id)?;
        if let Some(annot_ty) = &annotated_ty {
            // If the local has type annotations, check that the new type respects them.
            local_ty = self.make_type_updateable(local_ty, |this, local_ty| {
                this.subtypecheck(span).relate_modulo_loans_and_bottoms(
                    Variance::Covariant,
                    &local_ty,
                    annot_ty,
                )?;
                Ok(local_ty)
            })?
        };
        self.state.place_tys.insert(local_id, local_ty);
        if old_ty != self.make_inspectable(new_ty) || annotated_ty.is_some() {
            self.updated_locals.insert(local_id, annotated_ty);
        }
        Ok(old_ty)
    }

    /// Change the type of the place via subtyping. Returns the input type, possibly updated.
    fn set_place_subtype(&mut self, span: Span, place: &Place, new_ty: Ty) -> Result<Ty, Error> {
        self.make_type_updateable(new_ty, |this, new_ty| {
            this.check_wf(span, &new_ty)?;
            loop {
                let current_ty = this.type_of_place(span, place)?;
                let target_ty = this.make_inspectable(new_ty.clone());
                if current_ty == target_ty {
                    return Ok(new_ty);
                }
                this.ensure_subtype(span, &current_ty, &new_ty)?;
                // Subtyping may cause reorganizations that affect either side. We iterate until
                // convergence so that the trace we emit holds after those reorganizations.
                if this.type_of_place(span, place)? == current_ty
                    && this.make_inspectable(new_ty.clone()) == target_ty
                {
                    break;
                }
            }
            let local = place.local_id().unwrap();
            let local_place = Place::new(
                local,
                this.type_of_local(local).without_unindirected_loans(),
            );
            let old_ty = this.set_place_type(span, place, new_ty.clone())?;
            let new_ty = this.make_inspectable(new_ty);
            if local.index() < this.body.locals.locals.len()
                && (old_ty != new_ty || matches!(this.updated_locals.get(&local), Some(Some(_))))
            {
                this.record(
                    span,
                    BorrowckStatement::SetPlaceSubtype(local_place, this.type_of_local(local)),
                );
                if let Some(opt_annotated_ty) = this.updated_locals.shift_remove(&local) {
                    let place = Place::new(
                        local,
                        this.type_of_local(local).without_unindirected_loans(),
                    );
                    this.record_optional_type_annotation(span, place, opt_annotated_ty);
                }
            }
            Ok(new_ty)
        })
    }

    /// Transform this state into the target state, recording the changes needed as statements.
    fn transition_to(&mut self, span: Span, target: &State) -> Result<(), Error> {
        if self.state.reachable && !target.reachable {
            return Err(Error::borrow_check(
                "reachable code transitions to an unreachable state",
            ));
        }
        // While we transition to the target state, we must not end a lifetime that needs to be
        // live at the end.
        self.with_live_lifetimes(span, &target.live_lifetimes, |this| {
            let local_ids: SeqHashSet<LocalId> = this
                .state
                .place_tys
                .iter_indices()
                .chain(target.place_tys.iter_indices())
                .collect();

            // Update the type of locals.
            for &local in &local_ids {
                let place = this.body.locals.place_for_var(local);
                let target_ty = target.type_of_local(local);
                this.set_place_subtype(span, &place, target_ty)?;
            }

            // Add the missing outlives relations.
            for (longer, shorter) in target.live_region_graph().edges_skeleton() {
                if !this.state.region_graph.has_edge(&longer, &shorter) {
                    this.require_outlives(span, &longer, &shorter)?;
                }
            }

            this.prune_state();
            Ok(())
        })
    }

    /// Make the projection legal by ending any mutable loans and incompatible overrides along it.
    fn ensure_can_project(&mut self, span: Span, place: &Place) -> Result<(), Error> {
        if let Some((subplace, projection)) = place.as_projection() {
            self.ensure_can_project(span, subplace)?;

            let mut ty = self.type_of_place(span, subplace)?;
            loop {
                match ty.kind() {
                    TyKind::Borrowck(BorrowckTy::Loan(region, inner, kind)) => {
                        if kind.is_unique() {
                            self.end_lifetime(span, region)?;
                        }
                        ty = inner.clone();
                    }
                    TyKind::Borrowck(BorrowckTy::Reserved(region, inner)) => {
                        self.end_lifetime(span, region)?;
                        ty = inner.clone();
                    }
                    TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { current, .. }) => {
                        ty = current.clone()
                    }
                    _ => break,
                }
            }

            match projection {
                ProjectionElem::Field(..)
                    if let Some(type_ref) = ty.as_adt()
                        && let Some(type_decl) = self.krate().type_decls.get(type_ref.id)
                        && type_decl.kind.is_union() =>
                {
                    return Err(Error::unsupported("union field access"));
                }
                ProjectionElem::Field(Some(variant), _) => {
                    let Some(tref) = ty.as_adt() else {
                        return Err(Error::malformed(
                            "enum field access but the type is not an ADT",
                        ));
                    };
                    // Check that the right variant is active.
                    if let Some(active) = ty.adt_override().and_then(|o| o.variant) {
                        if active != *variant {
                            return Err(Error::borrow_check(
                                "to access an enum field, the right variant must be active",
                            ));
                        }
                    } else {
                        // A single-variant enum needs no discriminant test.
                        let single_variant = self.krate().type_decls.get(tref.id).is_some_and(|decl| {
                                matches!(&decl.kind, TypeDeclKind::Enum(variants) if variants.len() == 1)
                            });
                        if !single_variant {
                            return Err(Error::borrow_check(
                                "to access an enum field, the right variant must be active",
                            ));
                        }
                    }
                }
                ProjectionElem::Index { .. } | ProjectionElem::Subslice { .. } => {
                    if matches!(
                        projection,
                        ProjectionElem::Index { offset, .. }
                            if matches!(offset.as_ref(), Operand::Const(_))
                    ) || matches!(projection, ProjectionElem::Subslice { .. })
                    {
                        return Err(Error::unsupported("slice patterns"));
                    }
                    // Remove the index override if any, as that prevents projection.
                    let folded = self
                        .fold_slice_override(span, &ty)
                        .map_err(|(left, right)| {
                            Error::unsupported(format!(
                                "unsupported element type join while folding {}: {} ^ {}",
                                subplace.with_ctx(self.body.fmt_ctx),
                                left.with_ctx(self.body.fmt_ctx),
                                right.with_ctx(self.body.fmt_ctx),
                            ))
                        })?;
                    if ty != folded {
                        self.set_place_subtype(span, subplace, folded)?;
                    }
                }
                _ => {}
            }
        }

        Ok(())
    }

    fn prepare_place_for_access(
        &mut self,
        span: Span,
        place: &Place,
        access: PlaceAccess,
    ) -> Result<(), Error> {
        // Ensure that this projection is valid.
        self.ensure_can_project(span, place)?;

        if matches!(access, PlaceAccess::Move) {
            // In Rust, moving a value requires exclusive access including through mutable
            // references and owned indirections contained in the value.
            let place_ty = self.type_of_place(span, place)?;
            let target = place_ty.clone().without_exclusively_owned_loans();
            self.ensure_subtype(span, &place_ty, &target)?;
        }
        let place_ty = self.type_of_place(span, place)?;

        if matches!(access, PlaceAccess::Read) {
            let ty = place_ty.skip_loans().skip_overrides();
            if matches!(
                ty.kind(),
                TyKind::Ref(RefKind::Mut, ..) | TyKind::Borrowck(BorrowckTy::Reserved(..))
            ) || ty.is_box()
            {
                // We can't copy a non-copiable pointer. This may happen if CopyForDeref split up a
                // place and we failed to reconstruct it.
                return Err(Error::malformed("copy of a mutable reference or box"));
            }
        }

        // Disallow mutable accesses to immutable bindings.
        if matches!(
            access,
            PlaceAccess::Write
                | PlaceAccess::WriteDiscriminant
                | PlaceAccess::Borrow(_, BorrowKind::Mut | BorrowKind::TwoPhaseMut)
                | PlaceAccess::RawBorrow(RefKind::Mut)
        ) {
            // The first write to an immutable local is allowed; others aren't.
            let first_write_to_immutable = matches!(access, PlaceAccess::Write)
                && place
                    .as_local()
                    .is_some_and(|local| !self.state.initialized_locals[local]);
            if !first_write_to_immutable {
                for subplace in place.subplaces() {
                    match &subplace.kind {
                        PlaceKind::Projection(base, ProjectionElem::Deref) => {
                            // Access through references/pointers doesn't need the binding to be
                            // mutable. Access through boxes does however.
                            if matches!(
                                self.recorded_type_of_place(base).skip_loans().kind(),
                                TyKind::Ref(..) | TyKind::RawPtr(..)
                            ) {
                                break;
                            }
                        }
                        // If we reach here, the local is being directly written to, and not for the first time.
                        PlaceKind::Local(local) if !self.body.locals[*local].mutable => {
                            return Err(Error::borrow_check(
                                "mutable access to an immutable local",
                            ));
                        }
                        _ => {}
                    }
                }
            }
        }

        // Check the place is sufficiently initialized.
        match access {
            PlaceAccess::Copy
            | PlaceAccess::Read
            | PlaceAccess::Move
            | PlaceAccess::Borrow(..)
            | PlaceAccess::RawBorrow(..) => {
                struct CheckInitialized;
                impl Visitor for CheckInitialized {
                    type Break = ();
                }
                impl VisitAst for CheckInitialized {
                    fn visit_ty(&mut self, ty: &Ty) -> ControlFlow<Self::Break> {
                        match ty.kind() {
                            TyKind::Borrowck(BorrowckTy::MovedOut)
                            | TyKind::Borrowck(BorrowckTy::MaybeMovedOut(_))
                            | TyKind::Borrowck(BorrowckTy::Bottom) => ControlFlow::Break(()),
                            // Skip promised types.
                            TyKind::Ref(_, _, current, _)
                            | TyKind::Borrowck(BorrowckTy::TwoPhaseLoan { current, .. }) => {
                                self.visit(current)
                            }
                            _ => self.visit_inner(ty),
                        }
                    }
                }
                if CheckInitialized.visit(&place_ty).is_break() {
                    return Err(Error::borrow_check("cannot use an uninitialized value"));
                }
            }
            PlaceAccess::Match | PlaceAccess::ReadDiscriminant => {
                // Reading a discriminant does not need the rest of the value to be initialized
                // (well, maybe it should, because niches, but that's another topic).
                if matches!(
                    place_ty.skip_loans().kind(),
                    TyKind::Borrowck(BorrowckTy::Bottom)
                        | TyKind::Borrowck(BorrowckTy::MovedOut)
                        | TyKind::Borrowck(BorrowckTy::MaybeMovedOut(_))
                ) {
                    return Err(Error::borrow_check(
                        "cannot read an uninitialized discriminant",
                    ));
                }
            }
            PlaceAccess::Mention
            | PlaceAccess::Write
            | PlaceAccess::WriteDiscriminant
            | PlaceAccess::Drop
            | PlaceAccess::StorageDead => {}
        }

        // Transition the place to the type needed for the access, and check that the access is allowed.
        let supertype = match access {
            PlaceAccess::Borrow(_, BorrowKind::Shared | BorrowKind::Shallow)
            | PlaceAccess::RawBorrow(RefKind::Shared)
            | PlaceAccess::Copy
            | PlaceAccess::Read => place_ty.clone().without_unindirected_unique_loans(),
            // Because of niches we need to be able to read the whole place.
            PlaceAccess::ReadDiscriminant | PlaceAccess::Match => {
                place_ty.clone().without_unindirected_unique_loans()
            }

            PlaceAccess::Write
            | PlaceAccess::WriteDiscriminant
            | PlaceAccess::Move
            | PlaceAccess::Drop
            | PlaceAccess::Borrow(
                _,
                BorrowKind::Mut | BorrowKind::TwoPhaseMut | BorrowKind::UniqueImmutable,
            )
            | PlaceAccess::RawBorrow(RefKind::Mut) => {
                // Forbid mutable access inside a shared borrow or a loan.
                for place in place.subplaces() {
                    let Some((base, projection)) = place.as_projection() else {
                        continue;
                    };
                    if matches!(access, PlaceAccess::Move)
                        && matches!(projection, ProjectionElem::Index { .. })
                    {
                        return Err(Error::borrow_check("cannot move out of an array or slice"));
                    }
                    let mut ty = &self.type_of_place(span, base)?;
                    loop {
                        match ty.kind() {
                            TyKind::Borrowck(BorrowckTy::Loan(region, inner, _)) => {
                                self.end_lifetime(span, region)?;
                                ty = inner;
                            }
                            TyKind::Borrowck(BorrowckTy::TwoPhaseLoan {
                                shared_for,
                                wrapped,
                                ..
                            }) => {
                                self.end_lifetime(span, shared_for)?;
                                ty = wrapped;
                            }
                            _ => break,
                        }
                    }
                    if matches!(projection, ProjectionElem::Deref) {
                        match ty.kind() {
                            TyKind::Ref(RefKind::Mut, ..) | TyKind::RawPtr(.., RefKind::Mut)
                                if matches!(access, PlaceAccess::Move) =>
                            {
                                return Err(Error::borrow_check(
                                    "cannot move out of a mutable reference or pointer",
                                ));
                            }
                            TyKind::Ref(RefKind::Shared, ..) => {
                                return Err(Error::borrow_check(
                                    "mutable access through a shared reference",
                                ));
                            }
                            TyKind::RawPtr(.., RefKind::Shared) => {
                                return Err(Error::borrow_check(
                                    "mutable access through a `const` pointer",
                                ));
                            }
                            // Mutable access through a raw pointer is fine even if the pointer is
                            // inside a shared ref.
                            TyKind::RawPtr(.., RefKind::Mut) => break,
                            _ => {}
                        }
                    }
                }

                Ty::bottom()
            }

            PlaceAccess::StorageDead => Ty::bottom(),
            PlaceAccess::Mention => place_ty.clone(),
        };
        let place_ty = self.type_of_place(span, place)?;
        self.ensure_subtype(span, &place_ty, &supertype)?;
        Ok(())
    }

    /// Join the current state with another.
    fn join(&mut self, span: Span, other: &State) -> Result<(), Error> {
        assert!(self.state.updateable_types.is_empty() && other.updateable_types.is_empty());
        if other.is_empty() {
            return Ok(());
        }
        if self.state.is_empty() {
            self.state = other.clone();
            return Ok(());
        }

        let State {
            reachable: other_reachable,
            place_tys: other_place_tys,
            initialized_locals: other_initialized_locals,
            live_lifetimes: other_live_lifetimes,
            ..
        } = other;

        // Try to transition directly first. This avoids changing lifetime names each time around a
        // loop.
        let mut incoming = self.fork();
        incoming.allow_lifetime_end = false;
        if incoming.transition_to(span, other).is_ok()
            && let _ = incoming.prune_graph()
            && let _ = incoming.state.region_graph.merge(&other.region_graph)
            && self
                .body
                .check_signature_compatibility(&incoming.state.region_graph, None)
                .is_ok()
        {
            self.state = incoming.state;
            self.state.reachable |= other_reachable;
            for (local, initialized) in other_initialized_locals.iter_enumerated() {
                self.state.initialized_locals[local] |= initialized;
            }
            return Ok(());
        }

        // Compute the candidate joined state.
        let target_state = {
            let old_self_state = self.state.clone();
            self.state.reachable |= other_reachable;
            for (local, initialized) in other_initialized_locals.iter_enumerated() {
                self.state.initialized_locals[local] |= initialized;
            }
            self.state
                .live_lifetimes
                .extend(other_live_lifetimes.iter().cloned());

            let local_ids: SeqHashSet<_> = self
                .state
                .place_tys
                .iter_indices()
                .chain(other_place_tys.iter_indices())
                .collect();
            let local_tys: Vec<_> = local_ids
                .into_iter()
                .map(|local_id| {
                    let left = self.state.type_of_local(local_id);
                    let right = other.type_of_local(local_id);
                    (local_id, left, right)
                })
                .collect();

            let mut place_tys = IndexMap::new();
            for (local_id, left, right) in local_tys {
                let context = format!("for local {}", local_id.with_ctx(self.body.fmt_ctx));
                let joined = self.join_tys(span, &left, &right, &context)?;
                place_tys.insert(local_id, joined);
            }
            self.state.place_tys = place_tys;
            self.prune_state();
            mem::replace(&mut self.state, old_self_state)
        };

        // Check that each source state can transition using its own state before merging.
        self.transition_to(span, &target_state)?;
        let mut right =
            BorrowCheckCtxt::new(self.body, other.clone(), self.phase, VecCursor::owned());
        right.transition_to(span, &target_state)?;

        // Prune each graph before merging, so discarded regions don't connect the two branches.
        self.prune_graph();
        right.prune_graph();
        self.state.region_graph.merge(&right.state.region_graph);
        self.state.reachable = target_state.reachable;
        self.state.initialized_locals = target_state.initialized_locals;
        Ok(())
    }

    fn record_updated_types(&mut self, span: Span) -> Result<(), Error> {
        for (local, annotated_ty) in std::mem::take(&mut self.updated_locals) {
            if local.index() >= self.body.locals.locals.len() {
                continue;
            }
            let place = self.body.locals.place_for_var(local);
            let ty = self.type_of_place(span, &place)?;
            let place = Place::new(local, ty.clone().without_unindirected_loans());
            self.record(
                span,
                BorrowckStatement::CheckType(PlaceTypeConstraint {
                    place: place.clone(),
                    ty,
                    variance: Variance::Invariant,
                    modulo_loans_and_bottoms: false,
                }),
            );
            self.record_optional_type_annotation(span, place, annotated_ty);
        }
        Ok(())
    }

    fn record_optional_type_annotation(
        &mut self,
        span: Span,
        place: Place,
        annotated_ty: Option<Ty>,
    ) {
        if let Some(ty) = annotated_ty {
            self.record(
                span,
                BorrowckStatement::CheckType(PlaceTypeConstraint {
                    place,
                    ty,
                    variance: Variance::Covariant,
                    modulo_loans_and_bottoms: true,
                }),
            );
        }
    }

    /// In check phase, LifetimeEnd and the following SetPlaceSubtype instructions form a single
    /// reorganization. Before executing the next operation, we check that indeed the dead
    /// lifetimes have gone from any type in the state.
    fn check_lifetime_ends(&mut self) -> Result<(), Error> {
        if self.phase == BorrowckPhase::Check && !self.dying_lifetimes.is_empty() {
            for region in self.state.place_tys.collect_regions() {
                if self.dying_lifetimes.contains(&region) {
                    return Err(Error::borrow_check(format!(
                        "lifetime {} should be dead but is still used",
                        region.with_ctx(self.body.fmt_ctx),
                    )));
                }
            }
            self.dying_lifetimes.clear();
        }
        Ok(())
    }

    /// Fork the current state, starting a separate trace for an outgoing edge.
    fn fork(&self) -> BorrowCheckCtxt<'a, 'b, 'static> {
        BorrowCheckCtxt::new(
            self.body,
            self.state.clone(),
            self.phase,
            VecCursor::owned(),
        )
    }

    /// Record that we reached a join point: in infer mode, this joins the current state with the
    /// recorded join state; in trace/check mode, this transitions to the recorded join state.
    fn goto_join(&mut self, span: Span, point: BlockId) -> Result<(), Error> {
        if !self.body.is_join_block[point] {
            return Ok(());
        }
        let target = self.body.join_states.borrow().get(&point).cloned();
        match self.phase {
            BorrowckPhase::Infer => {
                // Fold slice overrides so that join states don't depend on symbolic indices. This
                // is crucial or we risk thinking that `x[i]` means the same place on two loop
                // executions, despite `i` potentially changing.
                if self
                    .state
                    .place_tys
                    .iter()
                    .any(|ty| ty.type_info().has_slice_override())
                {
                    let mut folded_state = self.state.clone();
                    for ty in &mut folded_state.place_tys {
                        *ty = if ty.type_info().has_slice_override() {
                            self.join_tys(span, ty, ty, "while folding index overrides")?
                        } else {
                            ty.clone()
                        };
                    }
                    folded_state.prune();
                    self.transition_to(span, &folded_state)?;
                }

                if let Some(target) = target {
                    self.join(span, &target)?;
                }
                self.prune_state();
                self.prune_graph();
                self.body
                    .join_states
                    .borrow_mut()
                    .insert(point, self.state.clone());
            }
            BorrowckPhase::RecordTrace | BorrowckPhase::Check => {
                let target = target
                    .ok_or_else(|| Error::borrow_check("reached a join with no inferred state"))?;
                self.transition_to(span, &target)?;
                self.prune_graph();

                // Check that transitioning to the new state didn't drop any information.
                for (local, initialized) in self.state.initialized_locals.iter_enumerated() {
                    if *initialized && !target.initialized_locals[local] {
                        return Err(Error::borrow_check("join forgets an initialized binding"));
                    }
                }
                for lifetime in &self.state.live_lifetimes {
                    if !target.live_lifetimes.contains(lifetime) {
                        return Err(Error::borrow_check(format!(
                            "join forgets live lifetime {}",
                            lifetime.with_ctx(self.body.fmt_ctx),
                        )));
                    }
                }
                for (longer, shorter) in self.state.live_region_graph().edges_skeleton() {
                    if longer != Region::Static && !target.region_graph.has_edge(&longer, &shorter)
                    {
                        return Err(Error::borrow_check(format!(
                            "join state is missing outlives relation {}",
                            OutlivesPred(longer, shorter).with_ctx(self.body.fmt_ctx),
                        )));
                    }
                }
            }
        }
        Ok(())
    }

    /// Execute this block. Returns a state for every successor.
    fn run_block(
        &mut self,
        terminator: &Terminator,
    ) -> Result<Vec<(BlockId, BorrowCheckCtxt<'a, 'b, 'static>)>, Error> {
        let span = terminator.span;

        // Record the types of all overriden locals and all the outlives relations that hold in the
        // current state.
        self.updated_locals.extend(
            self.state
                .place_tys
                .iter_indices()
                .map(|local| (local, None)),
        );
        self.record_updated_types(span)?;
        for (longer, shorter) in self.state.live_region_graph().edges_skeleton() {
            if !longer.is_static() && !self.body.signature_outlives.has_edge(&longer, &shorter) {
                self.record(
                    span,
                    BorrowckStatement::CheckOutlives(OutlivesPred(longer, shorter)),
                );
            }
        }

        // Execute the contents of the block.
        while let Some(statement) = self.statements.next() {
            self.run_statement(&statement)?;
        }
        self.run_terminator(terminator)
    }

    /// Deallocate every local that needs it.
    fn storage_dead_remaining_locals(&mut self, span: Span) -> Result<(), Error> {
        let locals: Vec<_> = self.state.place_tys.iter_indices().collect();
        for local in locals.into_iter().rev() {
            self.run_statement(&Statement::new(span, StatementKind::StorageDead(local)))?;
        }
        Ok(())
    }

    /// Record the current type of this place into the corresponding inference variable, except
    /// with loans removed.
    fn record_place_types(&mut self, span: Span, place: &Place) -> Result<(), Error> {
        if self.phase == BorrowckPhase::Check {
            return Ok(());
        }
        if let PlaceKind::Projection(subplace, ..) = &place.kind {
            self.record_place_types(span, subplace)?;
        }
        // Places synthesized during execution (e.g. for StorageDead) have no inference variable.
        if let TyKind::TypeVar(DeBruijnVar::Free(_)) = place.ty().kind() {
            let ty = self
                .type_of_place(span, place)?
                .without_unindirected_loans();
            self.body.inferred_types.borrow_mut().record(place.ty(), ty);
        }
        Ok(())
    }

    fn prepare_inputs(
        &mut self,
        span: Span,
        value: &impl VisitBorrowckPlaces,
    ) -> Result<(), Error> {
        let body = self.body;
        value.visit_input_places(body.locals, |place, access| {
            self.prepare_place_for_access(span, place, access)
        })?;
        value.visit_input_places(body.locals, |place, _| self.record_place_types(span, place))?;
        Ok(())
    }

    /// The formalism requires that operand evaluation be interleaved with writing `MovedOut` to
    /// the moved-out places, however the `simplify_operands` pass guarantees that all operands
    /// outside of `Rvalue::Use` are moves out of fresh temporaries that aren't used elsewhere.
    /// This guarantees that clearing out these locals cannot affect the evaluation of later
    /// operands, which allows us to write the `MovedOut` all at once at the end.
    fn write_moved_out_inputs(
        &mut self,
        span: Span,
        value: &impl VisitBorrowckPlaces,
    ) -> Result<(), Error> {
        let body = self.body;
        value.visit_input_places(body.locals, |place, access| -> Result<(), Error> {
            match access {
                PlaceAccess::Move => {
                    self.ensure_can_project(span, place)?;
                    self.set_place_type(span, place, Ty::moved_out())?;
                }
                PlaceAccess::Drop => {
                    self.ensure_can_project(span, place)?;
                    self.set_place_type(span, place, Ty::bottom())?;
                }
                _ => {}
            }
            Ok(())
        })
    }

    fn prepare_outputs(
        &mut self,
        span: Span,
        value: &impl VisitBorrowckPlaces,
    ) -> Result<(), Error> {
        let body = self.body;
        value.visit_output_places(body.locals, |place, access| -> Result<(), Error> {
            self.prepare_place_for_access(span, place, access)?;
            if let Some(local) = place.as_local() {
                self.state.initialized_locals[local] = true;
            }
            Ok(())
        })?;
        value.visit_output_places(body.locals, |place, _| self.record_place_types(span, place))
    }

    fn run_statement(&mut self, st: &Statement) -> Result<(), Error> {
        let span = st.span;
        let result = self.run_statement_kind(span, &st.kind);
        if self.phase != BorrowckPhase::Infer {
            self.statements.push(st.clone());
        }
        result?;
        self.record_updated_types(span)?;
        // Replay may still need temporary lifetimes in the following SetPlaceSubtype instructions.
        // It prunes at state transitions, once the entire reorganization is complete.
        if self.phase != BorrowckPhase::Check {
            self.prune_state();
        }
        Ok(())
    }

    fn run_statement_kind(&mut self, span: Span, st: &StatementKind) -> Result<(), Error> {
        if !matches!(st, StatementKind::Borrowck(_) | StatementKind::Nop)
            || matches!(st, StatementKind::Borrowck(BorrowckStatement::FakeRead(_)))
        {
            self.check_lifetime_ends()?;
        }

        if let StatementKind::Assign(dest, rvalue) = st {
            let mut live_regions = self.make_inspectable(rvalue.clone()).collect_regions();

            // Ensure the operands can be accessed and record the inferred types that typechecking
            // will check.
            self.prepare_inputs(span, rvalue)?;
            match rvalue {
                _ if self.phase == BorrowckPhase::Check => {}
                Rvalue::Ref {
                    place,
                    promised: Some(promised),
                    ..
                } if place.global_base().is_none() => {
                    // We cannot promise that we'll give back some loans or specific variants.
                    let ty = self
                        .type_of_place(span, place)?
                        .without_loans_and_overrides()
                        .replace_regions(|| self.fresh_region(span));
                    live_regions.extend(ty.collect_regions());
                    self.body.inferred_types.borrow_mut().record(promised, ty);
                }
                Rvalue::Aggregate(AggregateKind::Array(elem_ty, ..), operands) => {
                    let mut joined = self.make_inspectable(elem_ty.clone());
                    for operand in operands {
                        let ty = self.typecheck(span).type_of_operand(operand)?;
                        joined = TypeJoiner::new(self, span)
                            .join(&joined, &ty)
                            .map_err(|_| Error::unsupported("array element type join"))?;
                    }
                    live_regions.extend(joined.collect_regions());
                    self.body
                        .inferred_types
                        .borrow_mut()
                        .record(elem_ty, joined);
                }
                _ => {}
            }

            let rvalue_ty = self.with_live_lifetimes(span, &live_regions, |this| {
                this.type_of_rvalue(span, rvalue)
            })?;
            // Reorganizations can affect the inputs, so we re-record their types. Borrowed places
            // keep their pre-borrow types: taking the loan is part of execution.
            rvalue.visit_input_places(self.body.locals, |place, access| {
                if !matches!(access, PlaceAccess::Borrow(..)) {
                    self.record_place_types(span, place)?;
                }
                Ok::<_, Error>(())
            })?;
            return self.with_live_lifetimes(span, &rvalue_ty.collect_regions(), |this| {
                this.write_moved_out_inputs(span, rvalue)?;
                this.prepare_outputs(span, st)?;
                this.set_place_type(span, dest, rvalue_ty)?;
                Ok(())
            });
        }

        self.prepare_inputs(span, st)?;
        self.write_moved_out_inputs(span, st)?;
        self.prepare_outputs(span, st)?;
        match st {
            StatementKind::Assign(..) => unreachable!(),
            StatementKind::Borrowck(statement) => match statement {
                BorrowckStatement::LifetimeStart(region) => {
                    if !region.is_body() || self.state.place_tys.collect_regions().contains(region)
                    {
                        return Err(Error::borrow_check("can't restart a lifetime still in use"));
                    }
                    self.dying_lifetimes.remove(region);
                    self.state.region_graph.forget_node(region.clone());
                    self.state
                        .region_graph
                        .add_edge(Region::Static, region.clone());
                    self.state.live_lifetimes.insert(region.clone());
                }
                BorrowckStatement::LifetimeEnd(region) => {
                    if self.phase == BorrowckPhase::Check {
                        if !region.is_body() {
                            return Err(Error::borrow_check(format!(
                                "cannot end lifetime {}",
                                region.with_ctx(self.body.fmt_ctx)
                            )));
                        }
                        let ended = self
                            .state
                            .region_graph
                            .reachables(region, self.state.live_lifetimes.iter().cloned());
                        for lifetime in &ended {
                            if !lifetime.is_body() || self.frozen_lifetimes.contains(lifetime) {
                                return Err(Error::borrow_check(format!(
                                    "cannot end lifetime {}",
                                    lifetime.with_ctx(self.body.fmt_ctx)
                                )));
                            }
                        }
                        for lifetime in ended {
                            self.state.live_lifetimes.shift_remove(&lifetime);
                            self.dying_lifetimes.insert(lifetime);
                        }
                    } else {
                        self.end_lifetime(span, region)?;
                    }
                }
                BorrowckStatement::SetOutlives(OutlivesPred(longer, shorter)) => {
                    if self.phase == BorrowckPhase::Check {
                        self.start_lifetime(span, longer)?;
                        self.start_lifetime(span, shorter)?;
                        self.state
                            .region_graph
                            .add_edge(longer.clone(), shorter.clone());
                    } else {
                        self.require_outlives(span, longer, shorter)?;
                    }
                }
                BorrowckStatement::SetPlaceSubtype(place, ty) => {
                    self.check_wf(span, place)?;
                    self.check_wf(span, ty)?;
                    let place_ty = self.type_of_place(span, place)?;
                    self.ensure_subtype(span, &place_ty, ty)?;
                    self.set_place_type(span, place, ty.clone())?;
                }
                BorrowckStatement::CheckType(constraint) => {
                    self.check_wf(span, &constraint.place)?;
                    let place_ty = self.type_of_place(span, &constraint.place)?;
                    self.check_type_constraint(span, &place_ty, constraint)?;
                }
                BorrowckStatement::CheckOutlives(pred) => {
                    self.check_wf(span, pred)?;
                    self.typecheck(span).require_outlives(&pred.0, &pred.1)?;
                }
                BorrowckStatement::FakeRead(_) => {}
            },

            StatementKind::StorageDead(local_id) => {
                self.state.deallocate(*local_id);
            }
            StatementKind::StorageLive(local_id) => {
                self.state.initialized_locals[*local_id] = false;
                let place = self.body.locals.place_for_var(*local_id);
                self.set_place_type(span, &place, Ty::moved_out())?;
            }
            StatementKind::Assert { .. } => {
                return Err(Error::unsupported(
                    "borrow-checking is incompatible with --reconstruct-asserts and --reconstruct-fallible-operations",
                ));
            }
            // FIXME(completeness): check that the selected variant can be set
            StatementKind::SetDiscriminant(..) => {}
            // FIXME(completeness): Check that the place can be evaluated
            StatementKind::PlaceMention(..) => {}
            StatementKind::Nop => {}
        }
        Ok(())
    }

    /// Return a context for each successor.
    fn run_terminator(
        &mut self,
        terminator: &Terminator,
    ) -> Result<Vec<(BlockId, BorrowCheckCtxt<'a, 'b, 'static>)>, Error> {
        let span = terminator.span;
        self.check_lifetime_ends()?;
        let outgoing = 'a: {
            if let TerminatorKind::Call { call, .. } = &terminator.kind {
                // Call is more involved: we must evaluate the output type before writing
                // `MovedOut` to the moved-out-of places.
                self.prepare_inputs(span, call)?;
                let live_regions = self.make_inspectable(call.func.clone()).collect_regions();
                let output_ty = self.with_live_lifetimes(span, &live_regions, |this| {
                    this.type_of_call_output(span, call)
                })?;
                let output_ty = self.make_type_updateable(output_ty, |this, output_ty| {
                    this.write_moved_out_inputs(span, call)?;
                    Ok(output_ty)
                })?;
                let mut normal = self.fork();
                let unwind = self.fork();
                if output_ty.is_never() {
                    normal.state.reachable = false;
                }
                // Just like for Assign, preparing the destination must not invalidate the result
                // waiting to be stored.
                normal.with_live_lifetimes(span, &output_ty.collect_regions(), |normal| {
                    normal.prepare_outputs(span, &terminator.kind)?;
                    let TerminatorKind::Call { dest, .. } = &terminator.kind else {
                        unreachable!()
                    };
                    normal.set_place_type(span, dest, output_ty)?;
                    Ok(())
                })?;
                break 'a vec![normal, unwind];
            }

            self.prepare_inputs(span, &terminator.kind)?;
            match &terminator.kind {
                // Check drops before bottoming out the place, just like we do for call arguments.
                // Both normal and unwind paths see the place as bottomed-out.
                TerminatorKind::Drop {
                    kind,
                    place,
                    fn_ptr,
                    ..
                } => {
                    if !matches!(kind, DropKind::Precise) {
                        return Err(Error::unsupported("conditional drops"));
                    }
                    let live_regions = fn_ptr.collect_regions();
                    self.with_live_lifetimes(span, &live_regions, |this| {
                        this.typecheck(span)
                            .check_drop_glue_call(place, fn_ptr)
                            .ignore_missing(())
                    })?;
                }
                TerminatorKind::DropEmptyBox { place, .. } => {
                    let ty = self.type_of_place(span, place)?;
                    let Some(tref) = ty.skip_loans().as_adt().filter(|tref| tref.is_box()) else {
                        return Err(Error::borrow_check(
                            "tried to DropEmptyBox an uninitialized Box",
                        ));
                    };
                    let empty_box = TyKind::Borrowck(BorrowckTy::AdtOverride(
                        TyKind::Adt(tref.clone()).into_ty(),
                        AdtOverride {
                            variant: None,
                            field_types: [Ty::bottom()].into_iter().collect(),
                        },
                    ))
                    .into_ty();
                    self.ensure_subtype(span, &ty, &empty_box)?;
                }
                _ => {}
            }

            self.write_moved_out_inputs(span, &terminator.kind)?;

            match &terminator.kind {
                TerminatorKind::Goto { .. } => vec![self.fork()],
                TerminatorKind::Call { .. } => unreachable!(),
                TerminatorKind::Panic { .. } => vec![self.fork()],
                TerminatorKind::Drop { .. } | TerminatorKind::DropEmptyBox { .. } => {
                    vec![self.fork(), self.fork()]
                }
                TerminatorKind::Assert { .. } => {
                    // FIXME(completeness): check that the condition is a boolean
                    vec![self.fork(), self.fork()]
                }
                TerminatorKind::Switch { data, branches } => {
                    let mut branch_states = branches.map_ref(|_| self.fork());
                    // Refine the types if the scrutinee gives us flow-sensitive information.
                    match &data.scrutinee {
                        // We learn the active variants of enums.
                        SwitchScrutinee::Discriminant(place) => {
                            let enum_ty = self.type_of_place(span, place)?;
                            let Some(type_ref) = enum_ty.as_adt() else {
                                return Err(Error::malformed("matched place is not an ADT"));
                            };
                            let Some(type_decl) =
                                self.body.ctx.translated.type_decls.get(type_ref.id)
                            else {
                                return Err(Error::malformed(
                                    "matched enum declaration is missing",
                                ));
                            };
                            let TypeDeclKind::Enum(variants) = &type_decl.kind else {
                                return Err(Error::malformed("matched place is not an enum"));
                            };

                            let mut variants_by_branch: IndexVec<BranchId, HashSet<VariantId>> =
                                branches.map_ref(|_| HashSet::new());
                            let mut covered_variants = HashSet::new();
                            for (value, branch_id) in &data.branches {
                                let ConstantExprKind::Discriminant(_, variant) = value.kind()
                                else {
                                    return Err(Error::malformed(
                                        "enum match contains a non-discriminant value",
                                    ));
                                };
                                variants_by_branch[*branch_id].insert(*variant);
                                covered_variants.insert(*variant);
                            }
                            if let Some(fallback) = data.fallback {
                                variants_by_branch[fallback].extend(
                                    variants
                                        .indices()
                                        .filter(|variant| !covered_variants.contains(variant)),
                                );
                            }

                            for (branch_id, branch_state) in branch_states.iter_mut_enumerated() {
                                if let Some(o) = enum_ty.adt_override() {
                                    let variant = o.variant.unwrap();
                                    if variants_by_branch[branch_id].contains(&variant) {
                                        // The known-active variant is among the variants that lead
                                        // to this branch; nothing to do, and we keep the existing
                                        // overrides.
                                        continue;
                                    }
                                    // This branch will not be taken.
                                    branch_state.state.reachable = false;
                                }
                                if let Ok(&variant) =
                                    variants_by_branch[branch_id].iter().exactly_one()
                                {
                                    // Record that the variant is known in this branch.
                                    branch_state.set_place_type(
                                        span,
                                        place,
                                        TyKind::Borrowck(BorrowckTy::AdtOverride(
                                            // An existing override was for an incompatible
                                            // variant; we discard it.
                                            enum_ty.skip_overrides().clone(),
                                            AdtOverride {
                                                variant: Some(variant),
                                                field_types: IndexMap::new(),
                                            },
                                        ))
                                        .into_ty(),
                                    )?;
                                }
                            }
                        }
                        // We can turn `MaybeMovedOut T` to `T` when switching on a drop flag.
                        SwitchScrutinee::Value(
                            Operand::Copy(flag_place, _) | Operand::Move(flag_place),
                        ) if let Some(flag) = flag_place.as_local()
                            && let Some(place) = &self.body.locals[flag].drop_flag_for
                            && let Some((true_branch, false_branch)) =
                                self.make_inspectable(data.clone()).as_if()
                            && true_branch != false_branch =>
                        {
                            let ty = self.type_of_place(span, place)?;
                            if let TyKind::Borrowck(BorrowckTy::MaybeMovedOut(ty)) = ty.kind() {
                                branch_states[true_branch].set_place_type(
                                    span,
                                    place,
                                    ty.clone(),
                                )?;
                                branch_states[false_branch].set_place_type(
                                    span,
                                    place,
                                    Ty::moved_out(),
                                )?;
                            }
                        }
                        SwitchScrutinee::Value(_) => {}
                    };

                    branch_states.into_iter().collect()
                }
                TerminatorKind::Return => {
                    if self.body.is_global_initializer {
                        // Locals in global initializers are also global allocations and may live
                        // forever. So we don't need to deallocate them and only check the return type.
                        let return_place = self.body.locals.return_place();
                        let return_ty = self.body.return_state.type_of_local(LocalId::ZERO);
                        self.set_place_subtype(span, &return_place, return_ty)?;
                    } else {
                        self.transition_to(span, &self.body.return_state)?;
                    }
                    Vec::new()
                }
                TerminatorKind::UnwindResume => {
                    // Rustc isn't consistent with `StorageDead` on unwind paths.
                    self.storage_dead_remaining_locals(span)?;
                    self.transition_to(span, &self.body.panic_state)?;
                    Vec::new()
                }
                TerminatorKind::UndefinedBehavior => {
                    if self.state.reachable {
                        return Err(Error::borrow_check("reached an unreachable block"));
                    }
                    Vec::new()
                }
                TerminatorKind::UnwindTerminate => Vec::new(),
                TerminatorKind::InlineAsm { .. } => {
                    return Err(Error::unsupported("inline assembly"));
                }
            }
        };

        let mut outgoing = terminator.targets().into_iter().zip(outgoing).collect_vec();
        for (target, edge) in &mut outgoing {
            if self.body.block_kinds[*target] != UnwindKind::Regular {
                // FIXME(completeness): we don't error when reaching `UndefinedBehavior` on unwind
                // paths, because these are added for calls that are known not to unwind, e.g. some
                // intrinsics.
                edge.state.reachable = false;
            }
            for (local, annotated_ty) in &self.updated_locals {
                edge.updated_locals
                    .entry(*local)
                    .or_insert_with(|| annotated_ty.clone());
            }
            edge.record_updated_types(span)?;
            // In check phase we run reorganization statements as a group, so we mustn't prune
            // willy-nilly. We only prune between join states.
            if self.phase != BorrowckPhase::Check {
                edge.prune_state();
            }
        }
        Ok(outgoing)
    }
}

/// Error if we find any erased lifetime in this value.
fn error_on_erased_regions(value: &impl AstVisitable) -> Result<(), Error> {
    struct CheckRegions;
    impl Visitor for CheckRegions {
        type Break = Error;
    }
    impl VisitAst for CheckRegions {
        fn visit_region(&mut self, region: &Region) -> ControlFlow<Error> {
            if region.is_erased() {
                Break(Error::borrow_check("erased lifetime"))
            } else {
                self.visit_inner(region)
            }
        }
    }
    CheckRegions.visit(value).continue_ok()
}

/// References stored in constants have static lifetimes.
fn set_static_regions_in_constants(body: &mut ExprBody) {
    #[derive(Visitor)]
    struct SetStaticRegions {
        inside_constant: bool,
    }
    impl VisitAstMut for SetStaticRegions {
        fn visit_global_decl_ref(&mut self, _: &mut GlobalDeclRef) -> ControlFlow<Self::Break> {
            // The constant's generic arguments need not outlive its value. In particular, a
            // promoted constant inherits its parent's parameters and outlives bounds.
            ControlFlow::Continue(())
        }
        fn enter_region(&mut self, region: &mut Region) {
            if self.inside_constant && region.is_body() {
                *region = Region::Static;
            }
        }
        fn visit_constant_expr(&mut self, x: &mut ConstantExpr) -> ControlFlow<Self::Break> {
            let inside_constant = !matches!(x.kind(), ConstantExprKind::FnDef(_));
            let old = mem::replace(&mut self.inside_constant, inside_constant);
            let ret = self.visit_inner(x);
            self.inside_constant = old;
            ret
        }
        fn visit_place(&mut self, x: &mut Place) -> ControlFlow<Self::Break> {
            if x.global_base().is_some() {
                let old = mem::replace(&mut self.inside_constant, true);
                let ret = self.visit_inner(x);
                self.inside_constant = old;
                ret
            } else {
                self.visit_inner(x)
            }
        }
    }
    SetStaticRegions {
        inside_constant: false,
    }
    .visit(body);
}

/// Renumber the body regions in order of occurrence. Returns the number of body regions used.
fn renumber_body_regions(body: &mut ExprBody) -> usize {
    #[derive(Default, Visitor)]
    struct RenumberRegions {
        regions: HashMap<RegionId, RegionId>,
    }

    impl VisitAstMut for RenumberRegions {
        fn enter_region(&mut self, region: &mut Region) {
            if let Region::Body(id) = region {
                let next = RegionId::new(self.regions.len());
                *id = *self.regions.entry(*id).or_insert(next);
            }
        }
    }

    RenumberRegions::default()
        .visit_by_val_infallible(body)
        .regions
        .len()
}

/// Remove borrow-checking statements that repeat facts already known, to make the trace more
/// legible.
fn deduplicate_borrowck_statements(blocks: &mut BodyContents, locals: &Locals) {
    for block in blocks {
        let mut lifetime_liveness: HashMap<Region, bool> = HashMap::new();
        let mut local_types: IndexMap<LocalId, Ty> = IndexMap::new();
        let mut outlives: HashSet<OutlivesPred> = HashSet::new();
        for statement in &mut block.statements {
            let redundant = match &statement.kind {
                StatementKind::Borrowck(BorrowckStatement::LifetimeStart(region)) => {
                    // Restarting a lifetime resets its constraints, so we can't naively
                    // deduplicate here.
                    lifetime_liveness.insert(region.clone(), true);
                    outlives.retain(|OutlivesPred(longer, shorter)| {
                        longer != region && shorter != region
                    });
                    false
                }
                StatementKind::Borrowck(BorrowckStatement::LifetimeEnd(region)) => {
                    // Ending a lifetime can change types that mention it. The trace normally
                    // records these changes explicitly, but don't rely on that here.
                    local_types
                        .retain(|_, ty: &mut Ty| !ty.collect_regions().iter().any(|r| r == region));
                    lifetime_liveness.insert(region.clone(), false) == Some(false)
                }
                StatementKind::Borrowck(
                    BorrowckStatement::SetOutlives(pred) | BorrowckStatement::CheckOutlives(pred),
                ) => pred.0 == pred.1 || !outlives.insert(pred.clone()),
                StatementKind::Borrowck(
                    BorrowckStatement::SetPlaceSubtype(place, ty)
                    | BorrowckStatement::CheckType(PlaceTypeConstraint {
                        place,
                        ty,
                        // Only invariant checks fully determine the stored type.
                        variance: Variance::Invariant,
                        modulo_loans_and_bottoms: false,
                    }),
                ) => {
                    if let PlaceKind::Local(local) = place.kind {
                        local_types.insert(local, ty.clone()).as_deref() == Some(ty)
                    } else {
                        // We don't bother deduplicating subplace type changes.
                        if let Some(local) = place.local_id() {
                            local_types.remove(local);
                        }
                        false
                    }
                }
                StatementKind::StorageLive(local) => {
                    local_types.insert(*local, Ty::moved_out());
                    false
                }
                kind => {
                    kind.visit_accessed_places(locals, |place, access| -> Result<(), !> {
                        if !matches!(
                            access,
                            PlaceAccess::Copy
                                | PlaceAccess::Read
                                | PlaceAccess::ReadDiscriminant
                                | PlaceAccess::Mention
                        ) && let Some(local) = place.local_id()
                        {
                            local_types.remove(local);
                        }
                        Ok(())
                    })
                    .unwrap();
                    false
                }
            };
            if redundant {
                statement.kind = StatementKind::Nop;
            }
        }
    }
}
